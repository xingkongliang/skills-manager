//! Give a library skill the name its `SKILL.md` now carries, keeping its ID
//! (#584).
//!
//! The order is chosen so a crash never leaves the metadata naming a directory
//! that is not there (the next launch would drop the skill, with its ID, tags
//! and presets), nor an agent without the skill: the directory is copied, the
//! records are switched to the copy, each new deployment is made before the old
//! one is removed, and only then is the old directory deleted.
//!
//! Nothing is locked against other programs, so a folder can appear at a
//! destination after the checks. Only what this rename created is ever undone.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

use super::skill_store::{SkillRecord, SkillStore, SkillTargetRecord};
use super::sync_engine::{self, ReplacePolicy, SyncMode, TargetState};
use super::{central_repo, scenario_service, skill_metadata, sync_metadata, tool_adapters};

#[derive(Debug, Serialize)]
pub struct RenameReport {
    pub skill_id: String,
    pub old_name: String,
    pub new_name: String,
    pub old_path: String,
    pub new_path: String,
    /// False when name and directory already match.
    pub changed: bool,
    pub dry_run: bool,
    pub deployments: Vec<RenamedDeployment>,
    /// Project copies of this skill, which are left as they are.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub project_copies: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RenamedDeployment {
    /// More than one when agents share the folder.
    pub agents: Vec<String>,
    pub mode: String,
    pub from: String,
    pub to: String,
}

/// One folder entry in an agent directory and the records naming it.
struct Place {
    rows: Vec<SkillTargetRecord>,
    from: PathBuf,
    to: PathBuf,
    mode: SyncMode,
}

struct Plan {
    skill: SkillRecord,
    new_name: String,
    old_dir: PathBuf,
    new_dir: PathBuf,
    places: Vec<Place>,
    /// Records of deployments that are no longer on disk.
    gone: Vec<SkillTargetRecord>,
    project_copies: Vec<String>,
}

pub fn rename_skill(store: &SkillStore, skill_id: &str, dry_run: bool) -> Result<RenameReport> {
    rename_with(store, skill_id, dry_run, &|_| Ok(()))
}

/// `before_create` runs ahead of the library copy and of each new deployment, with
/// its path, so tests can interfere there.
fn rename_with(
    store: &SkillStore,
    skill_id: &str,
    dry_run: bool,
    before_create: &dyn Fn(&Path) -> Result<()>,
) -> Result<RenameReport> {
    sync_metadata::with_repo_lock("rename skill", || {
        let plan = plan_rename(store, skill_id)?;
        let report = RenameReport {
            skill_id: plan.skill.id.clone(),
            old_name: plan.skill.name.clone(),
            new_name: plan.new_name.clone(),
            old_path: plan.skill.central_path.clone(),
            new_path: plan.new_dir.to_string_lossy().to_string(),
            changed: plan.skill.name != plan.new_name || plan.old_dir != plan.new_dir,
            dry_run,
            deployments: plan
                .places
                .iter()
                .map(|place| RenamedDeployment {
                    agents: place.rows.iter().map(|row| row.tool.clone()).collect(),
                    mode: place.mode.as_str().to_string(),
                    from: place.from.to_string_lossy().to_string(),
                    to: place.to.to_string_lossy().to_string(),
                })
                .collect(),
            project_copies: plan.project_copies.clone(),
        };
        if !dry_run && report.changed {
            apply(store, &plan, before_create)?;
        }
        Ok(report)
    })
}

