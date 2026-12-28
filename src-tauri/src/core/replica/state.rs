//! A replica's role and received records, under `base_dir()/replica/`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::apply::{self, Failure};
use super::files::FileMap;
use super::package::{PresetEntry, PROTOCOL};
use super::plan::{as_received, exists, places, read_records, scanned, skills_by_path, SkillRows};
use crate::core::skill_store::SkillStore;
use crate::core::{central_repo, sync_engine, sync_metadata};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
}

/// `state.json`
#[derive(Serialize, Deserialize)]
pub struct ReplicaState {
    pub source: SourceInfo,
    pub last_applied_at: i64,
}

/// `skills/<source_id>.json`
#[derive(Serialize, Deserialize)]
pub struct ReceivedSkill {
    pub source_id: String,
    pub local_id: String,
    pub path: String,
    pub files: FileMap,
    pub links: Vec<String>,
}

/// `presets/<source_id>.json`
#[derive(Serialize, Deserialize)]
pub struct ReceivedPreset {
    pub local_id: String,
    pub preset: PresetEntry,
}

pub fn dir() -> PathBuf {
    central_repo::base_dir().join("replica")
}

/// This library's replica state. An unreadable file is an error.
pub fn current() -> Result<Option<ReplicaState>> {
    let path = dir().join("state.json");
    let body = match fs::read(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        body => body.with_context(|| format!("cannot read {}", path.display()))?,
    };
    serde_json::from_slice(&body).with_context(|| format!("cannot read {}", path.display()))
}

/// An unreadable state file counts as true, so nothing is written over it.
pub fn is_replica() -> bool {
    !matches!(current(), Ok(None))
}

/// Refuses Git sync while this library is a replica.
pub fn refuse_git_sync() -> Result<()> {
    let replica = match current() {
        Ok(None) => return Ok(()),
        Ok(Some(state)) => format!("a replica of {}", state.source.name),
        Err(_) => "a replica".to_string(),
    };
    bail!("Git sync is paused: this library is {replica}; run `replica leave` to sync it with Git again")
}

#[derive(Serialize, Deserialize)]
pub struct ReplicaStatus {
    pub protocol: u32,
    pub source: Option<SourceInfo>,
    pub last_applied_at: Option<i64>,
    pub skills: usize,
    pub edited: Vec<String>,
    pub saved_copies: Option<PathBuf>,
    pub git_paused: bool,
    /// What every skill in the library holds, by path. Only when asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeMap<String, FileMap>>,
}

/// Reads only.
pub fn status(store: &SkillStore, files: bool) -> Result<ReplicaStatus> {
    let state = current()?;
    let records: Vec<ReceivedSkill> = read_records("skills")?;
    let root = central_repo::skills_dir();
    let rows = skills_by_path(store)?;
    let mut edited: Vec<String> = records
        .iter()
        .filter(|record| is_edited(&root, &rows, record).unwrap_or(true))
        .map(|record| {
            let row = rows.iter().find(|(_, skill)| skill.id == record.local_id);
            row.map_or(&record.path, |(_, skill)| &skill.name).clone()
        })
        .collect();
    edited.sort();
    let saved = apply::saved_root();
    Ok(ReplicaStatus {
        protocol: PROTOCOL,
        git_paused: state.is_some(),
        last_applied_at: state.as_ref().map(|state| state.last_applied_at),
        source: state.map(|state| state.source),
        skills: records.len(),
        edited,
        saved_copies: exists(&saved)?.then_some(saved),
        files: files.then(|| library_files(&rows)),
    })
}

/// A skill that cannot be read is left out, so the source sends it whole.
fn library_files(rows: &SkillRows) -> BTreeMap<String, FileMap> {
    rows.iter()
        .filter_map(|(_, skill)| {
            let path = sync_metadata::relative_skill_path(&skill.central_path).ok()?;
            let disk = scanned(Path::new(&skill.central_path)).ok()??;
            Some((path, disk.files))
        })
        .collect()
}

/// Whether the skill's folder is there but no longer holds what was received.
fn is_edited(root: &Path, rows: &SkillRows, record: &ReceivedSkill) -> Result<bool> {
    let Some(home) = places(root, rows, &record.local_id, Some(record), &record.path)?.home else {
        return Ok(false);
    };
    Ok(!scanned(&root.join(home))?.is_some_and(|disk| as_received(&disk, record)))
}

/// Makes this library no replica any more. Skills, presets, agent folders and
/// saved copies stay, apart from what a stopped apply left to finish. Returns
/// the agent folder that could not be put back.
pub fn leave(store: &SkillStore) -> Result<Option<Failure>> {
    sync_metadata::with_repo_lock("leave replica", || {
        // Not `current`: a damaged state file must not pause Git for good.
        ensure!(
            exists(&dir().join("state.json"))?,
            "this library is not a replica"
        );
        let lost = apply::finish_stopped(store, &apply::new_saved_dir()?)?;
        forget().map_err(|err| apply::with_failures(err, lost.as_slice()))?;
        Ok(lost)
    })
}