/// Every check, and no write.
fn plan_rename(store: &SkillStore, skill_id: &str) -> Result<Plan> {
    let skill = store
        .get_skill_by_id(skill_id)?
        .ok_or_else(|| anyhow!("skill not found: {skill_id}"))?;
    let old_dir = crate::commands::skills::library_dir(&skill.central_path)?;
    let root = central_repo::skills_dir();
    if sync_engine::classify_target(&old_dir, None)? != TargetState::RealDir
        || !old_dir.canonicalize()?.starts_with(root.canonicalize()?)
    {
        bail!(
            "cannot rename: {} is not a directory inside the library",
            old_dir.display()
        );
    }

    let declared = skill_metadata::parse_skill_md(&old_dir)
        .name
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| anyhow!("cannot rename: SKILL.md has no name"))?;
    // The rule an install applies. A leading dot would hide the folder, or
    // collide with `.git` and `.skills-manager`.
    let new_name = skill_metadata::sanitize_skill_name(&declared)
        .filter(|name| !name.starts_with('.'))
        .ok_or_else(|| anyhow!("cannot rename: unusable name in SKILL.md: '{declared}'"))?;
    let old_dir_name = file_name(&old_dir)?;
    let new_dir = if old_dir_name == new_name {
        old_dir.clone()
    } else {
        old_dir.with_file_name(&new_name)
    };
    let mut plan = Plan {
        skill,
        new_name,
        old_dir,
        new_dir,
        places: Vec::new(),
        gone: Vec::new(),
        project_copies: Vec::new(),
    };
    if plan.skill.name == plan.new_name && plan.old_dir == plan.new_dir {
        return Ok(plan);
    }

    let wanted = key(&plan.new_name);
    for other in store.get_all_skills()? {
        if other.id == plan.skill.id {
            continue;
        }
        let other_dir = Path::new(&other.central_path);
        if key(&other.name) == wanted || file_name(other_dir).is_ok_and(|n| key(&n) == wanted) {
            bail!(
                "cannot rename: the library already has a skill called '{}' ({})",
                other.name,
                other.id
            );
        }
        if other_dir.starts_with(&plan.old_dir) {
            bail!(
                "cannot rename: skill '{}' lives inside {}",
                other.name,
                plan.old_dir.display()
            );
        }
    }
    if plan.old_dir == plan.new_dir {
        return Ok(plan);
    }
    if let Some(taken) = squatter(&plan.new_dir, Some(&old_dir_name))? {
        bail!("cannot rename: {} already exists", taken.display());
    }
    if let Some(link) = first_link_inside(&plan.old_dir)? {
        bail!(
            "cannot rename: the library copy holds a link ({})",
            link.display()
        );
    }

    plan_deployments(store, &mut plan)?;
    refuse_unrecorded_links(store, &plan)?;
    plan.project_copies = project_copies(store, &plan)?;
    Ok(plan)
}

fn plan_deployments(store: &SkillStore, plan: &mut Plan) -> Result<()> {
    let all = store.get_all_targets()?;
    let live = scenario_service::live_records(store, &all);
    let mut memo = Default::default();
    let mut places: Vec<(PathBuf, Vec<SkillTargetRecord>)> = Vec::new();
    for row in all.iter().filter(|row| row.skill_id == plan.skill.id) {
        let place = scenario_service::ownership_key(Path::new(&row.target_path), &mut memo);
        match places.iter_mut().find(|(known, _)| *known == place) {
            Some((_, rows)) => rows.push(row.clone()),
            None => places.push((place, vec![row.clone()])),
        }
    }

    for (place, rows) in places {
        let from = PathBuf::from(&rows[0].target_path);
        let state = sync_engine::classify_target(&from, Some(&plan.old_dir))?;
        if state == TargetState::Absent {
            plan.gone.extend(rows);
            continue;
        }
        if all.iter().any(|row| {
            row.skill_id != plan.skill.id
                && scenario_service::ownership_key(Path::new(&row.target_path), &mut memo) == place
        }) {
            bail!(
                "cannot rename: another skill also has a record for {}",
                from.display()
            );
        }
        let mode = match state {
            TargetState::LinkToSource if rows.iter().all(|r| r.mode == "symlink") => {
                SyncMode::Symlink
            }
            TargetState::RealDir if rows.iter().all(|r| r.mode == "copy") => SyncMode::Copy,
            _ => bail!(
                "cannot rename: {} is not what Skills Manager deployed there",
                from.display()
            ),
        };
        // A disabled, removed or moved agent's folder is not written to.
        if let Some(row) = rows
            .iter()
            .find(|r| !live.contains(&(r.skill_id.clone(), r.tool.clone())))
        {
            bail!(
                "cannot rename: agent '{}' is disabled or no longer reads {}. Enable it, or \
                 run `skills undeploy` for it first",
                row.tool,
                from.display()
            );
        }
        let to = from.with_file_name(&plan.new_name);
        if let Some(taken) = squatter(&to, Some(&file_name(&from)?))? {
            bail!("cannot rename: {} already exists", taken.display());
        }
        plan.places.push(Place {
            rows,
            from,
            to,
            mode,
        });
    }

    let tools: Vec<String> = plan
        .places
        .iter()
        .flat_map(|place| place.rows.iter().map(|row| row.tool.clone()))
        .collect();
    let edited = scenario_service::edited_copy_conflicts(
        store,
        std::slice::from_ref(&plan.skill.id),
        &tools,
    )?;
    if !edited.is_empty() {
        let summary = format!(
            "Refusing to rename, nothing was changed: {}",
            edited
                .iter()
                .map(|c| format!("{} {}", c.path, c.reason))
                .collect::<Vec<_>>()
                .join("; ")
        );
        return Err(super::error::AppError::target_conflict(summary, edited).into());
    }
    Ok(())
}