/// Removes the replica records. The state file goes last, so that a removal
/// that fails partway leaves a replica that can leave again.
fn forget() -> Result<()> {
    let state = dir().join("state.json");
    let remove = |path: &Path| {
        sync_engine::remove_target(path)
            .with_context(|| format!("cannot remove {}", path.display()))
    };
    for entry in fs::read_dir(dir())? {
        let path = entry?.path();
        if path != state {
            remove(&path)?;
        }
    }
    remove(&state)?;
    // An empty folder left behind makes no replica.
    let _ = fs::remove_dir(dir());
    Ok(())
}

/// Writes beside `path` and renames, so a record is never half written.
/// Leaves a file that already says this alone.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let body = serde_json::to_vec_pretty(value)?;
    if fs::read(path).is_ok_and(|current| current == body) {
        return Ok(());
    }
    let parent = path.parent().context("record path has no folder")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&body)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::replica::apply::{apply, ApplyReport};
    use crate::core::replica::plan::{Action, ReplaceChoice};
    use crate::core::replica::test_support::{write, Pair};
    use crate::core::{auto_backup, merge};

    /// Packs the source and applies it, expecting no failure.
    fn sync(pair: &Pair) -> ApplyReport {
        let package = pair.package();
        pair.on("replica", |store| {
            let report = apply(store, &package, &ReplaceChoice::default(), false).unwrap();
            assert!(report.failed.is_empty());
            report
        })
    }

    /// Everything of the replica but the replica records, the database and locks.
    fn kept(pair: &Pair) -> Vec<(PathBuf, Vec<u8>)> {
        let base = pair.library("replica").parent().unwrap().to_path_buf();
        walkdir::WalkDir::new(base.parent().unwrap())
            .sort_by_file_name()
            .into_iter()
            .map(|entry| entry.unwrap().into_path())
            .filter(|path| {
                let name = path.to_string_lossy();
                path.is_file()
                    && !path.starts_with(base.join("replica"))
                    && !name.contains(".db")
                    && !name.contains("lock")
            })
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect()
    }

    fn pull_refusal(store: &SkillStore) -> String {
        let err = merge::gated_pull_unlocked(store, &central_repo::skills_dir());
        format!("{:#}", err.unwrap_err())
    }

    #[test]
    fn a_replica_does_not_pull_or_back_up() {
        let pair = Pair::new();
        sync_one_skill(&pair);
        pair.on("replica", |store| {
            store.set_setting("backup_auto_enabled", "on").unwrap();
            let name = current().unwrap().unwrap().source.name;
            let refusal = pull_refusal(store);
            assert!(refusal.contains(&name), "{refusal}");
            assert!(refusal.contains("replica leave"), "{refusal}");
            assert!(!auto_backup::is_enabled(store));
            let stored = store.get_setting("backup_auto_enabled").unwrap();
            assert_eq!(stored.as_deref(), Some("on"));
        });
    }

    #[test]
    fn an_unreadable_state_file_still_says_how_to_leave() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            write(&dir(), "state.json", "{");
            let refusal = pull_refusal(store);
            assert!(refusal.contains("replica leave"), "{refusal}");
        });
    }

    fn sync_one_skill(pair: &Pair) {
        pair.skill("source", "s", &[("SKILL.md", "v1")]);
        sync(pair);
    }

    #[test]
    fn leaving_restores_git_and_keeps_skills_and_saved_copies() {
        for (setting, enabled) in [("on", true), ("off", false)] {
            let pair = Pair::new();
            sync_one_skill(&pair);
            let saved = pair
                .library("replica")
                .parent()
                .unwrap()
                .join("replica-saved");
            write(&saved, "then/s/SKILL.md", "mine");
            pair.on("replica", |store| {
                store.set_setting("backup_auto_enabled", setting).unwrap();
            });
            let before = kept(&pair);
            pair.on("replica", |store| {
                assert!(leave(store).unwrap().is_none());
                assert!(!dir().exists());
                assert!(!is_replica());
                assert_eq!(auto_backup::is_enabled(store), enabled);
                let stored = store.get_setting("backup_auto_enabled").unwrap();
                assert_eq!(stored.as_deref(), Some(setting));
                assert_eq!(store.get_all_skills().unwrap().len(), 1);
                assert!(refuse_git_sync().is_ok());
            });
            assert_eq!(kept(&pair), before);
        }
    }

    #[test]
    fn after_leaving_identical_skills_are_adopted_again() {
        let pair = Pair::new();
        sync_one_skill(&pair);
        pair.on("replica", |store| drop(leave(store).unwrap()));
        let report = sync(&pair);
        assert!(report.plan.skills[0].action == Action::Adopt);
        assert!(report.saved_to.is_none());
    }

    #[test]
    fn only_a_replica_can_leave() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            let err = leave(store).err().unwrap();
            assert!(err.to_string().contains("not a replica"), "{err:#}");
        });
    }

    #[test]
    fn a_damaged_state_file_does_not_keep_a_replica() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            write(&dir(), "state.json", "{");
            leave(store).unwrap();
            assert!(!is_replica());
        });
    }

    #[test]
    fn a_stopped_apply_that_cannot_be_recovered_keeps_the_replica() {
        let pair = Pair::new();
        sync_one_skill(&pair);
        pair.on("replica", |store| {
            // A file where the work folder goes cannot be cleared away.
            let work = central_repo::skills_dir().join(".replica-work");
            write(&central_repo::skills_dir(), ".replica-work", "?");
            assert!(leave(store).is_err());
            assert!(current().unwrap().is_some());
            fs::remove_file(work).unwrap();
            leave(store).unwrap();
            assert!(!is_replica());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_leave_that_fails_partway_can_be_finished() {
        use std::os::unix::fs::PermissionsExt;
        let pair = Pair::new();
        sync_one_skill(&pair);
        pair.on("replica", |store| {
            // Written last, so that tmpfs lists it first.
            let state = dir().join("state.json");
            let body = fs::read(&state).unwrap();
            fs::remove_file(&state).unwrap();
            fs::write(&state, body).unwrap();
            let records = dir().join("skills");
            let mode =
                |mode| fs::set_permissions(&records, fs::Permissions::from_mode(mode)).unwrap();
            mode(0o555);
            // Root removes it anyway.
            if fs::File::create(records.join("probe")).is_ok() {
                mode(0o755);
                return;
            }
            assert!(leave(store).is_err());
            assert!(current().unwrap().is_some());
            mode(0o755);
            leave(store).unwrap();
            assert!(!dir().exists());
        });
    }

    #[test]
    fn status_on_a_machine_that_is_no_replica_has_no_source() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            let status = status(store, false).unwrap();
            assert_eq!(status.protocol, PROTOCOL);
            assert_eq!(status.source, None);
            assert_eq!(status.last_applied_at, None);
            assert_eq!((status.skills, status.edited.len()), (0, 0));
            assert_eq!(status.saved_copies, None);
        });
    }

    #[test]
    fn status_lists_edited_skills() {
        let pair = Pair::new();
        for name in ["edited", "gone", "ignored", "moved", "replaced", "same"] {
            pair.skill(
                "source",
                name,
                &[("SKILL.md", name), (".gitignore", ".env\n")],
            );
        }
        sync(&pair);
        let library = pair.library("replica");
        write(&library, "edited/SKILL.md", "mine");
        write(&library, "ignored/.env", "secret");
        fs::remove_dir_all(library.join("gone")).unwrap();
        fs::remove_dir_all(library.join("replaced")).unwrap();
        write(&library, "replaced", "a file");
        pair.on("replica", |store| {
            let skills = store.get_all_skills().unwrap();
            let mut moved = skills.into_iter().find(|s| s.name == "moved").unwrap();
            let place = library.join("group/moved");
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::rename(&moved.central_path, &place).unwrap();
            moved.central_path = place.to_string_lossy().into_owned();
            store.upsert_skill(&moved).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        let saved = library.parent().unwrap().join("replica-saved");
        write(&saved, "then/s/SKILL.md", "mine");
        let before = kept(&pair);
        pair.on("replica", |store| {
            let rows = store.get_all_skills().unwrap().len();
            let found = status(store, false).unwrap();
            let state = current().unwrap().unwrap();
            assert_eq!(found.source, Some(state.source));
            assert_eq!(found.last_applied_at, Some(state.last_applied_at));
            assert_eq!(found.skills, 6);
            // "gone" lost its row at launch, and "replaced" holds a file.
            assert_eq!(found.edited, ["edited", "replaced"]);
            assert_eq!(found.saved_copies.as_deref(), Some(saved.as_path()));
            assert_eq!(store.get_all_skills().unwrap().len(), rows);
        });
        assert_eq!(kept(&pair), before);
    }

    #[cfg(unix)]
    #[test]
    fn status_lists_a_skill_that_cannot_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let pair = Pair::new();
        sync_one_skill(&pair);
        pair.on("replica", |store| {
            let file = central_repo::skills_dir().join("s/SKILL.md");
            let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            mode(0o000);
            // Root reads it anyway.
            if fs::File::open(&file).is_err() {
                assert_eq!(status(store, false).unwrap().edited, ["s"]);
            }
            mode(0o644);
        });
    }

    #[test]
    fn status_reports_an_unreadable_state_file() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            write(&dir(), "state.json", "{");
            assert!(status(store, false).is_err());
        });
    }

    #[test]
    fn an_unreadable_state_file_is_an_error_and_counts_as_a_replica() {
        let pair = Pair::new();
        pair.on("replica", |_| {
            assert!(current().unwrap().is_none());
            assert!(!is_replica());
            write(&dir(), "state.json", "{");
            assert!(current().is_err());
            assert!(is_replica());
        });
    }
}