/// Links in agent folders that point at the library directory without a record
/// would be left dangling.
fn refuse_unrecorded_links(store: &SkillStore, plan: &Plan) -> Result<()> {
    let mut memo = Default::default();
    let known: Vec<PathBuf> = plan
        .places
        .iter()
        .map(|place| scenario_service::ownership_key(&place.from, &mut memo))
        .collect();
    for adapter in tool_adapters::all_tool_adapters(store) {
        let mut dirs = adapter.additional_existing_scan_dirs();
        dirs.push(adapter.skills_dir());
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries {
                let path = entry?.path();
                if points_into(&path, &plan.old_dir)
                    && !known.contains(&scenario_service::ownership_key(&path, &mut memo))
                {
                    bail!(
                        "cannot rename: {} links to this skill but Skills Manager has no record \
                         of it. Remove the link first",
                        path.display()
                    );
                }
            }
        }
    }
    Ok(())
}

/// Project deployments have no records. A link to the library directory would
/// break, so it is refused; a copy stands on its own and is only listed.
fn project_copies(store: &SkillStore, plan: &Plan) -> Result<Vec<String>> {
    let mut copies = Vec::new();
    for project in store.get_all_projects()? {
        if !Path::new(&project.path).exists() {
            continue;
        }
        for found in crate::commands::projects::plan_project_undeploy(
            store,
            &project.id,
            std::slice::from_ref(&plan.skill.id),
            &[],
        )? {
            if points_into(Path::new(&found.path), &plan.old_dir) {
                bail!(
                    "cannot rename: {} is a project link to this skill. Run `projects undeploy` \
                     first, and deploy to the project again afterwards",
                    found.path
                );
            }
            copies.push(found.path);
        }
    }
    copies.sort();
    copies.dedup();
    Ok(copies)
}

fn apply(
    store: &SkillStore,
    plan: &Plan,
    before_create: &dyn Fn(&Path) -> Result<()>,
) -> Result<()> {
    let moves = plan.old_dir != plan.new_dir;
    // On a case-insensitive disk `Foo` and `foo` are one directory: it is
    // renamed in place, and the old path keeps resolving.
    let in_place = moves && same_entry(&plan.old_dir, &plan.new_dir)?;
    let repointed: Vec<(String, String, String)> = store
        .get_all_skills()?
        .into_iter()
        .filter_map(|skill| {
            let old = skill.source_ref.filter(|_| moves)?;
            let rest = Path::new(&old).strip_prefix(&plan.old_dir).ok()?;
            let new = if rest.as_os_str().is_empty() {
                plan.new_dir.clone()
            } else {
                plan.new_dir.join(rest)
            };
            Some((skill.id, old.clone(), new.to_string_lossy().to_string()))
        })
        .collect();

    if in_place {
        std::fs::rename(&plan.old_dir, &plan.new_dir)?;
    } else if moves {
        before_create(&plan.new_dir)?;
        // Fails if anything is there, so from here on the directory is ours.
        std::fs::create_dir(&plan.new_dir)
            .with_context(|| format!("cannot create {}", plan.new_dir.display()))?;
        if let Err(err) = copy_into(&plan.old_dir, &plan.new_dir) {
            let _ = std::fs::remove_dir_all(&plan.new_dir);
            return Err(err.context("cannot copy the library directory"));
        }
    }

    let mut removed: Vec<&Place> = Vec::new();
    let mut deployed: Vec<(&Place, SyncMode)> = Vec::new();
    let result = (|| -> Result<()> {
        let mut record = store
            .get_skill_by_id(&plan.skill.id)?
            .ok_or_else(|| anyhow!("skill not found: {}", plan.skill.id))?;
        record.name = plan.new_name.clone();
        record.central_path = plan.new_dir.to_string_lossy().to_string();
        record.updated_at = chrono::Utc::now().timestamp_millis();
        store.upsert_skill(&record)?;
        for (id, _, new) in &repointed {
            store.update_skill_source_ref(id, new)?;
        }
        sync_metadata::write_all_from_db_unlocked(store)?;

        for place in &plan.places {
            if !sync_engine::matches_recorded_deployment(&place.from, place.mode.as_str())? {
                bail!("{} changed during the rename", place.from.display());
            }
            let swapped = same_entry(&place.from, &place.to)?;
            // Noted only once it is made: `sync_skill` leaves nothing of its own
            // when it fails, so what is there then belongs to someone else.
            if swapped {
                let (mode, aside) = swap(&plan.new_dir, place, before_create)?;
                deployed.push((place, mode));
                removed.push(place);
                sync_engine::remove_recorded_target(&aside, place.mode.as_str())
                    .with_context(|| format!("cannot remove {}", aside.display()))?;
            } else {
                before_create(&place.to)?;
                let mode = sync_engine::sync_skill(
                    &plan.new_dir,
                    &place.to,
                    place.mode,
                    ReplacePolicy::NoClobber,
                )?;
                deployed.push((place, mode));
            }
            let mode = deployed[deployed.len() - 1].1;
            for row in &place.rows {
                store.insert_target(&SkillTargetRecord {
                    target_path: place.to.to_string_lossy().to_string(),
                    mode: mode.as_str().to_string(),
                    synced_at: Some(chrono::Utc::now().timestamp_millis()),
                    source_hash: record.content_hash.clone(),
                    ..row.clone()
                })?;
            }
            if !swapped {
                // Noted first: an open file can stop the removal halfway.
                removed.push(place);
                sync_engine::remove_recorded_target(&place.from, place.mode.as_str())
                    .with_context(|| format!("cannot remove {}", place.from.display()))?;
            }
        }
        for row in &plan.gone {
            store.delete_target(&row.skill_id, &row.tool)?;
        }
        Ok(())
    })();

    if let Err(err) = result {
        return Err(
            match roll_back(store, plan, in_place, &deployed, &removed, &repointed) {
                Ok(()) => err.context("rename failed and was undone"),
                Err(undo) => err.context(format!(
                    "rename failed, and undoing it failed too ({undo:#}). Check {} and {}",
                    plan.old_dir.display(),
                    plan.new_dir.display()
                )),
            },
        );
    }

    if moves && !in_place {
        std::fs::remove_dir_all(&plan.old_dir).with_context(|| {
            format!(
                "the skill was renamed, but the old directory {} could not be deleted",
                plan.old_dir.display()
            )
        })?;
    }
    Ok(())
}

/// Whether `to` is `from` under another spelling, on a disk that ignores case.
/// The name has to match too: a folder of someone else's can appear at `to`.
fn same_entry(from: &Path, to: &Path) -> Result<bool> {
    Ok(key(&file_name(from)?) == key(&file_name(to)?) && std::fs::symlink_metadata(to).is_ok())
}

/// Replaces a deployment whose old and new path are one entry. The new one is
/// made next to it first, so the agent is without the skill only between two
/// renames. Returns its mode, and where the old one now is.
fn swap(
    source: &Path,
    place: &Place,
    before_create: &dyn Fn(&Path) -> Result<()>,
) -> Result<(SyncMode, PathBuf)> {
    let id = uuid::Uuid::new_v4();
    let fresh = place.to.with_file_name(format!(".rename-new-{id}"));
    let aside = place.to.with_file_name(format!(".rename-old-{id}"));
    before_create(&place.to)?;
    let mode = sync_engine::sync_skill(source, &fresh, place.mode, ReplacePolicy::NoClobber)?;
    let swapped = std::fs::rename(&place.from, &aside).and_then(|()| {
        std::fs::rename(&fresh, &place.to).inspect_err(|_| {
            let _ = std::fs::rename(&aside, &place.from);
        })
    });
    if let Err(err) = swapped {
        let _ = sync_engine::remove_recorded_target(&fresh, mode.as_str());
        return Err(err).with_context(|| format!("cannot replace {}", place.from.display()));
    }
    Ok((mode, aside))
}

/// Goes on past a failed step, so one stuck file does not keep the rest from
/// being restored. The error lists every step that failed.
fn roll_back(
    store: &SkillStore,
    plan: &Plan,
    in_place: bool,
    deployed: &[(&Place, SyncMode)],
    removed: &[&Place],
    repointed: &[(String, String, String)],
) -> Result<()> {
    let mut failed: Vec<String> = Vec::new();
    for (place, mode) in deployed {
        if let Err(err) = sync_engine::remove_recorded_target(&place.to, mode.as_str()) {
            failed.push(format!("{}: {err:#}", place.to.display()));
        }
    }
    if in_place {
        if let Err(err) = std::fs::rename(&plan.new_dir, &plan.old_dir) {
            failed.push(format!("{}: {err}", plan.new_dir.display()));
        }
    }
    for place in removed {
        if let Err(err) = restore(&plan.old_dir, place) {
            failed.push(format!("{}: {err:#}", place.from.display()));
        }
    }
    let records = (|| -> Result<()> {
        store.upsert_skill(&plan.skill)?;
        for (id, old, _) in repointed {
            store.update_skill_source_ref(id, old)?;
        }
        for row in plan.places.iter().flat_map(|p| &p.rows).chain(&plan.gone) {
            store.insert_target(row)?;
        }
        sync_metadata::write_all_from_db_unlocked(store)
    })();
    if let Err(err) = records {
        failed.push(format!("library records: {err:#}"));
    } else if !in_place && plan.old_dir != plan.new_dir {
        // Last: until the records are back, they name this directory.
        if let Err(err) = std::fs::remove_dir_all(&plan.new_dir) {
            failed.push(format!("{}: {err}", plan.new_dir.display()));
        }
    }
    if !failed.is_empty() {
        bail!("{}", failed.join("; "));
    }
    Ok(())
}

fn restore(source: &Path, place: &Place) -> Result<()> {
    let state = sync_engine::classify_target(&place.from, None)?;
    if place.mode == SyncMode::Copy && state == TargetState::RealDir {
        // Half deleted. What is left may be in use, so only the gaps are filled.
        return fill_gaps(source, &place.from);
    }
    sync_engine::sync_skill(source, &place.from, place.mode, ReplacePolicy::NoClobber)?;
    Ok(())
}

/// Copies what `to` lacks. `.git` is left out, as in every deployed copy.
fn fill_gaps(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            if entry.file_name() != ".git" {
                fill_gaps(&entry.path(), &dest)?;
            }
        } else if !dest.exists() {
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

fn key(name: &str) -> String {
    sync_metadata::path_key(name)
}

fn file_name(path: &Path) -> Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| anyhow!("no directory name in {}", path.display()))
}

/// Anything already at `path`, under any spelling of its last component, other
/// than the entry called `own`, which is the one being renamed.
fn squatter(path: &Path, own: Option<&str>) -> Result<Option<PathBuf>> {
    let (Some(parent), wanted) = (path.parent(), key(&file_name(path)?)) else {
        return Ok(None);
    };
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if Some(name.as_str()) != own && key(&name) == wanted {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

/// Whether `path` is a symlink or junction resolving to `dir` or inside it.
fn points_into(path: &Path, dir: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        && matches!(
            (path.canonicalize(), dir.canonicalize()),
            (Ok(target), Ok(dir)) if target.starts_with(&dir)
        )
}

fn first_link_inside(dir: &Path) -> Result<Option<PathBuf>> {
    for entry in walkdir::WalkDir::new(dir).min_depth(1) {
        let entry = entry?;
        if entry.path_is_symlink() {
            return Ok(Some(entry.into_path()));
        }
    }
    Ok(None)
}

/// Every file, `.git` included: this is a move, not an install.
fn copy_into(from: &Path, to: &Path) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            std::fs::create_dir(&dest)?;
            copy_into(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::core::skill_store::ScenarioRecord;
    use crate::core::tool_adapters::{CustomToolDef, ToolCategory};
    use crate::core::tool_service;

    struct Fx {
        _guard: std::sync::MutexGuard<'static, ()>,
        tmp: tempfile::TempDir,
        store: SkillStore,
        old: PathBuf,
        new: PathBuf,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            central_repo::set_runtime_skills_dir_override(None);
            central_repo::set_runtime_base_dir_override(None);
        }
    }

    impl Fx {
        fn agent(&self, key: &str) -> PathBuf {
            self.tmp.path().join(key)
        }

        fn state(&self) -> (String, String, Vec<(String, String, String)>) {
            let skill = self.store.get_skill_by_id("id-1").unwrap().unwrap();
            let mut rows: Vec<_> = self
                .store
                .get_all_targets()
                .unwrap()
                .into_iter()
                .map(|r| (r.tool, r.target_path, r.mode))
                .collect();
            rows.sort();
            (skill.name, skill.central_path, rows)
        }

        fn assert_untouched(&self, before: &(String, String, Vec<(String, String, String)>)) {
            assert_eq!(&self.state(), before);
            assert!(self.old.join("SKILL.md").is_file());
            assert!(self.agent("linked").join("foo/SKILL.md").is_file());
            assert!(self.agent("copied").join("foo/SKILL.md").is_file());
        }

        /// Refused both ways, with `text` in the message and nothing changed.
        fn assert_refused(&self, text: &str) {
            let before = self.state();
            for dry_run in [true, false] {
                let err = rename_skill(&self.store, "id-1", dry_run).unwrap_err();
                assert!(format!("{err:#}").contains(text), "{err:#}");
                self.assert_untouched(&before);
            }
        }
    }

    fn record(id: &str, name: &str, dir: &Path) -> SkillRecord {
        SkillRecord {
            id: id.into(),
            name: name.into(),
            description: None,
            source_type: "local".into(),
            source_ref: Some(dir.to_string_lossy().to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: dir.to_string_lossy().to_string(),
            content_hash: None,
            enabled: true,
            created_at: 1,
            updated_at: 1,
            status: "ok".into(),
            update_status: "local_only".into(),
            last_checked_at: None,
            last_check_error: None,
        }
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
        fs::write(dir.join("sub/data.txt"), "payload").unwrap();
    }

    /// A skill in directory `old` whose SKILL.md says `new`, tagged, in a
    /// preset, linked into one agent and copied into another.
    fn fixture(old: &str, new: &str) -> Fx {
        let guard = central_repo::test_base_dir_lock();
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let skills = base.join("skills");
        fs::create_dir_all(&skills).unwrap();
        central_repo::set_runtime_base_dir_override(Some(base));
        central_repo::set_runtime_skills_dir_override(Some(skills.clone()));
        let store = SkillStore::new(&tmp.path().join("db.sqlite")).unwrap();
        let fx = Fx {
            old: skills.join(old),
            new: skills.join(new),
            _guard: guard,
            tmp,
            store,
        };
        write_skill(&fx.old, new);
        let agents: Vec<_> = ["linked", "copied"]
            .iter()
            .map(|key| {
                fs::create_dir_all(fx.agent(key)).unwrap();
                CustomToolDef {
                    key: key.to_string(),
                    display_name: key.to_string(),
                    skills_dir: fx.agent(key).to_string_lossy().to_string(),
                    project_relative_skills_dir: None,
                    category: ToolCategory::Coding,
                    icon: None,
                }
            })
            .collect();
        tool_service::set_custom_tools(&fx.store, &agents).unwrap();
        fx.store
            .insert_skill(&record("id-1", old, &fx.old))
            .unwrap();
        fx.store
            .set_tags_for_skill("id-1", &["web".to_string()])
            .unwrap();
        fx.store
            .insert_scenario(&ScenarioRecord {
                id: "p1".into(),
                name: "P".into(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        fx.store.add_skill_to_scenario("p1", "id-1").unwrap();
        fx.store
            .set_scenario_skill_tool_enabled("p1", "id-1", "linked", true)
            .unwrap();
        for (tool, mode) in [("linked", SyncMode::Symlink), ("copied", SyncMode::Copy)] {
            let to = fx.agent(tool).join(old);
            let actual =
                sync_engine::sync_skill(&fx.old, &to, mode, ReplacePolicy::NoClobber).unwrap();
            fx.store
                .insert_target(&SkillTargetRecord {
                    id: tool.into(),
                    skill_id: "id-1".into(),
                    tool: tool.into(),
                    target_path: to.to_string_lossy().to_string(),
                    mode: actual.as_str().into(),
                    status: "ok".into(),
                    synced_at: Some(1),
                    last_error: None,
                    source_hash: None,
                })
                .unwrap();
        }
        sync_metadata::write_all_from_db(&fx.store).unwrap();
        fx
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n != ".skills-manager")
            .collect();
        names.sort();
        names
    }

    fn assert_renamed(fx: &Fx, new: &str) {
        let (name, path, rows) = fx.state();
        assert_eq!(name, new);
        assert_eq!(path, fx.new.to_string_lossy());
        assert_eq!(names(fx.new.parent().unwrap()), [new]);
        for (tool, target, _) in &rows {
            assert_eq!(Path::new(target), fx.agent(tool).join(new));
            assert_eq!(names(&fx.agent(tool)), [new]);
            assert_eq!(
                fs::read_to_string(Path::new(target).join("sub/data.txt")).unwrap(),
                "payload"
            );
        }
        assert_eq!(rows.len(), 2);
        assert_eq!(fx.store.get_tags_map().unwrap()["id-1"], ["web"]);
        assert_eq!(fx.store.get_skill_ids_for_scenario("p1").unwrap(), ["id-1"]);
        assert_eq!(
            fx.store
                .get_enabled_tools_for_scenario_skill("p1", "id-1")
                .unwrap(),
            ["linked"]
        );
    }

    #[test]
    fn renames_both_deployment_modes_and_survives_a_reindex() {
        let fx = fixture("foo", "bar");
        let report = rename_skill(&fx.store, "id-1", false).unwrap();
        assert!(report.changed);
        assert_eq!(report.deployments.len(), 2);
        assert_renamed(&fx, "bar");
        assert!(points_into(&fx.agent("linked").join("bar"), &fx.new));
        assert_eq!(
            fx.store
                .get_skill_by_id("id-1")
                .unwrap()
                .unwrap()
                .source_ref,
            Some(fx.new.to_string_lossy().to_string())
        );
        sync_metadata::reindex_from_metadata(&fx.store).unwrap();
        assert_renamed(&fx, "bar");

        let again = rename_skill(&fx.store, "id-1", false).unwrap();
        assert!(!again.changed && again.deployments.is_empty());
    }

    #[test]
    fn dry_run_changes_nothing() {
        let fx = fixture("foo", "bar");
        let before = fx.state();
        let report = rename_skill(&fx.store, "id-1", true).unwrap();
        assert_eq!(report.new_name, "bar");
        assert_eq!(report.deployments.len(), 2);
        fx.assert_untouched(&before);
        assert!(!fx.new.exists());
    }

    #[test]
    fn refuses_a_name_another_skill_has() {
        let fx = fixture("foo", "bar");
        let elsewhere = fx.old.with_file_name("other");
        write_skill(&elsewhere, "BAR");
        fx.store
            .insert_skill(&record("id-2", "BAR", &elsewhere))
            .unwrap();
        fx.assert_refused("already has a skill");
    }

    #[test]
    fn refuses_a_foreign_folder_in_the_library() {
        let fx = fixture("foo", "bar");
        fs::create_dir_all(&fx.new).unwrap();
        fx.assert_refused("already exists");
    }

    #[test]
    fn refuses_a_foreign_folder_at_an_agent() {
        let fx = fixture("foo", "bar");
        let mine = fx.agent("copied").join("bar");
        fs::create_dir_all(&mine).unwrap();
        fx.assert_refused("already exists");
        assert!(!fx.new.exists());
    }

    #[test]
    fn refuses_an_edited_copy() {
        let fx = fixture("foo", "bar");
        let note = fx.agent("copied").join("foo/notes.txt");
        fs::write(&note, "mine").unwrap();
        fx.assert_refused("content not in the library");
        assert_eq!(fs::read_to_string(note).unwrap(), "mine");
    }

    #[test]
    fn refuses_a_disabled_agent_and_an_unrecorded_link() {
        let fx = fixture("foo", "bar");
        fx.store
            .set_setting("disabled_tools", "[\"copied\"]")
            .unwrap();
        fx.assert_refused("is disabled");
        fx.store.set_setting("disabled_tools", "[]").unwrap();
        let alias = fx.agent("linked").join("alias");
        sync_engine::sync_skill(&fx.old, &alias, SyncMode::Symlink, ReplacePolicy::NoClobber)
            .unwrap();
        fx.assert_refused("has no record");
    }

    #[test]
    fn a_failed_deployment_puts_everything_back() {
        let fx = fixture("foo", "bar");
        let before = fx.state();
        let calls = std::cell::Cell::new(0);
        // The library copy is the first call. Fail at the second place, after one
        // was already replaced.
        let err = rename_with(&fx.store, "id-1", false, &|_| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                bail!("boom");
            }
            Ok(())
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("was undone"), "{err:#}");
        fx.assert_untouched(&before);
        assert!(!fx.new.exists());
        for agent in ["linked", "copied"] {
            assert_eq!(names(&fx.agent(agent)), ["foo"]);
        }
        sync_metadata::reindex_from_metadata(&fx.store).unwrap();
        assert_eq!(fx.state().1, before.1);
    }

    #[test]
    fn a_folder_that_appears_during_the_rename_is_left_alone() {
        for at in ["library", "linked", "copied"] {
            let fx = fixture("foo", "bar");
            let before = fx.state();
            let foreign = match at {
                "library" => fx.new.clone(),
                agent => fx.agent(agent).join("bar"),
            };
            rename_with(&fx.store, "id-1", false, &|path| {
                if path == foreign {
                    fs::create_dir(path)?;
                    fs::write(path.join("notes.txt"), "mine")?;
                }
                Ok(())
            })
            .unwrap_err();
            assert_eq!(
                fs::read_to_string(foreign.join("notes.txt")).unwrap(),
                "mine",
                "{at}"
            );
            assert_eq!(names(&foreign), ["notes.txt"]);
            fx.assert_untouched(&before);
            assert_eq!(fx.new.exists(), at == "library");
        }
    }

    /// A crash then leaves every agent with the skill.
    #[test]
    fn the_old_deployment_stays_until_the_new_one_is_made() {
        for old in ["foo", "Bar"] {
            let fx = fixture(old, "bar");
            let seen = std::cell::Cell::new(0);
            rename_with(&fx.store, "id-1", false, &|path| {
                if !path.starts_with(fx.new.parent().unwrap()) {
                    assert!(path.with_file_name(old).join("SKILL.md").is_file());
                    seen.set(seen.get() + 1);
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(seen.get(), 2);
            assert_renamed(&fx, "bar");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_half_deleted_copy_is_filled_up_again() {
        use std::os::windows::fs::OpenOptionsExt;

        let fx = fixture("foo", "bar");
        let before = fx.state();
        let copy = fx.agent("copied").join("foo");
        let open = std::cell::RefCell::new(None);
        // While the link is replaced, open a file of the copy without allowing
        // its deletion.
        let err = rename_with(&fx.store, "id-1", false, &|_| {
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(copy.join("sub/data.txt"))?;
            *open.borrow_mut() = Some(file);
            Ok(())
        })
        .unwrap_err();
        assert!(open.borrow().is_some());
        let text = format!("{err:#}");
        assert!(
            text.contains("was undone") && text.contains("cannot remove"),
            "{text}"
        );
        fx.assert_untouched(&before);
        assert!(!fx.new.exists());
        assert_eq!(fs::read(copy.join("sub/data.txt")).unwrap(), b"payload");
        assert_eq!(names(&fx.agent("linked")), ["foo"]);
        assert_eq!(names(&fx.agent("copied")), ["foo"]);
    }

    #[test]
    fn a_directory_that_already_matches_only_gets_the_name() {
        let fx = fixture("foo", "foo");
        let mut skill = fx.store.get_skill_by_id("id-1").unwrap().unwrap();
        skill.name = "custom".into();
        fx.store.upsert_skill(&skill).unwrap();
        let rows = fx.state().2;
        let report = rename_skill(&fx.store, "id-1", false).unwrap();
        assert!(report.changed && report.deployments.is_empty());
        assert_eq!(fx.state(), ("foo".into(), skill.central_path, rows));
    }

    #[test]
    fn renames_case_only() {
        let fx = fixture("Foo", "foo");
        rename_skill(&fx.store, "id-1", false).unwrap();
        assert_renamed(&fx, "foo");
        sync_metadata::reindex_from_metadata(&fx.store).unwrap();
        assert_renamed(&fx, "foo");
    }

    #[test]
    fn agents_sharing_a_folder_are_moved_together() {
        let fx = fixture("foo", "bar");
        let mut tools = tool_service::get_custom_tools(&fx.store);
        let mut twin = tools[0].clone();
        twin.key = "twin".into();
        tools.push(twin);
        tool_service::set_custom_tools(&fx.store, &tools).unwrap();
        let mut row = fx.store.get_targets_for_skill("id-1").unwrap()[0].clone();
        row.id = "twin".into();
        row.tool = "twin".into();
        row.target_path = fx
            .agent(&tools[0].key)
            .join("foo")
            .to_string_lossy()
            .to_string();
        row.mode = fx
            .state()
            .2
            .iter()
            .find(|r| r.0 == tools[0].key)
            .unwrap()
            .2
            .clone();
        fx.store.insert_target(&row).unwrap();
        let report = rename_skill(&fx.store, "id-1", false).unwrap();
        assert_eq!(report.deployments.len(), 2);
        let expected = fx.agent(&tools[0].key).join("bar");
        let moved = fx
            .state()
            .2
            .iter()
            .filter(|r| Path::new(&r.1) == expected)
            .count();
        assert_eq!(moved, 2);
    }
}
