//! Carries out a plan, one skill at a time, so that a stop at any point loses
//! nothing and the next apply finishes the job.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::files::{file_entry, same_files, FileMap};
use super::package::{Package, PresetEntry, SkillEntry};
use super::plan::{
    self, as_received, collides, exists, holds_reason, inside, occupant, places, read_records,
    same_source, same_tags, scanned, skills_below, skills_by_path, Action, AgentAction, AgentStep,
    ItemStep, Places, Plan, ReplaceChoice,
};
use super::state::{self, ReceivedPreset, ReceivedSkill, ReplicaState, SourceInfo};
use crate::core::audit_log::AuditDraft;
use crate::core::scenario_service::{ownership_key, sync_single_skill_to_tool, DeployIntent};
use crate::core::skill_store::{ScenarioRecord, SkillRecord, SkillStore, SkillTargetRecord};
use crate::core::sync_engine::{self, TargetState};
use crate::core::sync_metadata::{self, path_key, relative_skill_path, SkillMetaFile};
use crate::core::{central_repo, content_hash, file_watcher, skill_metadata};

/// The system's error for a rename to another disk.
const OTHER_DISK: i32 = if cfg!(windows) { 17 } else { 18 };

#[derive(Serialize, Deserialize)]
pub struct Failure {
    pub name: String,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
pub struct ApplyReport {
    pub dry_run: bool,
    #[serde(flatten)]
    pub plan: Plan,
    pub saved_to: Option<PathBuf>,
    pub git_paused: bool,
    pub failed: Vec<Failure>,
}

/// Which skill's folder is in `.replica-work/old`.
#[derive(Serialize, Deserialize)]
struct Journal {
    old: String,
    new: Option<String>, // None when no folder takes its place
    local_id: String,
}

/// What an agent had at `target`, now in `.replica-work/agent`.
#[derive(Serialize, Deserialize)]
struct Aside {
    target: PathBuf,
    skill: String,
    agent: String,
    source: PathBuf,
    edited: bool,
}

impl Aside {
    /// Where a copy of it goes in the folder `saved`.
    fn copy(&self, saved: &Path) -> PathBuf {
        let name = self.target.file_name().unwrap_or_default();
        saved.join("agents").join(&self.agent).join(name)
    }
}

pub fn apply(
    store: &SkillStore,
    package: &Path,
    replace: &ReplaceChoice,
    dry_run: bool,
) -> Result<ApplyReport> {
    let package = Package::open(package)?;
    check_source(store, &package)?;
    // A source that sends the package itself puts the choice in it.
    let replace = match &package.manifest.sent {
        Some(choice) => choice,
        None => replace,
    };
    if dry_run {
        return Ok(ApplyReport {
            dry_run,
            plan: plan::build(store, &package, replace)?,
            saved_to: None,
            git_paused: state::is_replica(),
            failed: Vec::new(),
        });
    }
    sync_metadata::with_repo_lock("apply replica package", || {
        // Another apply may have finished while this one waited.
        check_source(store, &package)?;
        apply_locked(store, &package, replace)
    })
}

/// A replica has one source, and is never its own.
fn check_source(store: &SkillStore, package: &Package) -> Result<()> {
    let source = &package.manifest.source;
    if let Some(state) = state::current()?.filter(|state| state.source.id != source.id) {
        // Two machines can have the same name.
        let shown = |source: &SourceInfo| {
            let id: String = source.id.chars().take(8).collect();
            format!("{} ({id})", source.name)
        };
        bail!(
            "this library is a replica of {}, not of {}; run `replica leave` first",
            shown(&state.source),
            shown(source)
        );
    }
    ensure!(
        store.get_setting("replica_source_id")?.as_ref() != Some(&source.id),
        "this package was made on this machine; apply it on another one"
    );
    Ok(())
}

fn apply_locked(
    store: &SkillStore,
    package: &Package,
    replace: &ReplaceChoice,
) -> Result<ApplyReport> {
    let saved = new_saved_dir()?;
    let interrupted = exists(&work_dir())?;
    let lost = finish_stopped(store, &saved)?;
    let mut report = apply_plan(store, package, replace, saved, interrupted)
        .map_err(|err| with_failures(err, lost.as_slice()))?;
    report.failed.splice(0..0, lost);
    Ok(report)
}

/// `err`, and what failed before it, which no report will say any more.
pub(super) fn with_failures(err: anyhow::Error, failed: &[Failure]) -> anyhow::Error {
    if failed.is_empty() {
        return err;
    }
    let failed: Vec<_> = failed
        .iter()
        .map(|f| format!("{}: {}", f.name, f.message))
        .collect();
    anyhow!("{err:#}; {}", failed.join("; "))
}

fn apply_plan(
    store: &SkillStore,
    package: &Package,
    replace: &ReplaceChoice,
    saved: PathBuf,
    interrupted: bool,
) -> Result<ApplyReport> {
    let plan = plan::build(store, package, replace)?;

    // Written first, so that even an interrupted first apply pauses Git.
    let state_file = state::dir().join("state.json");
    let mut state = ReplicaState {
        source: plan.source.clone(),
        last_applied_at: state::current()?.map_or(0, |state| state.last_applied_at),
    };
    state::write_json(&state_file, &state)?;
    let copies = saved.clone();
    let partway = || {
        let copies = match exists(&copies) {
            Ok(false) => String::new(),
            _ => format!("; saved copies are in {}", copies.display()),
        };
        format!(
            "the apply stopped partway: some items may be applied, and Git sync is paused{copies}"
        )
    };
    // One skill's file alone would make a launch drop every other skill.
    if !sync_metadata::has_complete_skill_snapshot() {
        write_metadata(store).with_context(partway)?;
    }

    let run = Run {
        store,
        package,
        root: central_repo::skills_dir(),
        saved,
        undeployed: RefCell::default(),
    };
    let failed = run.all(&plan).with_context(partway)?;

    let changed = |step: &ItemStep| step.action == Action::Delete || step.action.syncs();
    let agents_changed =
        |step: &AgentStep| matches!(step.action, AgentAction::Deploy | AgentAction::Remove);
    if interrupted
        || plan.agents.iter().any(agents_changed)
        || state.last_applied_at == 0
        || plan
            .skills
            .iter()
            .chain(&plan.presets)
            .any(|step| changed(step) && step.action != Action::Unchanged)
    {
        state.last_applied_at = chrono::Utc::now().timestamp_millis();
        state::write_json(&state_file, &state).with_context(partway)?;
    }
    Ok(ApplyReport {
        dry_run: false,
        plan,
        saved_to: exists(&run.saved)?.then_some(run.saved),
        git_paused: state::is_replica(),
        failed,
    })
}

struct Run<'a> {
    store: &'a SkillStore,
    package: &'a Package,
    root: PathBuf,
    saved: PathBuf,
    /// The deployments the current skill step took away.
    undeployed: RefCell<Vec<SkillTargetRecord>>,
}

/// What the agent steps after a skill's swap need to know.
#[derive(Default)]
struct Synced {
    /// The files a copy of the skill can hold without an edit: the incoming
    /// ones, the received ones, and the library's before the swap.
    known: Vec<FileMap>,
    /// Agents that could not lose their old folder, and why.
    stuck: Vec<(String, anyhow::Error)>,
}

impl Run<'_> {
    /// Failing items are skipped and returned. An error means that a skill's
    /// folder could not be put back, or an agent's not even saved, so nothing
    /// more may be touched.
    fn all(&self, plan: &Plan) -> Result<Vec<Failure>> {
        let manifest = &self.package.manifest;
        let mut failed = Vec::new();
        let mut lost = Vec::new();
        let mut note = |name: &str, err: anyhow::Error| {
            failed.push(Failure {
                name: name.to_string(),
                message: format!("{err:#}"),
            })
        };

        // Before the skills: deleting one takes it out of its presets.
        for step in plan.presets.iter().filter(|step| step.save_copy) {
            self.save_presets(step)?;
        }
        reached("presets saved");

        // `plan.skills` is the manifest's skills in order, then the deleted ones.
        let mut synced = HashMap::new();
        let entries = manifest.skills.iter().map(Some);
        for (entry, step) in entries.chain(std::iter::repeat(None)).zip(&plan.skills) {
            self.undeployed.take();
            let agents = plan.agents.iter();
            let agents: Vec<_> = agents.filter(|a| a.source_id == step.source_id).collect();
            let done = match (&step.action, entry) {
                (Action::Conflict | Action::Unsupported, _) => continue,
                (Action::Delete, _) => self.delete_skill(step, &agents).map(|_| None),
                (_, Some(entry)) => self.sync_skill(entry, step, &agents).map(Some),
                (_, None) => continue,
            };
            let left = recover(self.store, &self.saved);
            lost.extend(left.with_context(|| format!("cannot put back '{}'", step.name))?);
            match done {
                Ok(None) => {}
                Ok(Some(done)) => {
                    for (agent, err) in &done.stuck {
                        note(&step.name, anyhow!("{agent}: {err:#}"));
                    }
                    synced.insert(step.source_id.as_str(), (entry, step, done));
                }
                Err(err) => {
                    let mut message = format!("{err:#}");
                    // What `recover` told the metadata, the rows must say too:
                    // they are written back to it. A reindex that fails can
                    // leave them without their paths, so nothing may follow it.
                    if let Err(err) = sync_metadata::reindex_from_metadata_unlocked(self.store) {
                        note(&step.name, anyhow!(message));
                        failed.extend(lost);
                        let err = err.context("cannot read the library's metadata back");
                        return Err(with_failures(err, &failed));
                    }
                    for lost in self.redeploy() {
                        message = format!("{message}; {lost}");
                    }
                    note(&step.name, anyhow!(message));
                }
            }
        }

        // After every skill: a folder may be free only once another one left.
        for agent in &plan.agents {
            let Some((Some(entry), step, done)) = synced.get(agent.source_id.as_str()) else {
                continue;
            };
            let stuck = done.stuck.iter().any(|(key, _)| *key == agent.agent);
            if agent.action != AgentAction::Deploy || stuck {
                continue;
            }
            if let Err(err) = self.deploy(agent, entry, step, &done.known) {
                let err = put_back(err, &self.saved)?;
                note(&agent.skill, err.context(agent.agent.clone()));
            }
            let left = recover(self.store, &self.saved);
            lost.extend(left.with_context(|| format!("cannot put back '{}'", agent.skill))?);
        }

        let mut records = Vec::new();
        let entries = manifest.presets.iter().map(Some);
        for (entry, step) in entries.chain(std::iter::repeat(None)).zip(&plan.presets) {
            let done = match (&step.action, entry) {
                (Action::Conflict | Action::Unsupported, _) => continue,
                (Action::Delete, _) => self.delete_preset(&step.local_id).map(|_| None),
                (_, Some(entry)) => self.sync_preset(entry, step, plan).map(Some),
                (_, None) => continue,
            };
            match done {
                Ok(record) => records.push((step, record)),
                Err(err) => note(&step.name, err),
            }
        }
        reached("preset rows");
        write_metadata(self.store)?;
        reached("preset metadata");
        for (step, record) in records {
            self.write_record("presets", &step.source_id, &step.local_id, record.as_ref())?;
        }
        failed.extend(lost);
        Ok(failed)
    }

    fn sync_skill(
        &self,
        entry: &SkillEntry,
        step: &ItemStep,
        agents: &[&AgentStep],
    ) -> Result<Synced> {
        // A launch refuses a library that has skill folders but no skill in its
        // metadata, which a stop during the first swap would leave.
        let first = self.store.get_all_skills()?.is_empty();
        let had_metadata = sync_metadata::metadata_exists();
        if first {
            self.write_skill_rows(entry, step)?;
        }
        let done = self.sync_folder_and_rows(entry, step, agents);
        let synced = || {
            let disk = scanned(&self.root.join(&entry.path)).ok().flatten();
            disk.is_some_and(|disk| same_files(&disk.files, &entry.files))
        };
        if first && done.is_err() && !synced() {
            self.store.delete_skill(&step.local_id)?;
            if had_metadata {
                write_metadata(self.store)?;
            } else {
                // None of these were there. Another file in the folder stays.
                let folder = sync_metadata::metadata_dir();
                for name in ["skills", "scenarios", "schema.json"] {
                    sync_engine::remove_target(&folder.join(name))?;
                }
                let _ = fs::remove_dir(folder.join("scenario-skills"));
                let _ = fs::remove_dir(folder);
            }
        }
        done
    }

    fn sync_folder_and_rows(
        &self,
        entry: &SkillEntry,
        step: &ItemStep,
        agents: &[&AgentStep],
    ) -> Result<Synced> {
        let records: Vec<ReceivedSkill> = read_records("skills")?;
        let record = records
            .iter()
            .find(|r| r.source_id == entry.id)
            .or_else(|| records.iter().find(|r| r.local_id == step.local_id));

        // What gives way at the new path, and the skill's own folder if it is
        // elsewhere. Both are found now: on a disk that ignores case, the new
        // folder can look like either.
        let rows = skills_by_path(self.store)?;
        let there = occupant(&self.root, &entry.path)?;
        let Places { home, left } = places(&self.root, &rows, &step.local_id, record, &entry.path)?;
        let below = |inner: &str, outer: &str| inside(&path_key(inner), &path_key(outer));
        let (old, left) = match (there.clone(), home.clone()) {
            (None, home) => (home, None),
            (Some(there), Some(home)) if there == home => (Some(there), left),
            (Some(there), Some(home)) if below(&there, &home) => (Some(home), None),
            (Some(there), Some(home)) if below(&home, &there) => (Some(there), None),
            both => both,
        };

        let holds_incoming = || {
            let disk = scanned(&self.root.join(&entry.path)).ok().flatten();
            disk.is_some_and(|disk| same_files(&disk.files, &entry.files))
        };
        let in_place = old.as_ref() == Some(&entry.path)
            && home.as_ref().map_or(true, |home| *home == entry.path)
            && match step.action {
                Action::Unchanged | Action::Adopt => true,
                // Only its name, tags or source changed.
                Action::Update => holds_incoming(),
                _ => false,
            };
        if !in_place {
            self.check_parent(&entry.path)?;
            // Ignored files of another skill inside its folder are not its own.
            let key = path_key(&entry.path);
            let other = rows
                .iter()
                .any(|(at, skill)| *at == key && skill.id != step.local_id)
                && home.as_ref().is_some_and(|h| below(&entry.path, h));
            let kept_from = home.as_ref().or(there.as_ref());
            self.build(entry, kept_from.map(String::as_str), other)?;
            reached("built");
            if let Some(old) = &old {
                self.check_take_out(old, Some(&entry.path), &step.local_id)?;
            }
        }

        // Before anything moves: a launch after a stop drops the row of a skill
        // whose folder is missing, and with it what its agents hold.
        let mut synced = Synced::default();
        if !agents.is_empty() {
            synced.known.push(entry.files.clone());
            synced.known.extend(record.map(|r| r.files.clone()));
            let library = home.as_ref().map(|home| self.root.join(home));
            let disk = library.as_ref().and_then(|dir| scanned(dir).ok().flatten());
            synced.known.extend(disk.map(|disk| disk.files));
            let (own, replaced): (Vec<&AgentStep>, Vec<_>) =
                agents.iter().partition(|a| a.local_id == step.local_id);
            let moves = home.as_ref().is_some_and(|home| *home != entry.path);
            let source = library.unwrap_or_else(|| self.root.join(&entry.path));
            let new = match in_place {
                true => self.root.join(&entry.path),
                false => work_dir().join("new"),
            };
            let deploys = |agent: &str| {
                let mut own = own.iter();
                own.any(|a| a.agent == agent && a.action == AgentAction::Deploy)
            };
            let renamed = moves || record.is_some_and(|r| r.path != entry.path);
            for agent in &own {
                let unread = agent.action == AgentAction::Blocked && agent.reason.is_some();
                if unread && renamed && entry.agents.contains(&agent.agent) {
                    self.mark_leaving(agent)?;
                }
                let removes = agent.action == AgentAction::Remove;
                let moved = moves && agent.action == AgentAction::Deploy;
                if !removes && !(moved && self.recorded(agent)?.is_some()) {
                    continue;
                }
                // An agent keeps what it has unless the new copy can be made.
                let left = match deploys(&agent.agent) && self.copies(&agent.agent)? {
                    true => check_links(&new, &fs::canonicalize(&self.root)?.join(&entry.path)),
                    false => Ok(()),
                };
                let left = left.and_then(|()| self.leave(agent, &source, &synced.known));
                if let Err(err) = left {
                    if removes && entry.agents.contains(&agent.agent) {
                        self.mark_leaving(agent)?;
                    }
                    synced.stuck.push((agent.agent.clone(), err));
                }
            }
            // Last, as an agent has one row for each skill: what one cannot
            // lose becomes the row of the skill that takes over.
            for agent in replaced {
                let skill = rows.iter().find(|(_, skill)| skill.id == agent.local_id);
                let (_, skill) = skill.context("the skill it replaces is gone")?;
                let blocked = agent.action == AgentAction::Blocked;
                let left = match blocked {
                    true => Err(blocked_error(agent)),
                    false => self.leave(agent, Path::new(&skill.central_path), &synced.known),
                };
                let Err(err) = left else { continue };
                let rows = self.store.get_targets_for_skill(&step.local_id)?;
                if rows.iter().any(|row| row.tool == agent.agent) {
                    return Err(err.context(agent.agent.clone()));
                }
                if !blocked {
                    synced.stuck.push((agent.agent.clone(), err));
                }
            }
        }

        if !in_place {
            if let Some(old) = &old {
                self.take_out(old, Some(&entry.path), &step.local_id)?;
            }
            reached("first rename");
            let place = self.root.join(&entry.path);
            fs::create_dir_all(place.parent().context("skill path has no folder")?)?;
            fs::rename(work_dir().join("new"), &place)
                .with_context(|| format!("cannot write {}", place.display()))?;
            reached("second rename");
            if let Some(old) = &old {
                self.dispose(old, step.save_copy, record, Some(entry))?;
            }
            reached("old folder");
        }

        self.write_skill_rows(entry, step)?;
        // Only now: until the row has its new path, a launch needs this folder.
        if let Some(left) = &left {
            self.take_out(left, None, &step.local_id)?;
            reached("received folder");
            self.dispose(left, step.save_copy, record, None)?;
        }
        let received = ReceivedSkill {
            source_id: entry.id.clone(),
            local_id: step.local_id.clone(),
            path: entry.path.clone(),
            files: entry.files.clone(),
            links: Vec::new(), // no package sends any
        };
        self.write_record("skills", &entry.id, &step.local_id, Some(&received))?;
        reached("record");
        match step.action {
            Action::Add => self.audit("install", step),
            Action::Update | Action::Replace => self.audit("update", step),
            _ => {}
        }
        Ok(synced)
    }

    /// Puts the incoming files in `.replica-work/new`, then the ignored paths
    /// of `from` that do not collide with one. `other` tells that the new
    /// path is inside `from`, and that a different skill is there.
    fn build(&self, entry: &SkillEntry, from: Option<&str>, other: bool) -> Result<()> {
        let new = work_dir().join("new");
        fs::create_dir_all(&new)?;
        for (relative, file) in &entry.files {
            let to = new.join(relative);
            fs::create_dir_all(to.parent().context("file has no folder")?)?;
            let mut from = self.package.file(&file.sha256);
            let sent = exists(&from)?;
            if !sent {
                // The source leaves out a skill that is the same here.
                from = self.root.join(&entry.path).join(relative);
            }
            let copied = fs::copy(from, &to);
            ensure!(
                sent || (copied.is_ok() && file_entry(&to)?.sha256 == file.sha256),
                "{relative} changed during the sync; sync again"
            );
            copied.with_context(|| format!("cannot write {relative}"))?;
            #[cfg(unix)]
            set_executable(&to, file.executable)?;
        }
        let Some(from) = from else {
            return Ok(());
        };
        let folder = self.root.join(from);
        let Some(disk) = scanned(&folder)? else {
            return Ok(());
        };
        let place = path_key(&entry.path);
        let keeps = !disk.kept.is_empty();
        for path in disk.kept {
            let at = path_key(&format!("{from}/{path}"));
            let others = other && (at == place || inside(&at, &place) || inside(&place, &at));
            if others || collides(std::slice::from_ref(&path), &entry.files) {
                continue;
            }
            let parents: Vec<&Path> = Path::new(&path).ancestors().skip(1).collect();
            for parent in parents.iter().rev() {
                copy_dir(&folder.join(parent), &new.join(parent))?;
            }
            copy_tree(&folder.join(&path), &new.join(&path))
                .with_context(|| format!("cannot keep {path}"))?;
        }
        if keeps {
            flush(&new)?;
        }
        Ok(())
    }

    /// Refuses a folder that holds another skill, unless that one gives way,
    /// and one that is not in the library.
    fn check_take_out(&self, old: &str, new: Option<&str>, local_id: &str) -> Result<()> {
        let rows = skills_by_path(self.store)?;
        let replaced = new.map(path_key);
        for (at, skill) in skills_below(&rows, old, local_id) {
            ensure!(replaced.as_ref() == Some(at), holds_reason(skill));
        }
        let folder = self.root.join(old);
        let real = fs::canonicalize(&folder)
            .with_context(|| format!("cannot read {}", folder.display()))?;
        let root = fs::canonicalize(&self.root)?;
        ensure!(
            !fs::symlink_metadata(&folder)?.is_symlink() && real != root && real.starts_with(&root),
            "{} is a link, or leads out of the library; it was left alone",
            folder.display()
        );
        Ok(())
    }

    /// Moves a skill's folder to `.replica-work/old`, after noting where it was.
    fn take_out(&self, old: &str, new: Option<&str>, local_id: &str) -> Result<()> {
        self.check_take_out(old, new, local_id)?;
        let folder = self.root.join(old);
        let journal = Journal {
            old: old.to_string(),
            new: new.map(str::to_string),
            local_id: local_id.to_string(),
        };
        state::write_json(&work_dir().join("journal.json"), &journal)?;
        fs::rename(&folder, work_dir().join("old"))
            .with_context(|| format!("cannot move {}", folder.display()))?;
        // Lets a renamed parent folder take its new spelling.
        remove_empty_parents(&self.root, &folder);
        Ok(())
    }

    /// Refuses a path whose folders lead out of the library.
    fn check_parent(&self, path: &str) -> Result<()> {
        let place = self.root.join(path);
        for parent in place.ancestors().skip(1) {
            if exists(parent)? {
                ensure!(
                    fs::canonicalize(parent)?.starts_with(fs::canonicalize(&self.root)?),
                    "{} leads out of the library",
                    parent.display()
                );
                break;
            }
        }
        Ok(())
    }

    /// Deletes `.replica-work/old`, or saves it if it holds anything that was
    /// not received and is not in the new folder either. It is read again, for
    /// what changed since the plan.
    fn dispose(
        &self,
        path: &str,
        save_copy: bool,
        record: Option<&ReceivedSkill>,
        new: Option<&SkillEntry>,
    ) -> Result<()> {
        let old = work_dir().join("old");
        let incoming = |files: &FileMap| new.is_some_and(|new| same_files(files, &new.files));
        // A folder that cannot be read is saved as well.
        let known = !save_copy
            && scanned(&old).ok().flatten().is_some_and(|disk| {
                (record.is_some_and(|r| as_received(&disk, r))
                    || (incoming(&disk.files) && disk.links.is_empty()))
                    && disk.kept.iter().all(|kept| {
                        new.is_some_and(|new| {
                            same_tree(&old.join(kept), &self.root.join(&new.path).join(kept))
                        })
                    })
            });
        let copy = self.saved.join("skills").join(path);
        if known {
            return discard(&old, &copy);
        }
        save(&old, &copy).map(drop)
    }

    fn delete_skill(&self, step: &ItemStep, agents: &[&AgentStep]) -> Result<()> {
        let records: Vec<ReceivedSkill> = read_records("skills")?;
        let record = records
            .iter()
            .find(|r| r.source_id == step.source_id)
            .context("its record is gone")?;
        let key = path_key(&record.path);
        let folder = exists(&self.root.join(&record.path))?;
        let mut foreign = false;
        let mut own = false;
        for skill in self.store.get_all_skills()? {
            let here = relative_skill_path(&skill.central_path).is_ok_and(|p| path_key(&p) == key);
            if skill.id == record.local_id {
                // A row that moved on to another folder is no longer the source's.
                own = here || !exists(Path::new(&skill.central_path))?;
            } else {
                foreign |= here;
            }
        }
        if folder && !foreign {
            self.check_take_out(&record.path, None, &record.local_id)?;
        }
        if !agents.is_empty() {
            let source = self.root.join(&record.path);
            let mut known = vec![record.files.clone()];
            known.extend(scanned(&source).ok().flatten().map(|disk| disk.files));
            // One that stays would lose its row with the skill's, so the skill
            // stays too, but only for that agent.
            let mut stuck = Vec::new();
            for agent in agents {
                let left = match agent.action {
                    AgentAction::Blocked => Err(blocked_error(agent)),
                    _ => self.leave(agent, &source, &known),
                };
                if let Err(err) = left {
                    stuck.push(format!("{}: {err:#}", agent.agent));
                }
            }
            if !stuck.is_empty() {
                self.undeployed.take();
                bail!(stuck.join("; "));
            }
        }
        if folder && !foreign {
            self.take_out(&record.path, None, &record.local_id)?;
            reached("first rename");
            self.dispose(&record.path, step.save_copy, Some(record), None)?;
            reached("old folder");
        }
        if own {
            self.store.delete_skill(&record.local_id)?;
        }
        reached("skill row");
        write_metadata(self.store)?;
        reached("metadata");
        self.write_record::<ReceivedSkill>("skills", &step.source_id, &step.local_id, None)?;
        reached("record");
        self.audit("remove", step);
        Ok(())
    }

    /// The row, then the tags, then the metadata. Writes only what differs.
    fn write_skill_rows(&self, entry: &SkillEntry, step: &ItemStep) -> Result<()> {
        fault("skill rows")?;
        let id = &step.local_id;
        let folder = self.root.join(&entry.path);
        // Two metadata files with one path stop the next launch, so the skill
        // this one replaces leaves the metadata first.
        let key = path_key(&entry.path);
        let mut replaced = false;
        for skill in self.store.get_all_skills()? {
            let here = relative_skill_path(&skill.central_path).is_ok_and(|p| path_key(&p) == key);
            if here && skill.id != *id {
                // Its presets can only go to a row, and one path has one row.
                let missing = self.store.get_skill_by_id(id)?.is_none();
                let mut row = skill.clone();
                row.id = id.clone();
                row.central_path = work_dir().join("new").to_string_lossy().into_owned();
                if missing {
                    self.store.upsert_skill(&row)?;
                }
                for mut target in self.store.get_targets_for_skill(&skill.id)? {
                    target.skill_id = id.clone();
                    target.status = plan::LEAVING.to_string();
                    self.store.insert_target(&target)?;
                }
                self.store.replace_skill(&skill.id, id)?;
                if missing {
                    row.central_path = skill.central_path;
                    self.store.upsert_skill(&row)?;
                }
                replaced = true;
            }
        }
        if replaced {
            write_metadata(self.store)?;
            reached("replaced row");
        }

        let previous = self.store.get_skill_by_id(id)?;
        let checked = previous.as_ref().filter(|p| same_source(p, entry));
        let now = chrono::Utc::now().timestamp_millis();
        let mut row = SkillRecord {
            id: id.clone(),
            name: entry.name.clone(),
            description: skill_metadata::parse_skill_md(&folder).description,
            source_type: entry.source_type.clone(),
            source_ref: entry.source_ref.clone(),
            source_ref_resolved: checked.and_then(|p| p.source_ref_resolved.clone()),
            source_subpath: entry.source_subpath.clone(),
            source_branch: entry.source_branch.clone(),
            source_revision: entry.source_revision.clone(),
            remote_revision: checked.and_then(|p| p.remote_revision.clone()),
            central_path: folder.to_string_lossy().into_owned(),
            content_hash: Some(content_hash::hash_directory(&folder)?),
            enabled: previous.as_ref().map_or(entry.enabled, |p| p.enabled),
            created_at: previous.as_ref().map_or(now, |p| p.created_at),
            updated_at: previous.as_ref().map_or(now, |p| p.updated_at),
            status: "ok".to_string(),
            update_status: checked.map_or("unknown".to_string(), |p| p.update_status.clone()),
            last_checked_at: checked.and_then(|p| p.last_checked_at),
            last_check_error: checked.and_then(|p| p.last_check_error.clone()),
        };
        if serde_json::to_value(&previous)? != serde_json::to_value(&row)? {
            row.updated_at = now;
            self.store.upsert_skill(&row)?;
        }
        reached("skill row");

        let tags = self.store.get_tags_map()?.remove(id).unwrap_or_default();
        if !same_tags(&tags, entry) {
            self.store.set_tags_for_skill(id, &entry.tags)?;
        }
        reached("tags");
        sync_metadata::ensure_skill_metadata_unlocked(self.store, id)?;
        reached("metadata");
        Ok(())
    }

    /// Writes `replica/<kind>/<source_id>.json`, or removes it for None. Other
    /// records of the same local item go first: one that outlived the new one
    /// would tell the next apply to delete the item.
    fn write_record<T: Serialize>(
        &self,
        kind: &str,
        source_id: &str,
        local_id: &str,
        record: Option<&T>,
    ) -> Result<()> {
        let file = |id: &str| state::dir().join(kind).join(format!("{id}.json"));
        if record.is_some() {
            let others: Vec<String> = match kind {
                "skills" => read_records::<ReceivedSkill>(kind)?
                    .into_iter()
                    .filter(|r| r.local_id == local_id)
                    .map(|r| r.source_id)
                    .collect(),
                _ => read_records::<ReceivedPreset>(kind)?
                    .into_iter()
                    .filter(|r| r.local_id == local_id)
                    .map(|r| r.preset.id)
                    .collect(),
            };
            for other in others.iter().filter(|other| *other != source_id) {
                fs::remove_file(file(other))?;
                reached("old record");
            }
        }
        match record {
            Some(record) => state::write_json(&file(source_id), record),
            None if exists(&file(source_id))? => Ok(fs::remove_file(file(source_id))?),
            None => Ok(()),
        }
    }

    /// Saves every local preset that `step` changes or deletes.
    fn save_presets(&self, step: &ItemStep) -> Result<()> {
        let touched = |preset: &ScenarioRecord| {
            preset.id == step.local_id
                || (step.action != Action::Delete && preset.name == step.name)
        };
        for preset in self.store.get_all_scenarios()?.into_iter().filter(touched) {
            // By name: a member may be deleted by this very apply.
            let skills = self.store.get_skills_for_scenario(&preset.id)?;
            let copy = PresetEntry {
                skills: skills.into_iter().map(|skill| skill.name).collect(),
                id: preset.id,
                name: preset.name,
                description: preset.description,
                icon: preset.icon,
                sort_order: preset.sort_order,
            };
            let name = skill_metadata::sanitize_skill_name(&copy.name.replace(['/', '\\'], "_"))
                .unwrap_or_else(|| "preset".to_string());
            let file = self.saved.join("presets").join(format!("{name}.json"));
            state::write_json(&unused(&file)?, &copy)?;
        }
        Ok(())
    }

    /// Returns what was written, to be recorded once the metadata has it.
    fn sync_preset(
        &self,
        entry: &PresetEntry,
        step: &ItemStep,
        plan: &Plan,
    ) -> Result<ReceivedPreset> {
        let id = &step.local_id;
        let presets = self.store.get_all_scenarios()?;
        for other in presets
            .iter()
            .filter(|p| p.name == entry.name && p.id != *id)
        {
            self.delete_preset(&other.id)?;
        }
        match presets.iter().find(|p| p.id == *id) {
            Some(p) if same_details(p, entry) => {}
            Some(_) => self.store.update_scenario(
                id,
                &entry.name,
                entry.description.as_deref(),
                entry.icon.as_deref(),
            )?,
            None => {
                let now = chrono::Utc::now().timestamp_millis();
                self.store.insert_scenario(&ScenarioRecord {
                    id: id.clone(),
                    name: entry.name.clone(),
                    description: entry.description.clone(),
                    icon: entry.icon.clone(),
                    sort_order: entry.sort_order,
                    created_at: now,
                    updated_at: now,
                })?
            }
        }

        let mut skills = Vec::new();
        for member in entry.skills.iter().filter_map(|id| plan.members.get(id)) {
            // A skill that failed to sync may have no row.
            if self.store.get_skill_by_id(member)?.is_some() {
                skills.push(member.clone());
            }
        }
        let current = self.store.get_skill_ids_for_scenario(id)?;
        if current != skills {
            for gone in current.iter().filter(|skill| !skills.contains(skill)) {
                self.store.remove_skill_from_scenario(id, gone)?;
            }
            for skill in &skills {
                self.store.add_skill_to_scenario(id, skill)?;
            }
            self.store.reorder_scenario_skills(id, &skills)?;
        }
        Ok(ReceivedPreset {
            local_id: id.clone(),
            preset: PresetEntry {
                skills,
                ..entry.clone()
            },
        })
    }

    fn delete_preset(&self, id: &str) -> Result<Option<ReceivedPreset>> {
        if self.store.get_active_scenario_id()?.as_deref() == Some(id) {
            self.store.clear_active_scenario()?;
        }
        self.store.delete_scenario(id)?;
        Ok(None)
    }

    /// Every deployment recorded at the place `target` names, however spelled.
    fn rows_at(&self, target: &Path) -> Result<Vec<SkillTargetRecord>> {
        let mut memo = HashMap::new();
        let place = ownership_key(target, &mut memo);
        let mut rows = self.store.get_all_targets()?;
        rows.retain(|row| ownership_key(Path::new(&row.target_path), &mut memo) == place);
        Ok(rows)
    }

    /// The deployment that `step` is about, if it is recorded.
    fn recorded(&self, step: &AgentStep) -> Result<Option<SkillTargetRecord>> {
        let rows = self.store.get_targets_for_skill(&step.local_id)?;
        Ok(rows.into_iter().find(|row| {
            row.tool == step.agent && step.path.as_deref() == Some(Path::new(&row.target_path))
        }))
    }

    /// Undeploys the skill of `step` from its agent, if it is recorded there.
    /// The folder goes before its row, so that a stop in between is seen. It
    /// stays while another row uses it, or if it is not what the row recorded.
    fn leave(&self, step: &AgentStep, source: &Path, known: &[FileMap]) -> Result<()> {
        let Some(row) = self.recorded(step)? else {
            return Ok(());
        };
        let target = Path::new(&row.target_path);
        if self.rows_at(target)?.len() == 1
            && sync_engine::matches_recorded_deployment(target, &row.mode)?
            && !sync_engine::is_library_dir(target, &row.mode, Some(source))?
        {
            let done = set_aside(step, target, source, known);
            if let Err(err) = done.and_then(|()| finish_aside(&self.saved)) {
                return Err(put_back(err, &self.saved)?);
            }
        }
        self.store.delete_target(&row.skill_id, &row.tool)?;
        self.undeployed.borrow_mut().push(row);
        reached("target row removed");
        Ok(())
    }

    /// Tells the next plan that this deployment still has to go: by then the
    /// skill's path no longer shows that it moved.
    fn mark_leaving(&self, step: &AgentStep) -> Result<()> {
        if let Some(mut row) = self.recorded(step)? {
            row.status = plan::LEAVING.to_string();
            self.store.insert_target(&row)?;
        }
        Ok(())
    }

    /// Whether the agent gets copies, not links.
    fn copies(&self, agent: &str) -> Result<bool> {
        let mode = self.store.get_setting("sync_mode")?;
        let mode = sync_engine::sync_mode_for_tool(agent, mode.as_deref());
        Ok(mode.as_str() == "copy")
    }

    /// Gives a skill whose step failed its deployments back, also to an agent
    /// that is disabled. Returns what could not be given back.
    fn redeploy(&self) -> Vec<String> {
        let rows = self.undeployed.take().into_iter();
        rows.filter_map(|row| {
            let err = self.give_back(&row).err()?;
            Some(format!("{}: cannot be given back: {err:#}", row.tool))
        })
        .collect()
    }

    fn give_back(&self, row: &SkillTargetRecord) -> Result<()> {
        let Some(skill) = self.store.get_skill_by_id(&row.skill_id)? else {
            return Ok(());
        };
        let target = Path::new(&row.target_path);
        let mut row = row.clone();
        // What is still there was not taken away.
        if !exists(target)? {
            let mode = sync_engine::sync_mode_for_tool(&row.tool, Some(&row.mode));
            let source = Path::new(&skill.central_path);
            let policy = sync_engine::ReplacePolicy::NoClobber;
            let mode = sync_engine::sync_skill(source, target, mode, policy)?;
            row.mode = mode.as_str().to_string();
            row.source_hash = skill.content_hash;
        }
        self.store.insert_target(&row)
    }

    /// Carries out a planned deploy, unless the place changed since the plan.
    fn deploy(
        &self,
        step: &AgentStep,
        entry: &SkillEntry,
        skill: &ItemStep,
        known: &[FileMap],
    ) -> Result<()> {
        let target = step.path.as_deref().context("the plan names no folder")?;
        let source = self.root.join(&entry.path);
        let rows = self.rows_at(target)?;
        let state = sync_engine::classify_target(target, Some(&source))?;
        let real = state == TargetState::RealDir;
        let ours = rows.iter().all(|row| row.skill_id == skill.local_id)
            && !(real && sync_engine::is_library_dir(target, "copy", Some(&source))?)
            && match rows.is_empty() {
                // Its ignored files would be new, so they are not looked up.
                true if real => holds_only(target, known, Path::new("")),
                true => matches!(state, TargetState::Absent | TargetState::LinkToSource),
                false => !real || rows.iter().any(|row| row.mode == "copy"),
            };
        ensure!(ours, "{} is not ours to replace", target.display());

        // A deploy skips or refuses a copy that is not what it recorded.
        let current = real
            && rows.iter().all(|row| row.mode == "copy")
            && sync_engine::copy_is_unedited(target, &source, &[]).unwrap_or(false);
        let copies = self.copies(&step.agent)?;
        let replaces = match state {
            TargetState::Absent => false,
            TargetState::LinkToSource => copies,
            // Even a copy that looks right: a deploy may write it again in place.
            _ => true,
        };
        let own = self.store.get_targets_for_skill(&skill.local_id)?;
        let own = own.into_iter().find(|row| row.tool == step.agent);
        // Kept until the new one is there; `recover` puts it back or drops it.
        if replaces {
            set_aside(step, target, &source, known)?;
        }
        // Recorded first, or a copy that a stop left half-written would pass
        // for a folder of the user's.
        let pending =
            !rows.iter().any(|row| row.tool == step.agent) && (rows.is_empty() || !current);
        if pending {
            self.store.insert_target(&SkillTargetRecord {
                id: uuid::Uuid::new_v4().to_string(),
                skill_id: skill.local_id.clone(),
                tool: step.agent.clone(),
                target_path: target.to_string_lossy().into_owned(),
                mode: "copy".to_string(),
                status: "pending".to_string(),
                synced_at: None,
                last_error: None,
                source_hash: None,
            })?;
            reached("target row added");
        }
        let managed = DeployIntent::Managed;
        let done = sync_single_skill_to_tool(self.store, &skill.local_id, &step.agent, managed)
            .map_err(|err| anyhow!(err.to_string()))
            .and_then(|()| {
                // A deploy that leaves a changed folder alone is no error to it.
                let there = deployed_from(target, &source);
                ensure!(there, "{} was not replaced", target.display());
                Ok(())
            });
        if done.is_err() {
            let now = self.store.get_targets_for_skill(&skill.local_id)?;
            let written = |row: &SkillTargetRecord| row.tool == step.agent && row.status == "ok";
            match own {
                Some(own) => self.store.insert_target(&own)?,
                // A row that is no longer pending has a folder that we wrote.
                None if now.iter().any(written) || deployed_from(target, &source) => {}
                None => self.store.delete_target(&skill.local_id, &step.agent)?,
            }
        }
        done?;
        reached("deployed");
        Ok(())
    }

    fn audit(&self, action: &str, step: &ItemStep) {
        let source = &self.package.manifest.source.name;
        self.store.log_audit(
            AuditDraft::new(action)
                .skill(&step.local_id, &step.name)
                .detail(format!("synced from {source}"))
                .ok(),
        );
    }
}

fn blocked_error(step: &AgentStep) -> anyhow::Error {
    anyhow!(step.reason.clone().unwrap_or_else(|| "blocked".to_string()))
}

/// Whether the agent folder at `target` is what a deploy of `source` makes.
fn deployed_from(target: &Path, source: &Path) -> bool {
    match sync_engine::classify_target(target, Some(source)) {
        Ok(TargetState::LinkToSource) => true,
        Ok(TargetState::RealDir) => {
            sync_engine::copy_is_unedited(target, source, &[]).unwrap_or(false)
        }
        _ => false,
    }
}

/// Fails if the skill folder `from` holds a link that will lead to no file once
/// the folder is at `place`: no copy could be made of it there.
fn check_links(from: &Path, place: &Path) -> Result<()> {
    let folders = walkdir::WalkDir::new(from).into_iter();
    // A copy leaves these out.
    for entry in folders.filter_entry(|e| !(e.file_type().is_dir() && e.file_name() == ".git")) {
        let entry = entry?;
        let mut at = entry.path().to_path_buf();
        // As many links in a row as Linux follows.
        for _ in 0..40 {
            let Ok(to) = fs::read_link(&at) else { break };
            let link = at
                .strip_prefix(from)
                .map_or(at.clone(), |at| place.join(at));
            let mut end = PathBuf::new();
            for part in link.parent().unwrap_or(&link).join(to).components() {
                match part {
                    Component::ParentDir => drop(end.pop()),
                    part => end.push(part),
                }
            }
            at = end
                .strip_prefix(place)
                .map_or(end.clone(), |end| from.join(end));
        }
        let file = fs::metadata(&at).is_ok_and(|at| at.is_file());
        let shown = entry.path().strip_prefix(from)?.display();
        ensure!(
            file || !entry.path_is_symlink(),
            "the link {shown} leads to no file"
        );
    }
    Ok(())
}

/// Moves what is at `target` to `.replica-work/agent`, after noting where it
/// was, and whether it holds anything that is neither in `source` nor `known`.
fn set_aside(step: &AgentStep, target: &Path, source: &Path, known: &[FileMap]) -> Result<()> {
    let link = fs::read_link(target).ok();
    let our_link = match sync_engine::classify_target(target, Some(source))? {
        TargetState::Absent => return Ok(()),
        TargetState::LinkToSource => link,
        // Ours, to a folder that the skill has left.
        TargetState::ForeignLink => link.filter(|to| to.starts_with(central_repo::skills_dir())),
        TargetState::RealDir | TargetState::RealFile => None,
    };
    let mut aside = Aside {
        target: target.to_path_buf(),
        skill: step.skill.clone(),
        agent: step.agent.clone(),
        source: source.to_path_buf(),
        edited: true,
    };
    let to = work_dir().join("agent");
    ensure!(!exists(&to)?, "{} is still there", to.display());
    file_watcher::mute_self_writes(target);
    state::write_json(&work_dir().join("agent.json"), &aside)?;
    reached("agent folder noted");
    if let Err(err) = fault("other disk").and_then(|()| fs::rename(target, &to)) {
        let parent = target.parent().context("agent folder has no parent")?;
        // Only then is a copy worth it, and only if the original can go.
        let other_disk = err.raw_os_error() == Some(OTHER_DISK);
        let moved = match other_disk && tempfile::tempfile_in(parent).is_ok() {
            true => move_across_disks(target, &to),
            false => Err(err.into()),
        };
        moved.with_context(|| format!("cannot remove {}", target.display()))?;
    }
    // Read only now, when nobody can edit it in its place. One that cannot be
    // read is saved as well.
    let unedited = match to.is_symlink() {
        true => our_link.is_some() && fs::read_link(&to).ok() == our_link,
        false => {
            to.is_dir()
                && (sync_engine::copy_is_unedited(&to, source, &[]).unwrap_or(false)
                    || holds_only(&to, known, source))
        }
    };
    if unedited {
        aside.edited = false;
        state::write_json(&work_dir().join("agent.json"), &aside)?;
    }
    reached("agent folder set aside");
    Ok(())
}

/// Drops the agent folder that was set aside, or saves an edited one.
fn finish_aside(saved: &Path) -> Result<()> {
    let folder = work_dir().join("agent");
    let note = work_dir().join("agent.json");
    if exists(&folder)? {
        let aside: Aside = serde_json::from_slice(&fs::read(&note)?)?;
        if aside.edited {
            save(&folder, &aside.copy(saved))?;
            reached("agent copy saved");
        } else {
            discard(&folder, &aside.copy(saved))?;
        }
    }
    if exists(&note)? {
        fs::remove_file(&note)?;
    }
    reached("agent folder removed");
    Ok(())
}

/// Deletes `folder`, or saves what cannot be deleted of it as `copy`.
fn discard(folder: &Path, copy: &Path) -> Result<()> {
    // Renamed first: half of it must not be put back after a stop.
    let gone = unused(&work_dir().join("gone"))?;
    fs::rename(folder, &gone)?;
    reached("removing");
    if sync_engine::remove_target(&gone).is_err() {
        save(&gone, copy)?;
    }
    Ok(())
}

/// Finishes with an agent folder that was set aside: it goes if the new one is
/// there, and is put back if not. One that cannot be put back is saved, and
/// returned as a failure. An error means that it could not be saved either.
fn settle(saved: &Path) -> Result<Option<Failure>> {
    let folder = work_dir().join("agent");
    if !exists(&folder)? {
        return Ok(None);
    }
    let note = fs::read(work_dir().join("agent.json")).ok();
    let Some(aside) = note.and_then(|body| serde_json::from_slice::<Aside>(&body).ok()) else {
        save(&folder, &saved.join("agents").join("unknown"))?;
        return Ok(None);
    };
    if deployed_from(&aside.target, &aside.source) {
        finish_aside(saved)?;
        return Ok(None);
    }
    let Err(err) = return_aside(&folder, &aside, saved) else {
        return Ok(None);
    };
    let copy = save(&folder, &aside.copy(saved))?;
    let (agent, target, copy) = (&aside.agent, aside.target.display(), copy.display());
    Ok(Some(Failure {
        message: format!("{agent}: cannot put back {target}: {err:#}; it was saved to {copy}"),
        name: aside.skill,
    }))
}

/// Moves the agent folder that was set aside back to its place.
fn return_aside(folder: &Path, aside: &Aside, saved: &Path) -> Result<()> {
    let target = &aside.target;
    file_watcher::mute_self_writes(target);
    // The rest of a folder that could not be removed whole is only added to.
    let rest = target.is_dir() && !target.is_symlink() && same_tree(target, folder);
    if exists(target)? && !rest {
        // What a stop left of our own copying, or something new.
        save(target, &aside.copy(saved))?;
    }
    let parent = target.parent().context("agent folder has no parent")?;
    fs::create_dir_all(parent)?;
    if fault("other disk")
        .and_then(|()| fs::rename(folder, target))
        .is_err()
    {
        // Not beside it first: an agent would read that as a skill.
        fault("put back")?;
        copy_tree(folder, target)?;
        flush(target)?;
        let same = contents(target)? == contents(folder)?;
        ensure!(same, "the copy differs");
        discard(folder, &aside.copy(saved))?;
    }
    Ok(())
}

/// Settles after `err`, and adds to it what could not be put back.
fn put_back(err: anyhow::Error, saved: &Path) -> Result<anyhow::Error> {
    Ok(match settle(saved)? {
        Some(lost) => anyhow!("{err:#}; {}", lost.message),
        None => err,
    })
}

/// Where every saved copy goes.
pub(super) fn saved_root() -> PathBuf {
    central_repo::base_dir().join("replica-saved")
}

/// A folder of its own for what one run saves. Nothing creates it until then.
pub(super) fn new_saved_dir() -> Result<PathBuf> {
    let now = chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string();
    unused(&saved_root().join(now))
}

/// Finishes what a stopped apply left behind, if it left anything. Returns the
/// agent folder that could not be put back.
pub(super) fn finish_stopped(store: &SkillStore, saved: &Path) -> Result<Option<Failure>> {
    if !exists(&work_dir())? {
        return Ok(None);
    }
    let lost = recover(store, saved)?;
    // The launch dropped the row of a skill whose folder was missing.
    sync_metadata::reindex_from_metadata_unlocked(store)?;
    Ok(lost)
}

/// Puts back or saves the folders a stopped apply left in `.replica-work`.
/// Never deletes one that holds anything of the user's. Returns the agent folder
/// that could not be put back.
pub(super) fn recover(store: &SkillStore, saved: &Path) -> Result<Option<Failure>> {
    let work = work_dir();
    ensure!(
        !work.is_symlink(),
        "{} is a link; remove it",
        work.display()
    );
    let lost = settle(saved)?;
    let old = work.join("old");
    let note = work.join("journal.json");
    // Without a readable journal, saving `old` is all that is left to do.
    let journal: Option<Journal> = fs::read(&note)
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok());
    match &journal {
        Some(journal) => recover_folder(store, &work, journal, saved)?,
        None if exists(&old)? => drop(save(&old, &saved.join("skills").join("unknown"))?),
        None => {}
    }
    if exists(&work)? {
        unlock(&work);
        // Anything under a name that we never use is the user's.
        let numbered = |name: &str, ours: &str| {
            let rest = name.strip_prefix(ours);
            rest.is_some_and(|rest| {
                let count = rest.strip_prefix('-').map(str::parse::<u32>);
                rest.is_empty() || matches!(count, Some(Ok(_)))
            })
        };
        // Those of `write_json`.
        let temporary = |name: &str| {
            let rest = name.strip_prefix(".tmp");
            rest.is_some_and(|r| r.len() == 6 && r.chars().all(|c| c.is_ascii_alphanumeric()))
        };
        for entry in fs::read_dir(&work)?.collect::<io::Result<Vec<_>>>()? {
            let file = entry.file_name();
            let name = lossy(Some(&file));
            let ours = matches!(
                &*name,
                "old" | "new" | "agent" | "agent.json" | "journal.json"
            ) || numbered(&name, "gone")
                || numbered(&name, "agent.partial")
                || temporary(&name);
            if !ours {
                save(&entry.path(), &saved.join("unknown").join(&file))?;
            }
        }
        // First, as it says nothing true once `new` is gone.
        if exists(&note)? {
            fs::remove_file(&note)?;
        }
        fs::remove_dir_all(&work).with_context(|| format!("cannot remove {}", work.display()))?;
    }
    Ok(lost)
}

/// Lets everything in `path` be removed. Never follows a link. What cannot be
/// changed is left for the removal to report.
fn unlock(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    // On Unix only the folder decides, and a file may have other hard links.
    if meta.is_symlink() || (cfg!(unix) && !meta.is_dir()) {
        return;
    }
    let mut allowed = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        allowed.set_mode(allowed.mode() | 0o700);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    allowed.set_readonly(false);
    if allowed != meta.permissions() {
        let _ = fs::set_permissions(path, allowed);
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            unlock(&entry.path());
        }
    }
}

fn recover_folder(store: &SkillStore, work: &Path, journal: &Journal, saved: &Path) -> Result<()> {
    let root = central_repo::skills_dir();
    let old = work.join("old");
    let was = root.join(&journal.old);
    let place = root.join(journal.new.as_ref().unwrap_or(&journal.old));
    let placed = exists(&place)?;
    if let Some(new) = &journal.new {
        // The skill is at its new path, so its metadata must not say the old
        // one: a launch would drop its row, and with it its own presets.
        if placed && !exists(&work.join("new"))? {
            move_metadata(store, journal, new)?;
        }
    }
    if !exists(&old)? {
        return Ok(());
    }
    if !placed {
        // The new path may be inside the old one.
        remove_empty_parents(&root, &place);
        if !exists(&was)? {
            fs::create_dir_all(was.parent().context("skill path has no folder")?)?;
            return fs::rename(&old, &was)
                .with_context(|| format!("cannot put back {}", was.display()));
        }
    }
    save(&old, &saved.join("skills").join(&journal.old)).map(drop)
}

/// Tells the metadata that the skill moved from the old folder to `new`.
fn move_metadata(store: &SkillStore, journal: &Journal, new: &str) -> Result<()> {
    let folder = sync_metadata::metadata_dir().join("skills");
    let read = |file: &Path| -> Option<SkillMetaFile> {
        serde_json::from_slice(&fs::read(file).ok()?).ok()
    };
    let own = folder.join(format!("{}.json", journal.local_id));
    let (was, key) = (path_key(&journal.old), path_key(new));
    let Some(mut meta) = read(&own).filter(|meta| {
        let at = path_key(&meta.path);
        meta.path != new && (at == was || inside(&at, &was))
    }) else {
        return Ok(());
    };
    // Two files with one path stop the next launch, so the skill that gave way
    // goes first, once its note and presets are passed on.
    for file in fs::read_dir(&folder)? {
        let file = file?.path();
        let other = read(&file).filter(|other| file != own && path_key(&other.path) == key);
        if let Some(other) = other {
            store.move_note(&other.skill_id, &journal.local_id)?;
            sync_metadata::copy_memberships(&other.skill_id, &journal.local_id)?;
            fs::remove_file(&file)?;
        }
    }
    meta.path_key = key;
    meta.path = new.to_string();
    state::write_json(&own, &meta)
}

/// Exists only while an apply runs, or after one was stopped.
pub(crate) fn work_dir() -> PathBuf {
    central_repo::skills_dir().join(".replica-work")
}

/// An empty library without metadata stays without: the next launch refuses
/// metadata that lists no skill beside folders it does not know.
fn write_metadata(store: &SkillStore) -> Result<()> {
    if sync_metadata::metadata_exists() || !store.get_all_skills()?.is_empty() {
        sync_metadata::write_all_from_db_unlocked(store)?;
    }
    Ok(())
}

fn same_details(local: &ScenarioRecord, entry: &PresetEntry) -> bool {
    local.name == entry.name && local.description == entry.description && local.icon == entry.icon
}

fn lossy(part: Option<&OsStr>) -> Cow<'_, str> {
    part.unwrap_or_default().to_string_lossy()
}

/// `path`, or the first of `path-2`, `path-3`... that does not exist.
fn unused(path: &Path) -> Result<PathBuf> {
    let is_json = path.extension().is_some_and(|e| e == "json");
    let mut free = path.to_path_buf();
    let mut count = 1;
    while exists(&free)? {
        count += 1;
        free.set_file_name(match is_json {
            true => format!("{}-{count}.json", lossy(path.file_stem())),
            false => format!("{}-{count}", lossy(path.file_name())),
        });
    }
    Ok(free)
}

/// Moves `from` to `to`, or beside it if something is there. Returns where.
fn save(from: &Path, to: &Path) -> Result<PathBuf> {
    let to = unused(to)?;
    let parent = to.parent().context("saved copy has no folder")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot write {}", parent.display()))?;
    if fs::rename(from, &to).is_err() {
        move_across_disks(from, &to).with_context(|| format!("cannot save {}", to.display()))?;
    }
    Ok(to)
}

/// `to` appears only once the copy is whole.
fn move_across_disks(from: &Path, to: &Path) -> Result<()> {
    let partial = unused(&to.with_extension("partial"))?;
    copy_tree(from, &partial)?;
    reached("copied");
    flush(&partial)?;
    // On a disk that ignores case, `Notes` and `notes` become one.
    let same = contents(&partial)? == contents(from)?;
    ensure!(
        same,
        "the copy differs: a file changed, or two names differ only in case"
    );
    fs::rename(&partial, to)?;
    sync_metadata::sync_parent_dir(to)?;
    reached("copied to another disk");
    let mut rest = from.to_path_buf();
    if from.starts_with(work_dir()) {
        // As in `discard`: half of it must not be put back after a stop.
        rest = unused(&work_dir().join("gone"))?;
        fs::rename(from, &rest)?;
    }
    reached("removing");
    remove(&rest)
}

/// What `copy_tree` copies from `root`, without the permissions that another
/// disk may change.
fn contents(root: &Path) -> Result<HashMap<PathBuf, String>> {
    let mut found = HashMap::new();
    for entry in walkdir::WalkDir::new(root).follow_root_links(false) {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type());
        let what = if kind.is_symlink() {
            fs::read_link(path)?.to_string_lossy().into_owned()
        } else if kind.is_file() {
            file_entry(path)?.sha256
        } else if kind.is_dir() {
            String::new()
        } else {
            continue;
        };
        found.insert(path.strip_prefix(root)?.to_path_buf(), what);
    }
    Ok(found)
}

fn remove(path: &Path) -> Result<()> {
    fault("remove")?;
    sync_engine::remove_target(path)
}

/// Creates `to` with the permissions of `from`, before anything private goes in.
/// The owner can always write, or the folder could not be filled or removed.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(from)?.permissions().mode();
        fs::set_permissions(to, fs::Permissions::from_mode(mode | 0o700))?;
    }
    #[cfg(not(unix))]
    let _ = from;
    Ok(())
}

/// Copies links as links, and only what `to` does not have yet. Skips sockets
/// and pipes: reading one would hang.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if same_tree(from, to) {
        return Ok(());
    }
    let kind = fs::symlink_metadata(from)?.file_type();
    // Only a folder is added to, and never one behind a link.
    let folders = kind.is_dir() && to.is_dir() && !to.is_symlink();
    ensure!(folders || !exists(to)?, "{} is already there", to.display());
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if kind.is_symlink() {
        central_repo::copy_symlink(from, to)?;
    } else if kind.is_dir() {
        copy_dir(from, to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if kind.is_file() {
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Writes a copied tree to the disk itself. Without it, a power cut after the
/// original is removed could leave the copy empty.
fn flush(root: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(root).follow_root_links(false) {
        let entry = entry?;
        let kind = entry.file_type();
        if kind.is_file() || (cfg!(unix) && kind.is_dir()) {
            open_to_flush(entry.path())
                .and_then(|file| file.sync_all())
                .with_context(|| format!("cannot flush {}", entry.path().display()))?;
        }
    }
    sync_metadata::sync_parent_dir(root)
}

#[cfg(not(windows))]
fn open_to_flush(path: &Path) -> io::Result<fs::File> {
    fs::File::open(path)
}

/// Windows flushes only what is open for writing, which a read-only file
/// refuses.
#[cfg(windows)]
fn open_to_flush(path: &Path) -> io::Result<fs::File> {
    let before = fs::metadata(path)?.permissions();
    if !before.readonly() {
        return fs::OpenOptions::new().write(true).open(path);
    }
    let mut writable = before.clone();
    writable.set_readonly(false);
    fs::set_permissions(path, writable)?;
    let file = fs::OpenOptions::new().write(true).open(path);
    fs::set_permissions(path, before)?;
    file
}

/// Whether everything in `a` is the same in `b`. False if either is unreadable.
fn same_tree(a: &Path, b: &Path) -> bool {
    let compare = || -> Result<bool> {
        let kind = fs::symlink_metadata(a)?.file_type();
        let other = fs::symlink_metadata(b)?.file_type();
        if kind.is_symlink() {
            return Ok(other.is_symlink() && fs::read_link(a)? == fs::read_link(b)?);
        }
        if kind.is_dir() && other.is_dir() {
            for entry in fs::read_dir(a)? {
                let entry = entry?;
                if !same_tree(&entry.path(), &b.join(entry.file_name())) {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        Ok(kind.is_file() && other.is_file() && file_entry(a)? == file_entry(b)?)
    };
    compare().unwrap_or(false)
}

/// Whether the folder at `target` holds just one of `known`, with no links and
/// no ignored files but those that `source` has too.
fn holds_only(target: &Path, known: &[FileMap], source: &Path) -> bool {
    scanned(target).ok().flatten().is_some_and(|disk| {
        disk.links.is_empty()
            && known.iter().any(|files| same_files(&disk.files, files))
            && (disk.kept.iter()).all(|kept| same_tree(&target.join(kept), &source.join(kept)))
    })
}

/// Removes the folders above `path` that are empty, up to `root`.
fn remove_empty_parents(root: &Path, path: &Path) {
    for parent in path.ancestors().skip(1) {
        if parent == root || !parent.starts_with(root) || fs::remove_dir(parent).is_err() {
            break;
        }
    }
}

/// Windows does not say whether a file is executable, so a script counts as one.
#[cfg(unix)]
fn set_executable(file: &Path, executable: Option<bool>) -> Result<()> {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    let executable = match executable {
        Some(executable) => executable,
        None => {
            let mut start = Vec::new();
            fs::File::open(file)?.take(2).read_to_end(&mut start)?;
            start == b"#!"
        }
    };
    if executable {
        let mode = fs::metadata(file)?.permissions().mode();
        fs::set_permissions(file, fs::Permissions::from_mode(mode | 0o111))?;
    }
    Ok(())
}

#[cfg(test)]
type Hook = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    /// Called at each point where a test can stop an apply or step in.
    static HOOK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// What fails: the rows of a skill, or an agent folder as if it were on
    /// another disk, or stuck there.
    static FAULTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn fault(what: &str) -> io::Result<()> {
    match FAULTS.with(|faults| faults.borrow().contains(&what)) {
        true => Err(io::Error::from_raw_os_error(OTHER_DISK)),
        false => Ok(()),
    }
}

#[cfg(not(test))]
fn fault(_: &str) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
fn reached(point: &str) {
    HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(point)
        }
    });
}

#[cfg(not(test))]
fn reached(_: &str) {}

#[cfg(test)]
mod tests {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::rc::Rc;

    use super::*;
    use crate::core::replica::test_support::{write, Pair};

    const V1: &[(&str, &str)] = &[("SKILL.md", "v1"), (".gitignore", ".env\n")];

    /// Clears the hook even when a test fails, as threads can be reused.
    struct Hooked;

    impl Drop for Hooked {
        fn drop(&mut self) {
            HOOK.with(|hook| hook.borrow_mut().take());
        }
    }

    fn hook(f: impl FnMut(&str) + 'static) -> Hooked {
        HOOK.with(|hook| *hook.borrow_mut() = Some(Box::new(f)));
        Hooked
    }

    fn all() -> ReplaceChoice {
        ReplaceChoice {
            all: true,
            names: Vec::new(),
        }
    }

    fn run(pair: &Pair, package: &Path, replace: &ReplaceChoice, dry_run: bool) -> ApplyReport {
        pair.on("replica", |store| {
            apply(store, package, replace, dry_run).unwrap()
        })
    }

    /// Packs the source and applies it, expecting no failure.
    fn sync(pair: &Pair) -> ApplyReport {
        sync_with(pair, &ReplaceChoice::default())
    }

    fn sync_with(pair: &Pair, replace: &ReplaceChoice) -> ApplyReport {
        let report = run(pair, &pair.package(), replace, false);
        assert_eq!(messages(&report), [""; 0]);
        report
    }

    fn messages(report: &ApplyReport) -> Vec<String> {
        let failed = report.failed.iter();
        failed
            .map(|f| format!("{}: {}", f.name, f.message))
            .collect()
    }

    /// Applies the source's package, and stops dead at `point`.
    fn stop_at(pair: &Pair, package: &Path, point: &'static str) {
        let _hooked = hook(move |at| {
            if at == point {
                panic!("stopped at {at}")
            }
        });
        let stopped = catch_unwind(AssertUnwindSafe(|| {
            pair.on("replica", |store| {
                drop(apply(store, package, &all(), false))
            })
        }));
        assert!(stopped.is_err(), "never reached '{point}'");
    }

    fn base(pair: &Pair) -> PathBuf {
        pair.library("replica").parent().unwrap().to_path_buf()
    }

    /// Every file and link below `root` with its contents, without what a
    /// launch or a lock writes.
    fn tree(root: &Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
            let Ok(entry) = entry else { continue };
            let name = entry.path().strip_prefix(root).unwrap();
            let name = name.to_string_lossy().replace('\\', "/");
            if entry.file_type().is_dir() || name.contains(".db") || name.contains("lock") {
                continue;
            }
            let body = fs::read(entry.path()).unwrap_or_default();
            found.push((name, String::from_utf8_lossy(&body).into_owned()));
        }
        found
    }

    fn files(pair: &Pair, name: &str) -> Vec<(String, String)> {
        tree(&pair.library("replica").join(name))
    }

    /// Saved files of every apply, below their dated folder.
    fn saved(pair: &Pair) -> Vec<(String, String)> {
        tree(&base(pair).join("replica-saved"))
            .into_iter()
            .map(|(name, body)| (name.split_once('/').unwrap().1.to_string(), body))
            .collect()
    }

    fn owned(files: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut files: Vec<_> = files
            .iter()
            .map(|(name, body)| (name.to_string(), body.to_string()))
            .collect();
        files.sort();
        files
    }

    /// Path and id of every skill row.
    fn rows(pair: &Pair) -> Vec<(String, String)> {
        pair.on("replica", |store| {
            let mut rows: Vec<_> = store
                .get_all_skills()
                .unwrap()
                .into_iter()
                .map(|s| (relative_skill_path(&s.central_path).unwrap(), s.id))
                .collect();
            rows.sort();
            rows
        })
    }

    fn row_paths(pair: &Pair) -> Vec<String> {
        rows(pair).into_iter().map(|(path, _)| path).collect()
    }

    fn edit(pair: &Pair, machine: &str, name: &str, file: &str, body: &str) {
        write(&pair.library(machine).join(name), file, body);
    }

    fn remove_on_source(pair: &Pair, id: &str) {
        pair.on("source", |store| {
            let skill = store.get_skill_by_id(id).unwrap().unwrap();
            fs::remove_dir_all(&skill.central_path).unwrap();
            store.delete_skill(id).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
    }

    fn move_skill(pair: &Pair, machine: &str, id: &str, to: &str) {
        pair.on(machine, |store| {
            let mut skill = store.get_skill_by_id(id).unwrap().unwrap();
            let place = pair.library(machine).join(to);
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::rename(&skill.central_path, &place).unwrap();
            skill.central_path = place.to_string_lossy().into_owned();
            store.upsert_skill(&skill).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
    }

    fn preset(pair: &Pair, machine: &str, id: &str, name: &str, skills: &[&str]) {
        pair.on(machine, |store| {
            store
                .insert_scenario(&ScenarioRecord {
                    id: id.to_string(),
                    name: name.to_string(),
                    description: None,
                    icon: None,
                    sort_order: 5,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
            for skill in skills {
                store.add_skill_to_scenario(id, skill).unwrap();
            }
            store
                .reorder_scenario_skills(
                    id,
                    &skills.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                )
                .unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
    }

    /// Name, id and members of every preset but "Default".
    fn presets(pair: &Pair) -> Vec<(String, String, Vec<String>)> {
        pair.on("replica", |store| {
            let mut found: Vec<_> = store
                .get_all_scenarios()
                .unwrap()
                .into_iter()
                .filter(|p| p.name != "Default")
                .map(|p| {
                    let skills = store.get_skill_ids_for_scenario(&p.id).unwrap();
                    (p.name, p.id, skills)
                })
                .collect();
            found.sort();
            found
        })
    }

    fn records(pair: &Pair) -> Vec<ReceivedSkill> {
        pair.on("replica", |_| read_records("skills").unwrap())
    }

    fn actions(report: &ApplyReport) -> Vec<Action> {
        report
            .plan
            .skills
            .iter()
            .map(|s| s.action.clone())
            .collect()
    }

    #[test]
    fn each_row_of_the_sync_table_on_disk() {
        type Setup = fn(&Pair);
        struct Case {
            name: &'static str,
            setup: Setup,
            replace: bool,
            on_disk: &'static [(&'static str, &'static str)],
            saved: &'static [(&'static str, &'static str)],
        }
        fn synced(p: &Pair) -> String {
            let id = p.skill("source", "s", V1);
            sync(p);
            id
        }
        fn differing(p: &Pair) {
            p.skill("source", "s", V1);
            p.skill("replica", "s", &[("SKILL.md", "mine")]);
        }
        const CHANGED: &[(&str, &str)] = &[("SKILL.md", "v2"), (".gitignore", ".env\n")];
        const EDITED: &[(&str, &str)] = &[
            ("skills/s/SKILL.md", "mine"),
            ("skills/s/.gitignore", ".env\n"),
        ];
        let case = |name, setup, replace, on_disk, saved| Case {
            name,
            setup,
            replace,
            on_disk,
            saved,
        };
        let cases = [
            case(
                "missing",
                |p| drop(p.skill("source", "s", V1)),
                false,
                V1,
                &[],
            ),
            case(
                "source changed",
                |p| {
                    synced(p);
                    edit(p, "source", "s", "SKILL.md", "v2");
                },
                false,
                CHANGED,
                &[],
            ),
            case(
                "both changed",
                |p| {
                    synced(p);
                    edit(p, "source", "s", "SKILL.md", "v2");
                    edit(p, "replica", "s", "SKILL.md", "mine");
                },
                false,
                CHANGED,
                EDITED,
            ),
            case(
                "edited",
                |p| {
                    synced(p);
                    edit(p, "replica", "s", "SKILL.md", "mine");
                },
                false,
                V1,
                EDITED,
            ),
            case(
                "identical",
                |p| {
                    p.skill("source", "s", V1);
                    p.skill("replica", "s", V1);
                },
                false,
                V1,
                &[],
            ),
            case("different", differing, false, &[("SKILL.md", "mine")], &[]),
            case(
                "chosen",
                differing,
                true,
                V1,
                &[("skills/s/SKILL.md", "mine")],
            ),
            case(
                "deleted",
                |p| {
                    let id = synced(p);
                    remove_on_source(p, &id);
                },
                false,
                &[],
                &[],
            ),
            case(
                "deleted, edited",
                |p| {
                    let id = synced(p);
                    remove_on_source(p, &id);
                    edit(p, "replica", "s", "SKILL.md", "mine");
                },
                false,
                &[],
                EDITED,
            ),
            case(
                "deleted, with .env",
                |p| {
                    let id = synced(p);
                    remove_on_source(p, &id);
                    edit(p, "replica", "s", ".env", "secret");
                },
                false,
                &[],
                &[
                    ("skills/s/SKILL.md", "v1"),
                    ("skills/s/.gitignore", ".env\n"),
                    ("skills/s/.env", "secret"),
                ],
            ),
            case(
                "folder removed here",
                |p| {
                    synced(p);
                    fs::remove_dir_all(p.library("replica").join("s")).unwrap();
                },
                false,
                V1,
                &[],
            ),
        ];
        for case in cases {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            (case.setup)(&pair);
            let replace = ReplaceChoice {
                all: case.replace,
                names: Vec::new(),
            };
            let report = sync_with(&pair, &replace);
            let paths: &[&str] = match case.on_disk {
                [] => &["other"],
                _ => &["other", "s"],
            };
            assert_eq!(row_paths(&pair), paths, "{}", case.name);
            assert_eq!(files(&pair, "s"), owned(case.on_disk), "{}", case.name);
            assert_eq!(saved(&pair), owned(case.saved), "{}", case.name);
            let copies = !case.saved.is_empty();
            assert_eq!(report.saved_to.is_some(), copies, "{}", case.name);
            assert!(report.git_paused);
            assert!(!pair.library("replica").join(".replica-work").exists());
        }
    }

    #[test]
    fn a_skill_never_received_is_left_alone() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        let mine = pair.skill("replica", "mine", &[("SKILL.md", "m")]);
        sync(&pair);
        assert!(rows(&pair).contains(&("mine".into(), mine)));
        assert_eq!(files(&pair, "mine"), owned(&[("SKILL.md", "m")]));
    }

    #[test]
    fn an_env_file_survives_an_update() {
        let pair = Pair::new();
        pair.skill(
            "source",
            "s",
            &[("SKILL.md", "v1"), (".gitignore", ".env\nlogs/\n")],
        );
        sync(&pair);
        edit(&pair, "replica", "s", ".env", "secret");
        edit(&pair, "replica", "s", "logs/deep/a.log", "log");
        edit(&pair, "source", "s", "SKILL.md", "v2");
        assert!(sync(&pair).saved_to.is_none());
        let disk = files(&pair, "s");
        assert!(disk.contains(&(".env".into(), "secret".into())));
        assert!(disk.contains(&("logs/deep/a.log".into(), "log".into())));
        assert!(disk.contains(&("SKILL.md".into(), "v2".into())));
    }

    #[test]
    fn an_ignored_file_the_source_now_sends_is_saved() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        edit(&pair, "replica", "s", ".env", "secret");
        edit(&pair, "source", "s", ".gitignore", "");
        edit(&pair, "source", "s", ".env", "sent");
        sync(&pair);
        assert!(files(&pair, "s").contains(&(".env".into(), "sent".into())));
        assert!(saved(&pair).contains(&("skills/s/.env".into(), "secret".into())));
    }

    #[test]
    fn tags_and_presets_match_after_a_restart() {
        let pair = Pair::new();
        let a = pair.skill("source", "a", V1);
        let b = pair.skill("source", "b", V1);
        pair.on("source", |store| {
            store
                .set_tags_for_skill(&a, &["one".into(), "two".into()])
                .unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        preset(&pair, "source", "p", "work", &[&b, &a]);
        sync(&pair);
        let tags = |id: &str| {
            pair.on("replica", |store| {
                store.get_tags_map().unwrap().remove(id).unwrap_or_default()
            })
        };
        assert_eq!(tags(&a), ["one", "two"]);
        let work = |skills: &[&String]| {
            let skills = skills.iter().map(|s| s.to_string()).collect();
            vec![("work".to_string(), "p".to_string(), skills)]
        };
        assert_eq!(presets(&pair), work(&[&b, &a]));

        pair.on("source", |store| {
            store.set_tags_for_skill(&a, &["three".into()]).unwrap();
            store
                .reorder_scenario_skills("p", &[a.clone(), b.clone()])
                .unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        assert!(sync(&pair).saved_to.is_none());
        assert_eq!(tags(&a), ["three"]);
        assert_eq!(presets(&pair), work(&[&a, &b]));

        pair.on("source", |store| {
            store.delete_scenario("p").unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        assert!(sync(&pair).saved_to.is_none());
        assert_eq!(presets(&pair), []);
    }

    #[test]
    fn an_edited_preset_is_saved_before_it_changes() {
        let pair = Pair::new();
        let a = pair.skill("source", "a", V1);
        let b = pair.skill("source", "b", V1);
        preset(&pair, "source", "p", "a/b", &[&a, &b]);
        sync(&pair);
        pair.on("replica", |store| {
            store.remove_skill_from_scenario("p", &a).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        // Its last member is deleted by the same apply.
        remove_on_source(&pair, &b);
        sync(&pair);
        assert_eq!(presets(&pair)[0].2, [a]);
        let copies = saved(&pair);
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].0, "presets/a_b.json");
        let copy: PresetEntry = serde_json::from_str(&copies[0].1).unwrap();
        assert_eq!(
            (copy.name.as_str(), copy.skills),
            ("a/b", vec!["b".to_string()])
        );
    }

    #[test]
    fn a_replaced_preset_keeps_its_id_and_leaves_a_copy() {
        let pair = Pair::new();
        let s = pair.skill("source", "s", V1);
        let mine = pair.skill("replica", "mine", V1);
        preset(&pair, "source", "p", "work", &[&s]);
        preset(&pair, "replica", "q", "work", &[&mine]);
        sync(&pair);
        assert_eq!(presets(&pair), [("work".into(), "q".into(), vec![mine])]);
        assert_eq!(saved(&pair), []);
        sync_with(&pair, &all());
        assert_eq!(presets(&pair), [("work".into(), "q".into(), vec![s])]);
        assert_eq!(saved(&pair)[0].0, "presets/work.json");
        pair.on("replica", |_| {
            let records: Vec<ReceivedPreset> = read_records("presets").unwrap();
            let record = records.iter().find(|r| r.preset.id == "p").unwrap();
            assert_eq!(record.local_id, "q");
        });
    }

    #[test]
    fn a_received_preset_takes_the_place_of_another() {
        let pair = Pair::new();
        let s = pair.skill("source", "s", V1);
        let mine = pair.skill("replica", "mine", V1);
        preset(&pair, "source", "p", "old", &[&s]);
        sync(&pair);
        preset(&pair, "replica", "q", "new", &[&mine]);
        pair.on("source", |store| {
            store.update_scenario("p", "new", None, None).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        sync_with(&pair, &all());
        assert_eq!(presets(&pair), [("new".into(), "p".into(), vec![s])]);
        let names: Vec<_> = saved(&pair).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["presets/new.json", "presets/old.json"]);
    }

    #[test]
    fn a_second_apply_changes_nothing() {
        let pair = Pair::new();
        let s = pair.skill("source", "s", V1);
        pair.skill("replica", "s", V1);
        pair.skill(
            "source",
            "t",
            &[("SKILL.md", "---\nname: Other\ndescription: d\n---\n")],
        );
        preset(&pair, "source", "p", "work", &[&s]);
        let package = pair.package();
        run(&pair, &package, &all(), false);
        let modified = || {
            let files = walkdir::WalkDir::new(base(&pair)).into_iter().flatten();
            files
                .filter(|e| e.file_type().is_file())
                .filter(|e| {
                    let name = e.file_name().to_string_lossy();
                    !name.contains(".db") && !name.contains("lock")
                })
                .map(|e| {
                    (
                        e.path().to_path_buf(),
                        e.metadata().unwrap().modified().unwrap(),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let rows = || {
            pair.on("replica", |store| {
                serde_json::to_value((
                    store.get_all_skills().unwrap(),
                    store.list_audit(None).unwrap(),
                ))
                .unwrap()
            })
        };
        let before = (rows(), modified());
        std::thread::sleep(std::time::Duration::from_millis(20));
        let report = run(&pair, &package, &all(), false);
        for step in report.plan.skills.iter().chain(&report.plan.presets) {
            assert_eq!(step.action, Action::Unchanged, "{}", step.name);
        }
        assert!(report.saved_to.is_none());
        assert_eq!((rows(), modified()), before);
    }

    #[test]
    fn a_dry_run_changes_nothing() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        pair.skill("replica", "s", &[("SKILL.md", "mine")]);
        let package = pair.package();
        let before = tree(&base(&pair));
        let report = run(&pair, &package, &all(), true);
        assert!(report.dry_run && !report.git_paused);
        assert_eq!(actions(&report), [Action::Replace]);
        assert_eq!(tree(&base(&pair)), before);
        assert!(!base(&pair).join("replica").exists());
        assert!(!base(&pair).join("replica-saved").exists());
    }

    #[test]
    fn a_preview_and_the_apply_after_it_have_the_same_plan() {
        let pair = Pair::new();
        for name in ["add", "change", "gone", "same"] {
            pair.skill("source", name, V1);
        }
        pair.skill("replica", "change", &[("SKILL.md", "mine")]);
        let gone = pair.on("source", |store| {
            let skills = store.get_all_skills().unwrap();
            skills.into_iter().find(|s| s.name == "gone").unwrap().id
        });
        sync(&pair);
        remove_on_source(&pair, &gone);
        edit(&pair, "source", "add", "SKILL.md", "v2");
        let package = pair.package();
        let plan =
            |dry_run| serde_json::to_value(run(&pair, &package, &all(), dry_run).plan).unwrap();
        assert_eq!(plan(true), plan(false));
    }

    /// Stops at each point of `points`, restarts, applies again and checks.
    fn stopped(points: &[&'static str], setup: impl Fn(&Pair), check: impl Fn(&Pair, &str)) {
        for point in points {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            setup(&pair);
            let package = pair.package();
            stop_at(&pair, &package, point);
            assert!(base(&pair).join("replica/state.json").exists(), "{point}");
            let report = run(&pair, &package, &all(), false);
            assert_eq!(messages(&report), [""; 0], "{point}");
            check(&pair, point);
            assert!(!pair.library("replica").join(".replica-work").exists());
            let copies = saved(&pair);
            let again = run(&pair, &package, &all(), false);
            assert!(
                actions(&again).iter().all(|a| *a == Action::Unchanged),
                "{point}"
            );
            assert_eq!(saved(&pair), copies, "{point}");
        }
    }

    const SWAP: &[&str] = &[
        "built",
        "first rename",
        "second rename",
        "old folder",
        "skill row",
        "tags",
        "metadata",
        "record",
    ];

    /// A synced skill with a local edit, a local `.env` and a local preset.
    fn edited(pair: &Pair) -> String {
        let id = pair.skill("source", "s", V1);
        sync(pair);
        edit(pair, "replica", "s", "SKILL.md", "mine");
        edit(pair, "replica", "s", ".env", "secret");
        preset(pair, "replica", "own", "own", &[&id]);
        id
    }

    fn check_updated(pair: &Pair, path: &str, point: &str) {
        let (id, body) = {
            let found = rows(pair).into_iter().find(|(at, _)| at == path);
            (found.expect(point).1, files(pair, path))
        };
        assert!(body.contains(&("SKILL.md".into(), "v2".into())), "{point}");
        assert!(body.contains(&(".env".into(), "secret".into())), "{point}");
        assert!(
            saved(pair).contains(&("skills/s/SKILL.md".into(), "mine".into())),
            "{point}"
        );
        let own = presets(pair).into_iter().find(|p| p.0 == "own");
        assert_eq!(own.expect(point).2, [id], "{point}");
    }

    #[test]
    fn an_interrupted_apply_finishes_on_the_next_run() {
        stopped(
            SWAP,
            |pair| {
                edited(pair);
                edit(pair, "source", "s", "SKILL.md", "v2");
            },
            |pair, point| check_updated(pair, "s", point),
        );
    }

    #[test]
    fn an_interrupted_move_finishes_on_the_next_run() {
        // Beside the old folder, inside it, and with a parent that is new.
        for to in ["t", "s/t", "new/t"] {
            stopped(
                SWAP,
                |pair| {
                    let id = edited(pair);
                    move_skill(pair, "source", &id, "moving");
                    move_skill(pair, "source", &id, to);
                    edit(pair, "source", to, "SKILL.md", "v2");
                },
                |pair, point| {
                    check_updated(pair, to, point);
                    assert_eq!(row_paths(pair).len(), 2, "{point}");
                    assert!(!pair.library("replica").join("s/SKILL.md").exists());
                },
            );
        }
    }

    #[test]
    fn an_interrupted_delete_finishes_on_the_next_run() {
        stopped(
            &[
                "first rename",
                "old folder",
                "skill row",
                "metadata",
                "record",
            ],
            |pair| {
                let id = edited(pair);
                remove_on_source(pair, &id);
            },
            |pair, point| {
                assert_eq!(row_paths(pair), ["other"], "{point}");
                assert_eq!(files(pair, "s"), [], "{point}");
                let copies = saved(pair);
                for file in [("SKILL.md", "mine"), (".env", "secret")] {
                    let file = (format!("skills/s/{}", file.0), file.1.to_string());
                    assert!(copies.contains(&file), "{point}");
                }
            },
        );
    }

    #[test]
    fn an_interrupted_replace_of_two_folders_finishes_on_the_next_run() {
        let mut points = SWAP.to_vec();
        points.extend(["replaced row", "received folder"]);
        stopped(
            &points,
            |pair| {
                let id = edited(pair);
                let theirs = &[("SKILL.md", "theirs"), V1[1], (".env", "theirs")];
                pair.skill("replica", "t", theirs);
                move_skill(pair, "source", &id, "t");
                edit(pair, "source", "t", "SKILL.md", "v2");
            },
            |pair, point| {
                assert_eq!(row_paths(pair), ["other", "t"], "{point}");
                assert_eq!(files(pair, "s"), [], "{point}");
                let copies = saved(pair);
                for (file, body) in [
                    ("skills/s/SKILL.md", "mine"),
                    ("skills/s/.env", "secret"),
                    ("skills/t/SKILL.md", "theirs"),
                    ("skills/t/.env", "theirs"),
                ] {
                    assert!(copies.contains(&(file.into(), body.into())), "{point}");
                }
                let env = (".env".to_string(), "secret".to_string());
                assert!(files(pair, "t").contains(&env), "{point}");
                let own = presets(pair).into_iter().find(|p| p.0 == "own");
                assert_eq!(own.unwrap().2, [rows(pair)[1].1.clone()], "{point}");
            },
        );
    }

    /// Moves a skill on the replica as if it had been received there.
    fn received_at(pair: &Pair, id: &str, to: &str) {
        move_skill(pair, "replica", id, to);
        pair.on("replica", |_| {
            let records: Vec<ReceivedSkill> = read_records("skills").unwrap();
            let mut record = records.into_iter().find(|r| r.local_id == id).unwrap();
            record.path = to.to_string();
            let file = format!("skills/{}.json", record.source_id);
            state::write_json(&state::dir().join(file), &record).unwrap();
        });
    }

    #[test]
    fn an_interrupted_replace_around_or_inside_the_skill_finishes() {
        for (from, to) in [("s/t", "s"), ("s", "s/t")] {
            stopped(
                &[SWAP, &["replaced row"]].concat(),
                |pair| {
                    let id = pair.skill("source", "s", V1);
                    sync(pair);
                    if from != "s" {
                        received_at(pair, &id, "moving");
                        received_at(pair, &id, from);
                    }
                    edit(pair, "replica", from, "SKILL.md", "mine");
                    edit(pair, "replica", from, ".env", "secret");
                    preset(pair, "replica", "own", "own", &[&id]);
                    let theirs = &[("SKILL.md", "theirs"), V1[1], (".env", "theirs")];
                    pair.skill("replica", to, theirs);
                    move_skill(pair, "source", &id, "moving");
                    move_skill(pair, "source", &id, to);
                    edit(pair, "source", to, "SKILL.md", "v2");
                },
                |pair, point| {
                    assert_eq!(row_paths(pair), ["other", to], "{point}");
                    let expected = owned(&[("SKILL.md", "v2"), V1[1], (".env", "secret")]);
                    assert_eq!(files(pair, to), expected, "{point}");
                    let copies = saved(pair);
                    for (at, body) in [(from, "mine"), (to, "theirs")] {
                        let file = (format!("skills/{at}/SKILL.md"), body.to_string());
                        assert!(copies.contains(&file), "{point}: {copies:?}");
                    }
                    let own = presets(pair).into_iter().find(|p| p.0 == "own");
                    assert_eq!(own.unwrap().2, [rows(pair)[1].1.clone()], "{point}");
                },
            );
        }
    }

    #[test]
    fn an_adopted_folder_gets_the_received_skills_ignored_files() {
        let pair = Pair::new();
        let id = pair.skill("source", "s", V1);
        sync(&pair);
        edit(&pair, "replica", "s", ".env", "secret");
        pair.skill("replica", "t", &[V1[0], V1[1], (".env", "theirs")]);
        move_skill(&pair, "source", &id, "t");
        let report = sync(&pair);
        assert_eq!(actions(&report), [Action::Adopt]);
        assert!(report.plan.skills[0].save_copy);
        assert!(files(&pair, "t").contains(&(".env".into(), "secret".into())));
        assert!(saved(&pair).contains(&("skills/t/.env".into(), "theirs".into())));
        assert_eq!(rows(&pair), [("t".to_string(), id)]);
    }

    #[test]
    fn a_replaced_local_skill_keeps_its_ignored_files() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        let mine = &[("SKILL.md", "mine"), V1[1], (".env", "secret")];
        pair.skill("replica", "s", mine);
        sync_with(&pair, &all());
        assert!(files(&pair, "s").contains(&(".env".into(), "secret".into())));
    }

    #[test]
    fn a_replaced_folder_without_a_row_keeps_its_ignored_files() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        pair.skill("replica", "other", &[("SKILL.md", "o")]);
        edit(&pair, "replica", "s", "SKILL.md", "mine");
        edit(&pair, "replica", "s", ".gitignore", ".env\n");
        edit(&pair, "replica", "s", ".env", "secret");
        sync_with(&pair, &all());
        assert!(files(&pair, "s").contains(&(".env".into(), "secret".into())));
    }

    #[test]
    fn a_local_skill_made_at_a_received_path_does_not_move() {
        let pair = Pair::new();
        pair.skill("source", "other", &[("SKILL.md", "o")]);
        let id = pair.skill("source", "s", V1);
        sync(&pair);
        pair.on("replica", |store| {
            fs::remove_dir_all(pair.library("replica").join("s")).unwrap();
            store.delete_skill(&id).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        let mine = pair.skill("replica", "s", &[("SKILL.md", "mine")]);
        move_skill(&pair, "source", &id, "t");
        sync(&pair);
        assert_eq!(files(&pair, "s"), owned(&[("SKILL.md", "mine")]));
        assert_eq!(files(&pair, "t"), owned(V1));
        assert!(rows(&pair).contains(&("s".to_string(), mine)));
        assert!(rows(&pair).contains(&("t".to_string(), id)));
    }

    #[test]
    fn a_folder_that_holds_another_skill_is_not_deleted_or_moved() {
        for deleted in [true, false] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = pair.skill("source", "s", V1);
            sync(&pair);
            let inner = pair.skill("replica", "s/mine", &[("SKILL.md", "inner")]);
            let before = files(&pair, "s");
            if deleted {
                remove_on_source(&pair, &id);
            } else {
                move_skill(&pair, "source", &id, "t");
            }
            let package = pair.package();
            for dry_run in [true, false] {
                let report = run(&pair, &package, &all(), dry_run);
                assert_eq!(messages(&report), [""; 0]);
                let mut steps = report.plan.skills.iter();
                let step = steps.find(|step| step.source_id == id).unwrap();
                assert_eq!(step.action, Action::Conflict);
                let reason = step.reason.as_deref().unwrap();
                assert!(reason.contains("mine"), "{reason}");
            }
            assert_eq!(files(&pair, "s"), before);
            assert!(rows(&pair).contains(&("s/mine".to_string(), inner)));
            assert!(rows(&pair).contains(&("s".to_string(), id)));
        }
    }

    #[test]
    fn a_skill_added_inside_after_the_plan_stops_the_delete() {
        let pair = Pair::new();
        pair.skill("source", "other", &[("SKILL.md", "o")]);
        let id = pair.skill("source", "s", V1);
        sync(&pair);
        remove_on_source(&pair, &id);
        let path = pair.package();
        let package = Package::open(&path).unwrap();
        let plan = pair.on("replica", |store| {
            plan::build(store, &package, &all()).unwrap()
        });
        pair.skill("replica", "s/mine", &[("SKILL.md", "inner")]);
        pair.on("replica", |store| {
            let run = Run {
                store,
                package: &package,
                root: central_repo::skills_dir(),
                saved: base(&pair).join("replica-saved/now"),
                undeployed: RefCell::default(),
            };
            let failed = run.all(&plan).unwrap();
            assert_eq!(failed.len(), 1);
            assert!(failed[0].message.contains("mine"), "{}", failed[0].message);
        });
        assert_eq!(row_paths(&pair), ["other", "s", "s/mine"]);
        assert!(files(&pair, "s").contains(&("mine/SKILL.md".into(), "inner".into())));
    }

    #[test]
    fn a_deleted_skill_moved_into_another_one_stays_with_it() {
        let pair = Pair::new();
        pair.skill("source", "other", &[("SKILL.md", "o")]);
        let outer = pair.skill("source", "s", V1);
        let inner = pair.skill("source", "unrelated", &[("SKILL.md", "inner")]);
        sync(&pair);
        move_skill(&pair, "replica", &inner, "s/inner");
        remove_on_source(&pair, &outer);
        remove_on_source(&pair, &inner);
        let report = sync(&pair);
        let step = report.plan.skills.iter().find(|s| s.source_id == outer);
        assert_eq!(step.unwrap().action, Action::Conflict);
        assert_eq!(messages(&report), [""; 0]);
        assert_eq!(row_paths(&pair), ["other", "s", "s/inner"]);
    }

    #[test]
    fn a_folder_is_deleted_once_the_skills_inside_it_leave() {
        // The inner one is deleted too, or moves out.
        for inner_deleted in [true, false] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let outer = pair.skill("source", "s", V1);
            let inner = pair.skill("source", "u", &[("SKILL.md", "inner")]);
            sync(&pair);
            received_at(&pair, &inner, "s/inner");
            remove_on_source(&pair, &outer);
            if inner_deleted {
                remove_on_source(&pair, &inner);
            }
            sync(&pair);
            let left: &[&str] = match inner_deleted {
                true => &["other"],
                false => &["other", "u"],
            };
            assert_eq!(row_paths(&pair), left);
            assert_eq!(files(&pair, "s"), []);
            assert_eq!(records(&pair).len(), left.len());
        }
    }

    #[test]
    fn a_received_skill_moved_here_is_brought_back() {
        // Its old place is empty, or holds a new skill.
        for occupied in [false, true] {
            let pair = Pair::new();
            let id = pair.skill("source", "s", V1);
            sync(&pair);
            move_skill(&pair, "replica", &id, "u");
            edit(&pair, "replica", "u", "SKILL.md", "mine");
            edit(&pair, "replica", "u", ".env", "secret");
            if occupied {
                pair.skill("replica", "s", &[("SKILL.md", "new")]);
            }
            let report = sync_with(&pair, &all());
            let action = if occupied {
                Action::Replace
            } else {
                Action::Update
            };
            assert_eq!(actions(&report), [action]);
            assert!(report.plan.skills[0].save_copy);
            assert_eq!(rows(&pair), [("s".to_string(), id)]);
            assert_eq!(files(&pair, "u"), []);
            let expected = owned(&[V1[0], V1[1], (".env", "secret")]);
            assert_eq!(files(&pair, "s"), expected);
            let copies = saved(&pair);
            assert!(copies.contains(&("skills/u/SKILL.md".into(), "mine".into())));
            let new = ("skills/s/SKILL.md".to_string(), "new".to_string());
            assert_eq!(copies.contains(&new), occupied);
        }
    }

    #[test]
    fn an_interrupted_first_apply_does_not_block_the_next_launch() {
        for point in SWAP {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            pair.on("replica", |store| {
                sync_metadata::write_all_from_db(store).unwrap()
            });
            let package = pair.package();
            stop_at(&pair, &package, point);
            run(&pair, &package, &ReplaceChoice::default(), false);
            assert_eq!(row_paths(&pair), ["s"], "{point}");
            assert_eq!(files(&pair, "s"), owned(V1), "{point}");
        }
    }

    #[test]
    fn an_interrupted_preset_finishes_on_the_next_run() {
        for point in ["presets saved", "preset rows", "preset metadata"] {
            let pair = Pair::new();
            let a = pair.skill("source", "a", V1);
            let b = pair.skill("source", "b", V1);
            preset(&pair, "source", "p", "work", &[&a]);
            preset(&pair, "source", "gone", "gone", &[&a]);
            sync(&pair);
            pair.on("source", |store| {
                store.add_skill_to_scenario("p", &b).unwrap();
                store
                    .reorder_scenario_skills("p", &[a.clone(), b.clone()])
                    .unwrap();
                store.delete_scenario("gone").unwrap();
                sync_metadata::write_all_from_db(store).unwrap();
            });
            let package = pair.package();
            stop_at(&pair, &package, point);
            run(&pair, &package, &ReplaceChoice::default(), false);
            let work = ("work".to_string(), "p".to_string(), vec![a, b]);
            assert_eq!(presets(&pair), [work], "{point}");
            assert_eq!(saved(&pair), [], "{point}");
        }
    }

    #[test]
    fn an_edit_made_after_the_plan_is_saved() {
        // Edits to a sent file, an ignored file, and a new file.
        for (file, body) in [("SKILL.md", "late"), (".env", "late"), ("notes.md", "late")] {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            sync(&pair);
            edit(&pair, "replica", "s", ".env", "secret");
            edit(&pair, "source", "s", "SKILL.md", "v2");
            let folder = pair.library("replica").join("s");
            let _hooked = hook(move |at| {
                if at == "built" {
                    write(&folder, file, body);
                }
            });
            let report = sync(&pair);
            assert!(!report.plan.skills[0].save_copy);
            assert!(report.saved_to.is_some());
            let copy = (format!("skills/s/{file}"), body.to_string());
            assert!(saved(&pair).contains(&copy), "{file}");
        }
    }

    #[test]
    fn one_failing_skill_does_not_stop_the_others() {
        let pair = Pair::new();
        for name in ["a", "b", "c"] {
            pair.skill("source", name, V1);
        }
        sync(&pair);
        let before = serde_json::to_value(records(&pair)).unwrap();
        for name in ["a", "b", "c"] {
            edit(&pair, "source", name, "SKILL.md", "v2");
        }
        edit(&pair, "replica", "a", ".env", "secret");
        edit(&pair, "replica", "a", "SKILL.md", "mine");
        let package = pair.package();
        // The first skill's new folder vanishes, so its second rename fails.
        let new = pair.library("replica").join(".replica-work/new");
        let failed = Rc::new(RefCell::new(false));
        let _hooked = hook(move |at| {
            if at == "first rename" && !failed.replace(true) {
                fs::remove_dir_all(&new).unwrap();
            }
        });
        let report = run(&pair, &package, &ReplaceChoice::default(), false);
        let name = report.plan.skills[0].name.clone();
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].name, name);
        for skill in ["a", "b", "c"] {
            let body = files(&pair, skill)
                .into_iter()
                .find(|(file, _)| file == "SKILL.md")
                .unwrap()
                .1;
            let old = if name == "a" { "mine" } else { "v1" };
            assert_eq!(body, if skill == name { old } else { "v2" });
        }
        assert_eq!(row_paths(&pair), ["a", "b", "c"]);
        assert!(files(&pair, "a").contains(&(".env".into(), "secret".into())));
        let after = serde_json::to_value(records(&pair)).unwrap();
        let of = |records: &serde_json::Value| {
            let records = records.as_array().unwrap().iter();
            let mut found = records.filter(|r| r["path"] == name.as_str());
            found.next().unwrap().clone()
        };
        assert_eq!(of(&before), of(&after));
        // Nothing is left that keeps the next one from succeeding.
        run(&pair, &package, &ReplaceChoice::default(), false);
        assert!(files(&pair, &name).contains(&("SKILL.md".into(), "v2".into())));
    }

    #[test]
    fn a_first_skill_that_fails_leaves_no_row_and_no_blocked_launch() {
        // With metadata from an earlier launch, and without any.
        for metadata in [true, false] {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            if metadata {
                pair.on("replica", |store| {
                    sync_metadata::write_all_from_db(store).unwrap()
                });
            } else {
                edit(&pair, "replica", "s", "SKILL.md", "mine");
            }
            edit(&pair, "replica", ".skills-manager", "notes.txt", "mine");
            let new = pair.library("replica").join(".replica-work/new");
            let hooked = hook(move |at| {
                if at == "first rename" {
                    fs::remove_dir_all(&new).unwrap();
                }
            });
            let report = run(&pair, &pair.package(), &all(), false);
            assert_eq!(report.failed.len(), 1);
            drop(hooked);
            assert_eq!(rows(&pair), []);
            let metadata = files(&pair, ".skills-manager");
            let notes = ("notes.txt".to_string(), "mine".to_string());
            assert!(metadata.contains(&notes), "{metadata:?}");
            sync_with(&pair, &all());
            assert_eq!(files(&pair, "s"), owned(V1));
        }
    }

    #[test]
    fn a_skill_with_another_local_id_keeps_its_id_notes_and_presets() {
        for (body, replace) in [("v1", false), ("mine", true)] {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            let id = pair.skill("replica", "s", &[("SKILL.md", body), V1[1]]);
            preset(&pair, "replica", "own", "own", &[&id]);
            pair.on("replica", |store| {
                store.set_note_for_skill(&id, "note").unwrap()
            });
            let replace = ReplaceChoice {
                all: replace,
                names: Vec::new(),
            };
            sync_with(&pair, &replace);
            assert_eq!(rows(&pair), [("s".to_string(), id.clone())]);
            assert_eq!(files(&pair, "s"), owned(V1));
            let note = pair.on("replica", |store| store.get_note_for_skill(&id).unwrap());
            assert_eq!(note.as_deref(), Some("note"));
            assert_eq!(presets(&pair), [("own".into(), "own".into(), vec![id])]);
        }
    }

    fn note(pair: &Pair, id: &str, note: &str) {
        pair.on("replica", |store| {
            store.set_note_for_skill(id, note).unwrap()
        });
    }

    fn notes(pair: &Pair) -> Vec<(String, String)> {
        let notes = pair.on("replica", |store| store.get_notes_map().unwrap());
        notes.into_iter().collect()
    }

    #[test]
    fn a_local_skill_that_gives_way_leaves_its_presets_and_note() {
        let cases = [
            ("v1", None, "local"),
            ("mine", None, "local"),
            ("v1", Some("own"), "own / local"),
            ("v1", Some("local"), "local"),
        ];
        // The received skill moves to `t`, and may have lost its row here.
        for (body, own, expected) in cases {
            for missing in [false, true] {
                let at = format!("{body} {own:?} {missing}");
                let pair = Pair::new();
                let id = pair.skill("source", "s", V1);
                let b = pair.skill("source", "b", &[("SKILL.md", "b")]);
                sync(&pair);
                let local = pair.skill("replica", "t", &[("SKILL.md", body), V1[1]]);
                preset(&pair, "replica", "both", "both", &[&local, &b, &id]);
                preset(&pair, "replica", "own", "own", &[&local, &b]);
                note(&pair, &local, "local");
                own.iter().for_each(|own| note(&pair, &id, own));
                if missing {
                    pair.on("replica", |store| {
                        fs::remove_dir_all(pair.library("replica").join("s")).unwrap();
                        store.delete_skill(&id).unwrap();
                        sync_metadata::write_all_from_db(store).unwrap();
                    });
                }
                move_skill(&pair, "source", &id, "t");
                let report = sync_with(&pair, &all());
                let action = match body {
                    "v1" => Action::Adopt,
                    _ => Action::Replace,
                };
                assert!(actions(&report).contains(&action), "{at}");
                let both = match missing {
                    true => vec![id.clone(), b.clone()],
                    false => vec![b.clone(), id.clone()],
                };
                let kept = [
                    ("both".into(), "both".into(), both),
                    ("own".into(), "own".into(), vec![id.clone(), b]),
                ];
                assert_eq!(presets(&pair), kept, "{at}");
                assert_eq!(notes(&pair), [(id, expected.to_string())], "{at}");
            }
        }
    }

    #[test]
    fn a_stop_loses_no_preset_or_note_of_a_skill_that_gives_way() {
        // The paths of the received skill before and after, and of the local one.
        for (from, to) in [("s", "t"), ("s", "s/t"), ("t/s", "t")] {
            for body in ["v1", "mine"] {
                stopped_anywhere(
                    |pair| {
                        let id = pair.skill("source", "x", V1);
                        move_skill(pair, "source", &id, from);
                        sync(pair);
                        let local = pair.skill("replica", to, &[("SKILL.md", body), V1[1]]);
                        preset(pair, "replica", "own", "own", &[&local]);
                        note(pair, &local, "local");
                        note(pair, &id, "received");
                        move_skill(pair, "source", &id, "z");
                        move_skill(pair, "source", &id, to);
                    },
                    |pair, point| {
                        let at = format!("{from} {to} {body} {point}");
                        let rows = rows(pair);
                        let (_, id) = rows.iter().find(|(path, _)| path == to).expect(&at);
                        let own = ("own".into(), "own".into(), vec![id.clone()]);
                        assert_eq!(presets(pair), [own], "{at}");
                        let note = (id.clone(), "received / local".to_string());
                        assert_eq!(notes(pair), [note], "{at}");
                    },
                );
            }
        }
    }

    #[test]
    fn a_missing_folder_is_added_to_its_own_row() {
        let pair = Pair::new();
        let id = pair.skill("source", "s", V1);
        sync(&pair);
        let package = pair.package();
        let row = pair.on("replica", |store| {
            preset_row(store, "own", &id);
            fs::remove_dir_all(pair.library("replica").join("s")).unwrap();
            let report = apply(store, &package, &ReplaceChoice::default(), false).unwrap();
            assert_eq!(actions(&report), [Action::Add]);
            store.get_skill_by_id(&id).unwrap().unwrap()
        });
        assert_eq!(rows(&pair), [("s".to_string(), row.id.clone())]);
        assert_eq!(presets(&pair), [("own".into(), "own".into(), vec![row.id])]);
    }

    fn preset_row(store: &SkillStore, id: &str, skill: &str) {
        store
            .insert_scenario(&ScenarioRecord {
                id: id.to_string(),
                name: id.to_string(),
                description: None,
                icon: None,
                sort_order: 5,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario(id, skill).unwrap();
    }

    const MODES: [&str; 2] = ["symlink", "copy"];

    fn setting(pair: &Pair, key: &str, value: &str) {
        pair.on("replica", |store| store.set_setting(key, value).unwrap());
    }

    fn give(pair: &Pair, machine: &str, id: &str, agent: &str) {
        pair.on(machine, |store| {
            sync_single_skill_to_tool(store, id, agent, DeployIntent::Managed).unwrap()
        });
    }

    fn take(pair: &Pair, machine: &str, id: &str, agent: &str) {
        pair.on(machine, |store| {
            let rows = store.get_targets_for_skill(id).unwrap();
            let row = rows.iter().find(|row| row.tool == agent).unwrap();
            let path = Path::new(&row.target_path);
            let state = sync_engine::classify_target(path, None).unwrap();
            sync_engine::remove_classified_target(path, state).unwrap();
            store.delete_target(id, agent).unwrap();
        });
    }

    /// A skill the source gives to `agents`, received on a replica in `mode`.
    fn given(pair: &Pair, mode: &str, agents: &[&str]) -> String {
        setting(pair, "sync_mode", mode);
        let id = pair.skill("source", "s", V1);
        for agent in agents {
            give(pair, "source", &id, agent);
        }
        sync(pair);
        id
    }

    /// What the replica's agent reads in the SKILL.md of `name`.
    fn seen(pair: &Pair, agent: &str, name: &str) -> Option<String> {
        fs::read_to_string(pair.agent("replica", agent).join(name).join("SKILL.md")).ok()
    }

    /// Names in the replica's agent folder.
    fn names(pair: &Pair, agent: &str) -> Vec<String> {
        let found = fs::read_dir(pair.agent("replica", agent));
        let found = found.into_iter().flatten().flatten();
        let mut names: Vec<_> = found
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Skill id, agent, mode and status of each deployment on the replica.
    fn targets(pair: &Pair) -> Vec<(String, String, String, String)> {
        pair.on("replica", |store| {
            let rows = store.get_all_targets().unwrap().into_iter();
            let mut rows: Vec<_> = rows
                .map(|row| (row.skill_id, row.tool, row.mode, row.status))
                .collect();
            rows.sort();
            rows
        })
    }

    fn target(id: &str, agent: &str, mode: &str) -> (String, String, String, String) {
        (id.into(), agent.into(), mode.into(), "ok".into())
    }

    fn outcomes(report: &ApplyReport) -> Vec<(&str, AgentAction, bool)> {
        let agents = report.plan.agents.iter();
        agents
            .map(|a| (a.agent.as_str(), a.action.clone(), a.save_copy))
            .collect()
    }

    fn edit_copy(pair: &Pair, agent: &str, name: &str, file: &str, body: &str) {
        write(&pair.agent("replica", agent).join(name), file, body);
    }

    #[test]
    fn a_skill_reaches_the_same_agents_and_leaves_the_others() {
        for mode in MODES {
            let pair = Pair::new();
            let id = given(&pair, mode, &["beta"]);
            assert_eq!(targets(&pair), [target(&id, "beta", mode)]);
            assert_eq!(seen(&pair, "beta", "s").unwrap(), "v1");

            take(&pair, "source", &id, "beta");
            give(&pair, "source", &id, "alpha");
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            assert_eq!(targets(&pair), [target(&id, "alpha", mode)]);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
            assert_eq!(names(&pair, "beta"), [""; 0]);
            assert_eq!(saved(&pair), []);

            // An update alone also reaches a copy.
            edit(&pair, "source", "s", "SKILL.md", "v3");
            sync(&pair);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v3", "{mode}");
            assert_eq!(saved(&pair), [], "{mode}");
        }
    }

    #[test]
    fn missing_and_disabled_agents_are_listed_and_untouched() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            let agents = store.get_setting("custom_tools").unwrap().unwrap();
            let mut agents: Vec<serde_json::Value> = serde_json::from_str(&agents).unwrap();
            agents.remove(0);
            let agents = serde_json::to_string(&agents).unwrap();
            store.set_setting("custom_tools", &agents).unwrap();
            store.set_setting("disabled_tools", r#"["beta"]"#).unwrap();
        });
        write(&pair.agent("replica", "beta"), "s/SKILL.md", "mine");
        let id = pair.skill("source", "s", V1);
        give(&pair, "source", &id, "alpha");
        give(&pair, "source", &id, "beta");
        let report = sync(&pair);
        let mut listed = outcomes(&report);
        listed.sort_by_key(|step| step.0);
        let gone = AgentAction::Unavailable;
        assert_eq!(
            listed,
            [("alpha", gone.clone(), false), ("beta", gone, false)]
        );
        assert_eq!(targets(&pair), []);
        assert_eq!(names(&pair, "alpha"), [""; 0]);
        assert_eq!(seen(&pair, "beta", "s").unwrap(), "mine");
        assert_eq!(files(&pair, "s"), owned(V1));
    }

    #[test]
    fn a_disabled_agent_loses_a_skill_it_should_not_have() {
        for mode in MODES {
            let pair = Pair::new();
            let id = given(&pair, mode, &["alpha"]);
            setting(&pair, "disabled_tools", r#"["alpha"]"#);
            take(&pair, "source", &id, "alpha");
            sync(&pair);
            assert_eq!(names(&pair, "alpha"), [""; 0], "{mode}");
            assert_eq!(targets(&pair), [], "{mode}");
        }
    }

    #[test]
    fn a_disabled_agent_loses_the_old_folder_of_a_renamed_skill() {
        for mode in MODES {
            let pair = Pair::new();
            let id = given(&pair, mode, &["alpha"]);
            setting(&pair, "disabled_tools", r#"["alpha"]"#);
            if mode == "copy" {
                edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
            }
            move_skill(&pair, "source", &id, "t");
            give(&pair, "source", &id, "alpha");
            sync(&pair);
            assert_eq!(names(&pair, "alpha"), [""; 0], "{mode}");
            assert_eq!(targets(&pair), [], "{mode}");
            let copy = ("agents/alpha/s/SKILL.md".into(), "mine".into());
            assert_eq!(saved(&pair).contains(&copy), mode == "copy");

            setting(&pair, "disabled_tools", "[]");
            sync(&pair);
            assert_eq!(seen(&pair, "alpha", "t").unwrap(), "v1", "{mode}");
        }
    }

    #[test]
    fn a_folder_we_did_not_create_is_left_alone() {
        for mode in MODES {
            let pair = Pair::new();
            setting(&pair, "sync_mode", mode);
            let id = pair.skill("source", "s", V1);
            give(&pair, "source", &id, "alpha");
            let mine = [("SKILL.md", "mine"), ("notes.txt", "n")];
            for (file, body) in mine {
                edit_copy(&pair, "alpha", "s", file, body);
            }
            let report = sync(&pair);
            assert_eq!(outcomes(&report), [("alpha", AgentAction::Blocked, false)]);
            assert_eq!(
                tree(&pair.agent("replica", "alpha").join("s")),
                owned(&mine)
            );
            assert_eq!(targets(&pair), []);
            assert_eq!(files(&pair, "s"), owned(V1));
        }
    }

    #[test]
    fn a_folder_that_appears_after_the_plan_is_left_alone() {
        for point in ["record", "target row added"] {
            let pair = Pair::new();
            let id = pair.skill("source", "s", V1);
            give(&pair, "source", &id, "alpha");
            let package = pair.package();
            let place = pair.agent("replica", "alpha").join("s");
            let made = place.clone();
            let hooked = hook(move |at| {
                if at == point {
                    write(&made, "SKILL.md", "mine")
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(report.failed.len(), 1, "{point}");
            assert_eq!(report.failed[0].name, "s");
            assert!(report.failed[0].message.starts_with("alpha: "));
            assert_eq!(tree(&place), owned(&[("SKILL.md", "mine")]));
            assert_eq!(targets(&pair), []);
        }
    }

    #[test]
    fn an_edited_agent_copy_is_saved_then_replaced() {
        for incoming in ["v1", "v2"] {
            let pair = Pair::new();
            given(&pair, "copy", &["alpha"]);
            edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
            edit(&pair, "source", "s", "SKILL.md", incoming);
            let report = sync(&pair);
            assert_eq!(outcomes(&report), [("alpha", AgentAction::Deploy, true)]);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), incoming);
            let copy = owned(&[
                ("agents/alpha/s/.gitignore", ".env\n"),
                ("agents/alpha/s/SKILL.md", "mine"),
            ]);
            assert_eq!(saved(&pair), copy);
            assert!(report.saved_to.is_some());
        }
    }

    #[test]
    fn an_edited_agent_copy_is_saved_then_removed() {
        let pair = Pair::new();
        let id = given(&pair, "copy", &["alpha"]);
        edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
        take(&pair, "source", &id, "alpha");
        let report = sync(&pair);
        assert_eq!(outcomes(&report), [("alpha", AgentAction::Remove, true)]);
        assert_eq!(names(&pair, "alpha"), [""; 0]);
        assert_eq!(targets(&pair), []);
        assert!(saved(&pair).contains(&("agents/alpha/s/SKILL.md".into(), "mine".into())));
    }

    #[test]
    fn an_agent_copy_edited_after_the_plan_is_saved() {
        for keeps in [true, false] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["alpha"]);
            edit(&pair, "source", "s", "SKILL.md", "v2");
            if !keeps {
                take(&pair, "source", &id, "alpha");
            }
            let package = pair.package();
            let copy = pair.agent("replica", "alpha").join("s");
            let hooked = hook(move |at| {
                if at == "built" {
                    write(&copy, "late.txt", "late")
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(messages(&report), [""; 0]);
            assert!(!report.plan.agents[0].save_copy);
            assert!(saved(&pair).contains(&("agents/alpha/s/late.txt".into(), "late".into())));
            assert_eq!(seen(&pair, "alpha", "s"), keeps.then(|| "v2".to_string()));
            assert!(!pair.agent("replica", "alpha").join("s/late.txt").exists());
        }
    }

    #[test]
    fn ignored_files_of_an_agent_copy_are_saved() {
        // The copy holds the received files, or already the incoming ones.
        for (disk, incoming, leaves) in [
            ("v1", "v1", false),
            ("v1", "v2", false),
            ("v2", "v2", false),
            ("v1", "v1", true),
        ] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["alpha"]);
            edit_copy(&pair, "alpha", "s", ".env", "secret");
            edit_copy(&pair, "alpha", "s", "SKILL.md", disk);
            edit(&pair, "source", "s", "SKILL.md", incoming);
            if leaves {
                take(&pair, "source", &id, "alpha");
            }
            sync(&pair);
            let left = (!leaves).then(|| incoming.to_string());
            assert_eq!(seen(&pair, "alpha", "s"), left);
            let kept = pair.agent("replica", "alpha").join("s/.env").exists();
            let copy = saved(&pair).contains(&("agents/alpha/s/.env".into(), "secret".into()));
            assert!(kept || copy, "{disk} {incoming} {leaves}");
        }
    }

    #[test]
    fn a_folder_put_in_place_of_a_link_stays() {
        for after_plan in [false, true] {
            let pair = Pair::new();
            let id = given(&pair, "symlink", &["alpha"]);
            let place = pair.agent("replica", "alpha").join("s");
            sync_engine::remove_classified_target(&place, TargetState::LinkToSource).unwrap();
            if after_plan {
                edit(&pair, "source", "s", "SKILL.md", "v2");
            } else {
                write(&place, "SKILL.md", "mine");
                take(&pair, "source", &id, "alpha");
            }
            let package = pair.package();
            let made = place.clone();
            let hooked = hook(move |at| {
                if at == "record" {
                    write(&made, "SKILL.md", "mine")
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(report.failed.len(), usize::from(after_plan));
            assert_eq!(tree(&place), owned(&[("SKILL.md", "mine")]));
            assert_eq!(saved(&pair), []);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_folder_linked_to_the_library_deletes_no_skill() {
        for after_plan in [false, true] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["alpha"]);
            if after_plan {
                edit(&pair, "source", "s", "SKILL.md", "v2");
            } else {
                take(&pair, "source", &id, "alpha");
            }
            let package = pair.package();
            let (agent, library) = (pair.agent("replica", "alpha"), pair.library("replica"));
            let link = move || {
                fs::remove_dir_all(&agent).unwrap();
                std::os::unix::fs::symlink(&library, &agent).unwrap();
            };
            if !after_plan {
                link();
            }
            let hooked = hook(move |at| {
                if after_plan && at == "record" {
                    link()
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(report.failed.len(), usize::from(after_plan));
            let body = if after_plan { "v2" } else { "v1" };
            assert_eq!(files(&pair, "s"), owned(&[("SKILL.md", body), V1[1]]));
            assert!(!pair.library("replica").join("s").is_symlink());
            assert_eq!(saved(&pair), []);
        }
    }

    #[test]
    fn a_link_put_in_place_of_a_copy_is_saved_as_a_link() {
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        let mine = base(&pair).join("mine");
        write(&mine, "SKILL.md", "mine");
        let place = pair.agent("replica", "alpha").join("s");
        fs::remove_dir_all(&place).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&mine, &place).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&mine, &place).unwrap();
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let report = sync(&pair);
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
        let copy = PathBuf::from(report.saved_to.unwrap()).join("agents/alpha/s");
        assert_eq!(fs::read_link(copy).unwrap(), mine);
        assert_eq!(tree(&mine), owned(&[("SKILL.md", "mine")]));
    }

    #[test]
    fn the_preview_says_whether_a_link_or_a_file_is_saved() {
        for (mode, there, keeps) in MODES.into_iter().flat_map(|mode| {
            ["link", "library link", "file"]
                .into_iter()
                .flat_map(move |there| [true, false].map(|keeps| (mode, there, keeps)))
        }) {
            let at = format!("{mode}, {there}, keeps: {keeps}");
            let pair = Pair::new();
            let id = given(&pair, mode, &["alpha"]);
            let place = pair.agent("replica", "alpha").join("s");
            sync_engine::remove_target(&place).unwrap();
            let to = match there {
                "link" => base(&pair).join("mine"),
                _ => pair.library("replica").join("gone"),
            };
            if there == "file" {
                fs::write(&place, "mine").unwrap();
            } else {
                #[cfg(unix)]
                std::os::unix::fs::symlink(&to, &place).unwrap();
                #[cfg(windows)]
                std::os::windows::fs::symlink_dir(&to, &place).unwrap();
            }
            if !keeps {
                take(&pair, "source", &id, "alpha");
            }
            // A removal leaves what is not of the kind that its row says.
            let saves = match there {
                "link" => keeps || mode == "symlink",
                "file" => keeps,
                _ => false,
            };
            let action = match keeps {
                true => AgentAction::Deploy,
                false => AgentAction::Remove,
            };
            let package = pair.package();
            for dry_run in [true, false] {
                let report = run(&pair, &package, &ReplaceChoice::default(), dry_run);
                assert_eq!(messages(&report), [""; 0], "{at}");
                assert_eq!(
                    outcomes(&report),
                    [("alpha", action.clone(), saves)],
                    "{at}"
                );
                assert_eq!(report.saved_to.is_some(), saves && !dry_run, "{at}");
            }
        }
    }

    #[test]
    fn removing_one_of_two_agents_that_share_a_folder_keeps_the_files() {
        for mode in MODES {
            for gone in ["alpha", "beta"] {
                let pair = Pair::new();
                pair.share_agent_folder();
                let id = given(&pair, mode, &["alpha", "beta"]);
                let both = [target(&id, "alpha", mode), target(&id, "beta", mode)];
                assert_eq!(targets(&pair), both);

                take(&pair, "source", &id, gone);
                sync(&pair);
                let kept = if gone == "alpha" { "beta" } else { "alpha" };
                assert_eq!(targets(&pair), [target(&id, kept, mode)]);
                assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1", "{mode} {gone}");

                edit(&pair, "source", "s", "SKILL.md", "v2");
                sync(&pair);
                assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2", "{mode} {gone}");

                take(&pair, "source", &id, kept);
                sync(&pair);
                assert_eq!(names(&pair, "alpha"), [""; 0]);
                assert_eq!(targets(&pair), []);
                assert_eq!(saved(&pair), []);
            }
        }
    }

    #[test]
    fn agents_that_share_a_folder_get_an_update_and_one_saved_copy() {
        for mode in MODES {
            let pair = Pair::new();
            pair.share_agent_folder();
            let id = given(&pair, mode, &["alpha", "beta"]);
            if mode == "copy" {
                edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
            }
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
            let both = [target(&id, "alpha", mode), target(&id, "beta", mode)];
            assert_eq!(targets(&pair), both);
            let copies = saved(&pair);
            let copies = copies.iter().filter(|(_, body)| body == "mine").count();
            assert_eq!(copies, usize::from(mode == "copy"));
            assert!(sync(&pair).plan.agents.is_empty());
        }
    }

    #[test]
    fn the_replica_keeps_its_own_link_or_copy_setting() {
        for (ours, theirs) in [("copy", "symlink"), ("symlink", "copy")] {
            let pair = Pair::new();
            pair.on("source", |store| {
                store.set_setting("sync_mode", theirs).unwrap()
            });
            let id = given(&pair, ours, &["alpha"]);
            assert_eq!(targets(&pair), [target(&id, "alpha", ours)]);
            let place = pair.agent("replica", "alpha").join("s");
            assert_eq!(place.is_symlink(), ours == "symlink");
            pair.on("replica", |store| {
                assert_eq!(store.get_setting("sync_mode").unwrap().unwrap(), ours);
            });
        }
    }

    #[test]
    fn a_renamed_or_deleted_skill_leaves_no_agent_folder_behind() {
        for mode in MODES {
            for to in ["t", "cat/s"] {
                let pair = Pair::new();
                pair.skill("source", "other", &[("SKILL.md", "o")]);
                let id = given(&pair, mode, &["alpha"]);
                move_skill(&pair, "source", &id, to);
                give(&pair, "source", &id, "alpha");
                sync(&pair);
                let name = names(&pair, "alpha");
                assert_eq!(name.len(), 1, "{mode} {to}: {name:?}");
                assert_eq!(seen(&pair, "alpha", &name[0]).unwrap(), "v1", "{mode} {to}");
                assert_eq!(targets(&pair), [target(&id, "alpha", mode)]);

                remove_on_source(&pair, &id);
                sync(&pair);
                assert_eq!(names(&pair, "alpha"), [""; 0], "{mode} {to}");
                assert_eq!(targets(&pair), []);
                assert_eq!(saved(&pair), [], "{mode} {to}");
            }
        }
    }

    #[test]
    fn an_edited_copy_of_a_renamed_or_deleted_skill_is_saved() {
        for deleted in [true, false] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = given(&pair, "copy", &["alpha"]);
            edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
            match deleted {
                true => remove_on_source(&pair, &id),
                false => move_skill(&pair, "source", &id, "t"),
            }
            sync(&pair);
            assert!(!names(&pair, "alpha").contains(&"s".to_string()));
            assert!(saved(&pair).contains(&("agents/alpha/s/SKILL.md".into(), "mine".into())));
        }
    }

    fn forget(pair: &Pair, id: &str, agent: &str) {
        pair.on("replica", |store| store.delete_target(id, agent).unwrap());
    }

    #[test]
    fn a_copy_whose_record_was_lost_is_taken_back() {
        for (disk, incoming) in [("v1", "v2"), ("v2", "v2"), ("v1", "v1")] {
            for mode in MODES {
                let pair = Pair::new();
                let id = given(&pair, "copy", &["alpha"]);
                setting(&pair, "sync_mode", mode);
                forget(&pair, &id, "alpha");
                edit_copy(&pair, "alpha", "s", "SKILL.md", disk);
                edit(&pair, "source", "s", "SKILL.md", incoming);
                let report = sync(&pair);
                assert_eq!(outcomes(&report), [("alpha", AgentAction::Deploy, false)]);
                assert_eq!(seen(&pair, "alpha", "s").unwrap(), incoming);
                assert_eq!(targets(&pair), [target(&id, "alpha", mode)]);
                assert_eq!(saved(&pair), []);
                assert!(sync(&pair).plan.agents.is_empty());
            }
        }
    }

    #[test]
    fn an_edited_copy_whose_record_was_lost_is_left_alone() {
        for (file, body) in [("SKILL.md", "mine"), (".env", "secret")] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["alpha"]);
            forget(&pair, &id, "alpha");
            edit_copy(&pair, "alpha", "s", file, body);
            let place = pair.agent("replica", "alpha");
            let before = tree(&place);
            let report = sync(&pair);
            assert_eq!(outcomes(&report), [("alpha", AgentAction::Blocked, false)]);
            assert_eq!(tree(&place), before);
            assert_eq!(targets(&pair), []);
        }
    }

    #[test]
    fn a_link_whose_record_was_lost_is_taken_back() {
        let pair = Pair::new();
        let id = given(&pair, "symlink", &["alpha"]);
        forget(&pair, &id, "alpha");
        sync(&pair);
        assert_eq!(targets(&pair), [target(&id, "alpha", "symlink")]);
    }

    #[test]
    fn a_replaced_local_skill_loses_its_deployments() {
        for mode in MODES {
            let pair = Pair::new();
            setting(&pair, "sync_mode", mode);
            // Received at "old", then sent to a path where a local skill is.
            let id = pair.skill("source", "old", V1);
            sync(&pair);
            let local = pair.skill("replica", "s", &[("SKILL.md", "local")]);
            give(&pair, "replica", &local, "alpha");
            give(&pair, "replica", &local, "beta");
            if mode == "copy" {
                edit_copy(&pair, "beta", "s", "SKILL.md", "mine");
            }
            move_skill(&pair, "source", &id, "s");
            give(&pair, "source", &id, "alpha");
            let preview = run(&pair, &pair.package(), &all(), true);
            let report = sync_with(&pair, &all());
            for report in [preview, report] {
                let agents = report.plan.agents.iter();
                let mut steps: Vec<_> = agents
                    .map(|a| (&*a.skill, &*a.agent, a.action.clone(), a.save_copy))
                    .collect();
                steps.sort_by_key(|step| (step.0, step.1));
                let expected = [
                    ("old", "alpha", AgentAction::Deploy, false),
                    ("s", "alpha", AgentAction::Remove, false),
                    ("s", "beta", AgentAction::Remove, mode == "copy"),
                ];
                assert_eq!(steps, expected, "{mode}");
            }
            assert_eq!(targets(&pair), [target(&id, "alpha", mode)], "{mode}");
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
            assert_eq!(names(&pair, "beta"), [""; 0], "{mode}");
            let copy = ("agents/beta/s/SKILL.md".to_string(), "mine".to_string());
            assert_eq!(saved(&pair).contains(&copy), mode == "copy");
        }
    }

    #[test]
    fn an_adopted_or_replaced_skill_keeps_only_the_agents_of_the_source() {
        for mode in MODES {
            for body in ["v1", "local"] {
                let pair = Pair::new();
                setting(&pair, "sync_mode", mode);
                let id = pair.skill("source", "s", V1);
                give(&pair, "source", &id, "alpha");
                let local = pair.skill("replica", "s", &[("SKILL.md", body), V1[1]]);
                give(&pair, "replica", &local, "beta");
                sync_with(&pair, &all());
                assert_eq!(names(&pair, "beta"), [""; 0], "{mode} {body}");
                assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
                let found = targets(&pair);
                assert_eq!(found.len(), 1);
                assert_eq!((&*found[0].1, &*found[0].2), ("alpha", mode));
            }
        }
    }

    #[test]
    fn a_skill_that_fails_or_conflicts_keeps_its_agents() {
        for mode in MODES {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = given(&pair, mode, &["alpha", "beta"]);
            take(&pair, "source", &id, "beta");
            move_skill(&pair, "source", &id, "t");
            edit(&pair, "source", "t", "SKILL.md", "v2");
            let package = pair.package();
            // Without the built folder, the swap fails halfway.
            let new = pair.library("replica").join(".replica-work/new");
            let hooked = hook(move |at| {
                if at == "first rename" {
                    fs::remove_dir_all(&new).unwrap()
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(report.failed.len(), 1, "{:?}", messages(&report));
            let both = [target(&id, "alpha", mode), target(&id, "beta", mode)];
            assert_eq!(targets(&pair), both, "{mode}");
            for agent in ["alpha", "beta"] {
                assert_eq!(names(&pair, agent), ["s"], "{mode}");
                assert_eq!(seen(&pair, agent, "s").unwrap(), "v1", "{mode}");
            }
        }

        let pair = Pair::new();
        let id = pair.skill("source", "s", V1);
        give(&pair, "source", &id, "alpha");
        let local = pair.skill("replica", "s", &[("SKILL.md", "local")]);
        give(&pair, "replica", &local, "beta");
        let report = sync(&pair);
        assert_eq!(actions(&report), [Action::Conflict]);
        assert_eq!(names(&pair, "alpha"), [""; 0]);
        assert_eq!(seen(&pair, "beta", "s").unwrap(), "local");
    }

    #[test]
    fn a_failing_agent_is_named_and_tried_again() {
        for point in ["record", "target row added"] {
            let pair = Pair::new();
            let id = pair.skill("source", "s", V1);
            give(&pair, "source", &id, "alpha");
            give(&pair, "source", &id, "beta");
            let package = pair.package();
            // A file where the agent folder should be.
            let place = pair.agent("replica", "alpha");
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            let made = place.clone();
            let hooked = hook(move |at| {
                if at == point {
                    let _ = fs::remove_dir(&made);
                    fs::write(&made, "x").unwrap()
                }
            });
            let report = run(&pair, &package, &all(), false);
            drop(hooked);
            assert_eq!(report.failed.len(), 1, "{point}");
            assert_eq!(report.failed[0].name, "s");
            assert!(report.failed[0].message.starts_with("alpha: "));
            assert_eq!(files(&pair, "s"), owned(V1));
            assert_eq!(targets(&pair).len(), 1, "{point}");
            assert_eq!(seen(&pair, "beta", "s").unwrap(), "v1");

            fs::remove_file(&place).unwrap();
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
            assert_eq!(targets(&pair).len(), 2);
        }
    }

    #[test]
    fn an_agent_copy_that_holds_no_edit_of_its_own_is_not_saved() {
        // The library is edited here, and saved. The copy has its files, or
        // still the received ones.
        for body in ["mine", "v1"] {
            let pair = Pair::new();
            given(&pair, "copy", &["alpha"]);
            edit(&pair, "replica", "s", "SKILL.md", "mine");
            edit_copy(&pair, "alpha", "s", "SKILL.md", body);
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
            let copies = saved(&pair);
            assert!(copies.contains(&("skills/s/SKILL.md".into(), "mine".into())));
            assert!(copies.iter().all(|(name, _)| name.starts_with("skills/")));
        }
    }

    #[test]
    fn a_change_of_agents_alone_counts_as_an_apply() {
        let pair = Pair::new();
        let id = given(&pair, "symlink", &["alpha"]);
        let applied = || {
            let state = fs::read_to_string(base(&pair).join("replica/state.json")).unwrap();
            let state: serde_json::Value = serde_json::from_str(&state).unwrap();
            state["last_applied_at"].clone()
        };
        let before = applied();
        assert!(before.is_number(), "{before}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        take(&pair, "source", &id, "alpha");
        sync(&pair);
        assert_ne!(applied(), before);
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_that_cannot_lose_a_skill_is_named_and_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        for deleted in [false, true] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = given(&pair, "copy", &["alpha"]);
            match deleted {
                true => remove_on_source(&pair, &id),
                false => take(&pair, "source", &id, "alpha"),
            }
            let package = pair.package();
            let place = pair.agent("replica", "alpha");
            let allow = |mode| {
                fs::set_permissions(&place, fs::Permissions::from_mode(mode)).unwrap();
                fs::set_permissions(place.join("s"), fs::Permissions::from_mode(mode)).unwrap();
            };
            allow(0o555);
            let report = run(&pair, &package, &all(), false);
            allow(0o755);
            assert_eq!(report.failed.len(), 1, "{:?}", messages(&report));
            assert_eq!(report.failed[0].name, "s");
            assert!(report.failed[0].message.starts_with("alpha: "));
            assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
            assert!(row_paths(&pair).contains(&"s".to_string()));

            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(names(&pair, "alpha"), [""; 0]);
            assert_eq!(targets(&pair), []);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_moved_skill_whose_agent_folder_is_stuck_is_named_and_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let pair = Pair::new();
        let id = given(&pair, "copy", &["alpha"]);
        move_skill(&pair, "source", &id, "cat/s");
        give(&pair, "source", &id, "alpha");
        edit(&pair, "source", "cat/s", "SKILL.md", "v2");
        let package = pair.package();
        let place = pair.agent("replica", "alpha");
        let allow = |mode| {
            fs::set_permissions(&place, fs::Permissions::from_mode(mode)).unwrap();
            fs::set_permissions(place.join("s"), fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0o555);
        let report = run(&pair, &package, &all(), false);
        allow(0o755);
        assert_eq!(report.failed.len(), 1, "{:?}", messages(&report));
        assert!(report.failed[0].message.starts_with("alpha: "));
        assert_eq!(row_paths(&pair), ["cat/s"]);
        assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
    }

    #[test]
    fn a_second_apply_and_a_dry_run_leave_the_agents_alone() {
        for mode in MODES {
            let pair = Pair::new();
            let id = given(&pair, mode, &["alpha", "beta"]);
            let everything = || {
                let agents = pair.agent("replica", "alpha");
                let agents = agents.parent().unwrap().to_path_buf();
                let entries = walkdir::WalkDir::new(agents).sort_by_file_name();
                let entries: Vec<_> = entries
                    .into_iter()
                    .flatten()
                    .map(|e| {
                        // Windows can list a folder with an older time than it has.
                        let metadata = fs::symlink_metadata(e.path()).unwrap();
                        (e.into_path(), metadata.modified().unwrap())
                    })
                    .collect();
                let rows = pair.on("replica", |store| {
                    serde_json::to_value(store.get_all_targets().unwrap()).unwrap()
                });
                (entries, rows, tree(&base(&pair)))
            };
            let before = everything();
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(sync(&pair).plan.agents.is_empty());
            assert_eq!(everything(), before, "{mode}");

            take(&pair, "source", &id, "beta");
            move_skill(&pair, "source", &id, "t");
            let report = run(&pair, &pair.package(), &all(), true);
            assert!(!report.plan.agents.is_empty());
            assert_eq!(everything(), before, "{mode}");
        }
    }

    /// Stops an apply at everything it reaches, one at a time, then restarts,
    /// applies again and checks.
    fn stopped_anywhere(setup: impl Fn(&Pair), check: impl Fn(&Pair, &str)) -> Vec<String> {
        let counted = |pair: &Pair, package: &Path, stop: Option<usize>| {
            let points = Rc::new(RefCell::new(Vec::new()));
            let seen = points.clone();
            let _hooked = hook(move |at| {
                seen.borrow_mut().push(at.to_string());
                if Some(seen.borrow().len()) == stop {
                    panic!("stopped at {at}")
                }
            });
            let done = catch_unwind(AssertUnwindSafe(|| run(pair, package, &all(), false)));
            assert_eq!(done.is_err(), stop.is_some());
            let points = points.borrow().clone();
            points
        };
        let fresh = || {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            setup(&pair);
            let package = pair.package();
            (pair, package)
        };
        let points = {
            let (pair, package) = fresh();
            let points = counted(&pair, &package, None);
            check(&pair, "no stop");
            points
        };
        for stop in 1..=points.len() {
            let (pair, package) = fresh();
            counted(&pair, &package, Some(stop));
            let point = format!("{stop}: {}", points[stop - 1]);
            let report = run(&pair, &package, &all(), false);
            assert_eq!(messages(&report), [""; 0], "{point}");
            check(&pair, &point);
            let copies = saved(&pair);
            let again = run(&pair, &package, &all(), false);
            let blocked = |step: &(&str, AgentAction, bool)| step.1 == AgentAction::Blocked;
            assert!(outcomes(&again).iter().all(blocked), "{point}");
            assert_eq!(saved(&pair), copies, "{point}");
        }
        points
    }

    #[test]
    fn an_update_stopped_anywhere_reaches_its_agents_on_the_next_run() {
        for mode in MODES {
            let points = stopped_anywhere(
                |pair| {
                    let id = given(pair, mode, &["beta"]);
                    if mode == "copy" {
                        edit_copy(pair, "beta", "s", "SKILL.md", "mine");
                    }
                    take(pair, "source", &id, "beta");
                    give(pair, "source", &id, "alpha");
                    edit(pair, "source", "s", "SKILL.md", "v2");
                },
                |pair, point| {
                    assert_eq!(names(pair, "beta"), [""; 0], "{mode} {point}");
                    assert_eq!(seen(pair, "alpha", "s").unwrap(), "v2", "{mode} {point}");
                    let copy = ("agents/beta/s/SKILL.md".to_string(), "mine".to_string());
                    assert_eq!(saved(pair).contains(&copy), mode == "copy", "{point}");
                },
            );
            for point in ["agent folder removed", "target row removed"] {
                assert!(points.contains(&point.to_string()));
            }
            for point in ["target row added", "deployed"] {
                assert!(points.contains(&point.to_string()));
            }
            assert_eq!(
                points.contains(&"agent copy saved".to_string()),
                mode == "copy"
            );
        }
    }

    #[test]
    fn an_edited_copy_replaced_by_a_stopped_apply_is_saved() {
        stopped_anywhere(
            |pair| {
                given(pair, "copy", &["alpha"]);
                edit_copy(pair, "alpha", "s", "SKILL.md", "mine");
                edit(pair, "source", "s", "SKILL.md", "v2");
            },
            |pair, point| {
                let seen = seen(pair, "alpha", "s").unwrap();
                let copy = ("agents/alpha/s/SKILL.md".to_string(), "mine".to_string());
                assert_eq!(seen, "v2", "{point}");
                assert!(saved(pair).contains(&copy), "{point}");
            },
        );
    }

    #[test]
    fn a_move_or_delete_stopped_anywhere_leaves_no_agent_folder_behind() {
        for mode in MODES {
            for to in [Some("t"), Some("cat/s"), None] {
                stopped_anywhere(
                    |pair| {
                        let id = given(pair, mode, &["alpha", "beta"]);
                        take(pair, "source", &id, "beta");
                        match to {
                            Some(to) => {
                                move_skill(pair, "source", &id, to);
                                give(pair, "source", &id, "alpha");
                            }
                            None => remove_on_source(pair, &id),
                        }
                    },
                    |pair, point| {
                        let at = format!("{mode} {to:?} {point}");
                        assert_eq!(names(pair, "beta"), [""; 0], "{at}");
                        let left = names(pair, "alpha");
                        assert_eq!(left.len(), usize::from(to.is_some()), "{at}: {left:?}");
                        for name in left {
                            assert_eq!(seen(pair, "alpha", &name).unwrap(), "v1", "{at}");
                        }
                        assert_eq!(targets(pair).len(), usize::from(to.is_some()), "{at}");
                    },
                );
            }
        }
    }

    #[test]
    fn a_replace_stopped_anywhere_leaves_no_agent_folder_behind() {
        for mode in MODES {
            stopped_anywhere(
                |pair| {
                    setting(pair, "sync_mode", mode);
                    let id = pair.skill("source", "old", V1);
                    sync(pair);
                    let local = pair.skill("replica", "s", &[("SKILL.md", "local")]);
                    give(pair, "replica", &local, "alpha");
                    give(pair, "replica", &local, "beta");
                    move_skill(pair, "source", &id, "s");
                    give(pair, "source", &id, "alpha");
                },
                |pair, point| {
                    assert_eq!(names(pair, "beta"), [""; 0], "{mode} {point}");
                    assert_eq!(seen(pair, "alpha", "s").unwrap(), "v1", "{mode} {point}");
                    assert_eq!(targets(pair).len(), 1, "{mode} {point}");
                },
            );
        }
    }

    #[test]
    fn a_copy_a_stop_left_half_written_is_finished() {
        let pair = Pair::new();
        setting(&pair, "sync_mode", "copy");
        let id = pair.skill("source", "s", V1);
        give(&pair, "source", &id, "alpha");
        let package = pair.package();
        stop_at(&pair, &package, "target row added");
        edit_copy(&pair, "alpha", "s", ".gitignore", ".env\n");
        assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
        assert_eq!(tree(&pair.agent("replica", "alpha").join("s")), owned(V1));
        assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
    }

    /// Makes the replica's agent folder read-only, or writable again.
    #[cfg(unix)]
    fn writable(pair: &Pair, agent: &str, yes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::Permissions::from_mode(if yes { 0o755 } else { 0o555 });
        fs::set_permissions(pair.agent("replica", agent), mode).unwrap();
    }

    /// Applies `package`, expecting that only alpha fails.
    #[cfg(unix)]
    fn alpha_fails(pair: &Pair, package: &Path, at: &str) {
        let report = run(pair, package, &all(), false);
        let messages = messages(&report);
        assert_eq!(messages.len(), 1, "{at}: {messages:?}");
        assert!(messages[0].starts_with("s: alpha: "), "{at}: {messages:?}");
        assert!(!pair.library("replica").join(".replica-work").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_cannot_be_made_leaves_the_agent_the_one_it_has() {
        for to in ["s", "t", "cat/s"] {
            for edited in [false, true] {
                let at = format!("{to} {edited}");
                let pair = Pair::new();
                let id = given(&pair, "copy", &["alpha"]);
                if edited {
                    edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
                }
                // No copy can be made of an ignored link to a folder.
                let link = pair.library("replica").join("s/.env");
                std::os::unix::fs::symlink(base(&pair), &link).unwrap();
                if to != "s" {
                    move_skill(&pair, "source", &id, to);
                    give(&pair, "source", &id, "alpha");
                }
                edit(&pair, "source", to, "SKILL.md", "v2");
                let package = pair.package();
                let before = tree(&pair.agent("replica", "alpha"));
                if to == "s" {
                    stop_at(&pair, &package, "agent folder set aside");
                }
                for _ in 0..3 {
                    alpha_fails(&pair, &package, &at);
                    assert_eq!(tree(&pair.agent("replica", "alpha")), before, "{at}");
                    assert_eq!(targets(&pair).len(), 1, "{at}");
                    assert_eq!(saved(&pair), [], "{at}");
                }

                fs::remove_file(pair.library("replica").join(to).join(".env")).unwrap();
                assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
                let name = to.rsplit('/').next().unwrap();
                assert_eq!(names(&pair, "alpha"), [name], "{at}");
                assert_eq!(seen(&pair, "alpha", name).unwrap(), "v2", "{at}");
                assert_eq!(targets(&pair), [target(&id, "alpha", "copy")], "{at}");
                let copy = ("agents/alpha/s/SKILL.md".to_string(), "mine".to_string());
                assert_eq!(saved(&pair).contains(&copy), edited, "{at}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_agent_folder_on_another_disk_is_replaced_or_put_back() {
        let disk = tempfile::tempdir_in("/dev/shm").unwrap();
        let pair = Pair::new();
        let id = given(&pair, "copy", &["alpha"]);
        let agent = pair.agent("replica", "alpha");
        copy_tree(&agent, &disk.path().join("alpha")).unwrap();
        fs::remove_dir_all(&agent).unwrap();
        std::os::unix::fs::symlink(disk.path().join("alpha"), &agent).unwrap();
        edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        let link = pair.library("replica").join("s/.env");
        std::os::unix::fs::symlink(base(&pair), &link).unwrap();
        let before = tree(&disk.path().join("alpha"));
        alpha_fails(&pair, &package, "other disk");
        assert_eq!(tree(&disk.path().join("alpha")), before);
        assert_eq!(saved(&pair), []);

        fs::remove_file(&link).unwrap();
        assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
        assert_eq!(names(&pair, "alpha"), ["s"]);
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
        assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
        let copy = ("agents/alpha/s/SKILL.md".to_string(), "mine".to_string());
        assert!(saved(&pair).contains(&copy));
    }

    /// Lets `faults` happen until the result is dropped. A folder that cannot
    /// be removed has lost its SKILL.md by then.
    fn faults(pair: &Pair, faults: &[&'static str]) -> (Hooked, Faulty) {
        let file = pair.agent("replica", "alpha").join("s/SKILL.md");
        let stuck = faults.contains(&"remove");
        FAULTS.with(|now| *now.borrow_mut() = faults.to_vec());
        let hooked = hook(move |at| {
            if stuck && at == "copied to another disk" {
                let _ = fs::remove_file(&file);
            }
        });
        (hooked, Faulty)
    }

    struct Faulty;

    impl Drop for Faulty {
        fn drop(&mut self) {
            FAULTS.with(|now| now.borrow_mut().clear());
        }
    }

    #[test]
    fn a_stuck_agent_folder_on_another_disk_fails_alone() {
        for (lost, edited) in [(false, false), (false, true), (true, false), (true, true)] {
            let at = format!("lost: {lost}, edited: {edited}");
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = given(&pair, "copy", &["alpha"]);
            if edited {
                edit_copy(&pair, "alpha", "s", "SKILL.md", "mine");
            }
            edit(&pair, "source", "s", "SKILL.md", "v2");
            let package = pair.package();
            let place = pair.agent("replica", "alpha");
            let before = tree(&place);
            let mut kinds = vec!["other disk", "remove"];
            kinds.extend(lost.then_some("put back"));
            let faulty = faults(&pair, &kinds);
            for round in 0..3 {
                edit(&pair, "source", "other", "SKILL.md", &format!("o{round}"));
                let report = run(&pair, &pair.package(), &all(), false);
                let messages = messages(&report);
                assert_eq!(messages.len(), 1, "{at}: {messages:?}");
                let stuck = format!("s: alpha: cannot remove {}", place.join("s").display());
                assert!(messages[0].starts_with(&stuck), "{at}: {messages:?}");
                assert_eq!(files(&pair, "other")[0].1, format!("o{round}"), "{at}");
                assert!(!pair.library("replica").join(".replica-work").exists());
                if !lost {
                    assert_eq!(tree(&place), before, "{at}");
                    assert_eq!(saved(&pair), [], "{at}");
                } else if round == 0 {
                    let copy = report.saved_to.unwrap();
                    let copy = copy.join("agents").join("alpha").join("s");
                    assert!(messages[0].contains(&copy.display().to_string()), "{at}");
                    assert_eq!(tree(&copy), tree_of(&before, "s/"), "{at}");
                }
            }
            drop(faulty);
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2", "{at}");
            assert_eq!(targets(&pair), [target(&id, "alpha", "copy")], "{at}");
            let copy = ("agents/alpha/s/SKILL.md".to_string(), "mine".to_string());
            assert_eq!(saved(&pair).contains(&copy), edited, "{at}");
        }
    }

    /// The files of `tree` below `folder`.
    fn tree_of(tree: &[(String, String)], folder: &str) -> Vec<(String, String)> {
        let below = tree.iter();
        below
            .filter_map(|(name, body)| Some((name.strip_prefix(folder)?.to_string(), body.clone())))
            .collect()
    }

    #[test]
    fn a_stopped_apply_that_cannot_put_a_copy_back_goes_on() {
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        stop_at(&pair, &package, "agent folder set aside");
        let _faulty = faults(&pair, &["other disk", "put back"]);
        let report = run(&pair, &package, &all(), false);
        let place = pair.agent("replica", "alpha").join("s");
        let copy = report.saved_to.as_ref().unwrap();
        let copy = copy.join("agents").join("alpha").join("s");
        assert_eq!(tree(&copy), owned(V1));
        let messages = messages(&report);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].starts_with("s: alpha: "), "{messages:?}");
        for path in [&place, &copy] {
            assert!(messages[0].contains(&path.display().to_string()));
        }
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
        assert!(sync(&pair).plan.agents.is_empty());
    }

    #[test]
    fn leaving_finishes_a_stopped_apply_first() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        stop_at(&pair, &pair.package(), "first rename");
        pair.on("replica", |store| {
            assert!(state::leave(store).unwrap().is_none());
            assert!(!work_dir().exists());
            assert_eq!(tree(&central_repo::skills_dir().join("s")), owned(V1));
            // The row that the launch dropped, or the next metadata write would
            // forget the skill.
            assert_eq!(store.get_all_skills().unwrap().len(), 1);
            assert!(!state::is_replica());
        });
    }

    #[test]
    fn a_write_after_a_stopped_apply_forgets_no_skill() {
        for to in ["s", "t"] {
            for point in ["first rename", "second rename"] {
                for leaves in [true, false] {
                    let pair = Pair::new();
                    let id = pair.skill("source", "s", V1);
                    sync(&pair);
                    preset(&pair, "replica", "own", "own", &[&id]);
                    if to != "s" {
                        move_skill(&pair, "source", &id, to);
                    }
                    edit(&pair, "source", to, "SKILL.md", "v2");
                    let package = pair.package();
                    stop_at(&pair, &package, point);
                    pair.on("replica", |store| {
                        sync_metadata::write_all_from_db(store).unwrap()
                    });
                    if leaves {
                        pair.on("replica", |store| {
                            assert!(state::leave(store).unwrap().is_none())
                        });
                    } else {
                        run(&pair, &package, &all(), false);
                    }
                    assert_eq!(row_paths(&pair).len(), 1, "{to} {point} {leaves}");
                    let own = presets(&pair).into_iter().find(|p| p.0 == "own");
                    assert_eq!(own.unwrap().2, [id], "{to} {point} {leaves}");
                }
            }
        }
    }

    #[test]
    fn leaving_returns_the_agent_copy_it_cannot_put_back() {
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        stop_at(&pair, &pair.package(), "agent folder set aside");
        let _faulty = faults(&pair, &["other disk", "put back"]);
        pair.on("replica", |store| {
            let lost = state::leave(store).unwrap().unwrap();
            assert_eq!(lost.name, "s");
            assert!(lost.message.contains("cannot put back"), "{}", lost.message);
            assert!(!state::is_replica());
        });
        let found = saved(&pair);
        assert!(
            found.contains(&("agents/alpha/s/SKILL.md".into(), "v1".into())),
            "{found:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_leave_that_fails_still_names_the_agent_copy_it_cannot_put_back() {
        use std::os::unix::fs::PermissionsExt;
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        stop_at(&pair, &pair.package(), "agent folder set aside");
        let _faulty = faults(&pair, &["other disk", "put back"]);
        pair.on("replica", |store| {
            let records = state::dir().join("skills");
            let mode =
                |mode| fs::set_permissions(&records, fs::Permissions::from_mode(mode)).unwrap();
            mode(0o555);
            // Root removes it anyway.
            let root = fs::File::create(records.join("probe")).is_ok();
            let left = state::leave(store);
            if records.exists() {
                mode(0o755);
            }
            if root {
                return;
            }
            let err = format!("{:#}", left.err().unwrap());
            assert!(err.contains("cannot remove"), "{err}");
            assert!(err.contains("cannot put back"), "{err}");
        });
    }

    #[test]
    fn a_plan_that_fails_still_names_the_agent_copy_it_cannot_put_back() {
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        stop_at(&pair, &package, "agent folder set aside");
        let _faulty = faults(&pair, &["other disk", "put back"]);
        let typo = ReplaceChoice {
            all: false,
            names: vec!["typo".into()],
        };
        let err = pair.on("replica", |store| {
            apply(store, &package, &typo, false).err().unwrap()
        });
        let err = format!("{err:#}");
        assert!(err.contains("typo"), "{err}");
        assert!(
            err.contains("s: ") && err.contains("cannot put back"),
            "{err}"
        );
    }

    /// A received skill "s" in the user's own preset, renamed to "t" there.
    fn renamed_in_own_preset(pair: &Pair, mode: &str) -> String {
        let id = given(pair, mode, &["alpha"]);
        preset(pair, "replica", "own", "own", &[&id]);
        move_skill(pair, "source", &id, "t");
        give(pair, "source", &id, "alpha");
        id
    }

    #[test]
    fn a_rename_that_fails_before_its_row_keeps_the_presets() {
        for mode in MODES {
            let pair = Pair::new();
            let id = renamed_in_own_preset(&pair, mode);
            let package = pair.package();
            let faulty = faults(&pair, &["skill rows"]);
            let report = run(&pair, &package, &all(), false);
            drop(faulty);
            let messages = messages(&report);
            assert_eq!(messages.len(), 1, "{mode}: {messages:?}");
            // Each of these is a launch.
            let own = [("own".into(), "own".into(), vec![id.clone()])];
            assert_eq!(presets(&pair), own, "{mode}");
            assert_eq!(rows(&pair), [("t".to_string(), id.clone())], "{mode}");
            assert_eq!(targets(&pair), [target(&id, "alpha", mode)], "{mode}");

            sync(&pair);
            assert_eq!(presets(&pair), own, "{mode}");
            assert_eq!(row_paths(&pair), ["t"], "{mode}");
            assert_eq!(names(&pair, "alpha"), ["t"], "{mode}");
            assert_eq!(targets(&pair), [target(&id, "alpha", mode)], "{mode}");
            assert_eq!(actions(&sync(&pair))[0], Action::Unchanged, "{mode}");
        }
    }

    #[test]
    fn metadata_that_cannot_be_read_back_stops_the_apply_and_names_the_skill() {
        let pair = Pair::new();
        let id = renamed_in_own_preset(&pair, "copy");
        let package = pair.package();
        let metadata = pair.on("replica", |_| sync_metadata::metadata_dir());
        let broken = metadata.join("skills/broken.json");
        let faulty = faults(&pair, &["skill rows"]);
        let at_rename = broken.clone();
        let hooked = hook(move |at| {
            if at == "second rename" {
                fs::write(&at_rename, "{").unwrap();
            }
        });
        let err = pair.on("replica", |store| {
            apply(store, &package, &all(), false).err().unwrap()
        });
        drop((faulty, hooked));
        let err = format!("{err:#}");
        assert!(err.contains("stopped partway"), "{err}");
        assert!(err.contains("metadata back"), "{err}");
        let name = pair.on("source", |store| {
            store.get_all_skills().unwrap()[0].name.clone()
        });
        assert!(err.contains(&format!("; {name}: ")), "{err}");

        fs::remove_file(&broken).unwrap();
        let own = [("own".into(), "own".into(), vec![id])];
        assert_eq!(presets(&pair), own);
        sync(&pair);
        assert_eq!(presets(&pair), own);
        assert_eq!(row_paths(&pair), ["t"]);
        assert_eq!(names(&pair, "alpha"), ["t"]);
    }

    #[test]
    fn an_apply_that_stops_partway_says_what_to_expect() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        edit(&pair, "replica", "s", "SKILL.md", "mine");
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        let metadata = pair.on("replica", |_| sync_metadata::metadata_dir());
        let hooked = hook(move |at| {
            if at == "preset rows" {
                fs::remove_dir_all(&metadata).unwrap();
                fs::write(&metadata, "").unwrap();
            }
        });
        let err = pair.on("replica", |store| {
            apply(store, &package, &all(), false).err().unwrap()
        });
        drop(hooked);
        let shown = err.to_string();
        assert!(shown.contains("stopped partway"), "{shown}");
        assert!(shown.contains("Git sync is paused"), "{shown}");
        let place = base(&pair).join("replica-saved");
        assert!(shown.contains(&*place.to_string_lossy()), "{shown}");
        assert!(err.chain().count() > 1, "{err:#}");
    }

    #[test]
    fn a_change_of_details_alone_touches_no_folder() {
        type Change = fn(&Pair, &str);
        fn tag(pair: &Pair, machine: &str, id: &str) {
            pair.on(machine, |store| {
                store.set_tags_for_skill(id, &["tag".into()]).unwrap();
                sync_metadata::write_all_from_db(store).unwrap();
            });
        }
        fn row(pair: &Pair, machine: &str, id: &str, change: fn(&mut SkillRecord)) {
            pair.on(machine, |store| {
                let mut skill = store.get_skill_by_id(id).unwrap().unwrap();
                change(&mut skill);
                store.upsert_skill(&skill).unwrap();
                sync_metadata::write_all_from_db(store).unwrap();
            });
        }
        fn git(skill: &mut SkillRecord) {
            skill.source_type = "git".into();
            skill.source_ref = Some("https://example.com/s.git".into());
            skill.source_branch = Some("main".into());
            skill.source_revision = Some("abc".into());
        }
        let changes: [(&str, Change); 6] = [
            ("tag there", |p, id| tag(p, "source", id)),
            ("tag here", |p, id| tag(p, "replica", id)),
            ("name there", |p, id| {
                row(p, "source", id, |skill| skill.name = "new".into())
            }),
            ("name here", |p, id| {
                row(p, "replica", id, |skill| skill.name = "new".into())
            }),
            ("source there", |p, id| row(p, "source", id, git)),
            ("source here", |p, id| row(p, "replica", id, git)),
        ];
        for mode in MODES {
            for (what, change) in changes {
                let at = format!("{mode} {what}");
                let pair = Pair::new();
                let id = given(&pair, mode, &["alpha"]);
                change(&pair, &id);
                let hooked = hook(|at| assert!(at != "first rename" && !at.contains("agent")));
                let report = sync(&pair);
                drop(hooked);
                assert_eq!(actions(&report), [Action::Update], "{at}");
                assert_eq!(outcomes(&report), [], "{at}");
                assert_eq!(saved(&pair), [], "{at}");
                let details = |machine| {
                    pair.on(machine, |store| {
                        let skill = store.get_skill_by_id(&id).unwrap().unwrap();
                        let tags = store.get_tags_map().unwrap().remove(&id);
                        (skill.name, skill.source_type, skill.source_revision, tags)
                    })
                };
                assert_eq!(details("replica"), details("source"), "{at}");
                assert_eq!(actions(&sync(&pair)), [Action::Unchanged], "{at}");
            }
        }
    }

    /// Makes alpha's folder one that cannot be read, runs `check`, and undoes it.
    #[cfg(unix)]
    fn unread(pair: &Pair, way: &str, check: impl FnOnce()) {
        use std::os::unix::fs::PermissionsExt;
        let alpha = pair.agent("replica", "alpha");
        let aside = alpha.with_file_name("alpha-aside");
        #[cfg(unix)]
        let place = match way {
            "skill" => alpha.join("s"),
            _ => alpha.clone(),
        };
        let mode = |mode| fs::set_permissions(&place, fs::Permissions::from_mode(mode)).unwrap();
        match way {
            // The skills folder is a file.
            "file" => {
                fs::rename(&alpha, &aside).unwrap();
                fs::write(&alpha, "").unwrap();
                check();
                fs::remove_file(&alpha).unwrap();
                fs::rename(&aside, &alpha).unwrap();
            }
            _ => {
                mode(0o000);
                // Root reads it anyway.
                if fs::read_dir(&place).is_err() {
                    check();
                }
                mode(0o755);
            }
        }
    }

    /// Alpha is blocked with a reason, in the preview and in the apply.
    #[cfg(unix)]
    fn alpha_unread(pair: &Pair, package: &Path, at: &str) -> ApplyReport {
        let shown = |report: &ApplyReport| serde_json::to_value(&report.plan.agents).unwrap();
        let preview = run(pair, package, &all(), true);
        let report = run(pair, package, &all(), false);
        assert_eq!(shown(&preview), shown(&report), "{at}");
        let mut steps = report.plan.agents.iter().filter(|a| a.agent == "alpha");
        assert!(steps.clone().next().is_some(), "{at}");
        assert!(
            steps.all(|a| a.action == AgentAction::Blocked && a.reason.is_some()),
            "{at}: {}",
            shown(&report)
        );
        report
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_folder_that_cannot_be_read_blocks_that_agent_alone() {
        for (way, mode) in [
            ("file", "copy"),
            ("file", "symlink"),
            ("mode", "copy"),
            ("mode", "symlink"),
            ("skill", "copy"),
        ] {
            for case in ["updated", "taken", "renamed"] {
                let at = format!("{way} {mode} {case}");
                let pair = Pair::new();
                let id = given(&pair, mode, &["alpha", "beta"]);
                let name = if case == "renamed" { "t" } else { "s" };
                match case {
                    "taken" => take(&pair, "source", &id, "alpha"),
                    "renamed" => {
                        move_skill(&pair, "source", &id, "t");
                        give(&pair, "source", &id, "alpha");
                        give(&pair, "source", &id, "beta");
                    }
                    _ => {}
                }
                edit(&pair, "source", name, "SKILL.md", "v2");
                let package = pair.package();
                unread(&pair, way, || {
                    // The second one finds the skill already in its new place.
                    for _ in 0..2 {
                        let report = alpha_unread(&pair, &package, &at);
                        assert_eq!(messages(&report), [""; 0], "{at}");
                        assert_eq!(seen(&pair, "beta", name).unwrap(), "v2", "{at}");
                        assert_eq!(names(&pair, "beta"), [name], "{at}");
                    }
                });
                assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
                let left: &[&str] = if case == "taken" { &[] } else { &[name] };
                assert_eq!(names(&pair, "alpha"), left, "{at}");
                if case != "taken" {
                    assert_eq!(seen(&pair, "alpha", name).unwrap(), "v2", "{at}");
                }
                assert_eq!(targets(&pair).len(), 1 + left.len(), "{at}");
                assert!(targets(&pair).iter().all(|row| row.3 == "ok"), "{at}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_deleted_skill_stays_only_for_the_agent_that_cannot_be_read() {
        for way in ["file", "mode"] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let id = given(&pair, "copy", &["alpha", "beta"]);
            remove_on_source(&pair, &id);
            let package = pair.package();
            unread(&pair, way, || {
                let report = alpha_unread(&pair, &package, way);
                let messages = messages(&report);
                assert_eq!(messages.len(), 1, "{way}: {messages:?}");
                assert!(messages[0].starts_with("s: alpha: "), "{messages:?}");
                assert_eq!(names(&pair, "beta"), [""; 0], "{way}");
                assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
                assert_eq!(row_paths(&pair), ["other", "s"]);
            });
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(names(&pair, "alpha"), [""; 0], "{way}");
            assert_eq!(row_paths(&pair), ["other"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_skill_that_gives_way_leaves_the_unread_agent_to_the_next_apply() {
        for way in ["file", "mode"] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["beta"]);
            let local = pair.skill("replica", "t", &[("SKILL.md", "mine")]);
            give(&pair, "replica", &local, "alpha");
            move_skill(&pair, "source", &id, "t");
            give(&pair, "source", &id, "beta");
            let package = pair.package();
            unread(&pair, way, || {
                let report = alpha_unread(&pair, &package, way);
                assert_eq!(messages(&report), [""; 0], "{way}");
                assert_eq!(names(&pair, "beta"), ["t"], "{way}");
            });
            assert_eq!(names(&pair, "alpha"), ["t"], "{way}");
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(names(&pair, "alpha"), [""; 0], "{way}");
            assert_eq!(targets(&pair), [target(&id, "beta", "copy")], "{way}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folders_left_by_a_stop_are_cleared() {
        use std::os::unix::fs::PermissionsExt;
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        let work = pair.library("replica").join(".replica-work");
        let outside = base(&pair).join("outside");
        write(&outside, "file", "x");
        let mode = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        for sub in ["gone/x/sub", "new/sub"] {
            let sub = work.join(sub);
            write(&sub, "deep/file", "x");
            std::os::unix::fs::symlink(&outside, sub.join("link")).unwrap();
            mode(&sub.join("deep"), 0o000);
            mode(&sub, 0o555);
        }
        mode(&outside, 0o555);
        let package = pair.package();
        let done = pair.on("replica", |store| {
            apply(store, &package, &all(), false).map(|report| messages(&report))
        });
        let kept = fs::metadata(&outside).unwrap().permissions().mode() & 0o777;
        mode(&outside, 0o755);
        assert_eq!(done.unwrap(), [""; 0]);
        assert!(!work.exists());
        assert_eq!(kept, 0o555);
        assert!(outside.join("file").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_only_folder_in_a_copy_on_another_disk_fails_alone() {
        use std::os::unix::fs::PermissionsExt;
        let disk = tempfile::tempdir_in("/dev/shm").unwrap();
        let pair = Pair::new();
        let id = given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "sub/x", "x");
        sync(&pair);
        let agent = pair.agent("replica", "alpha");
        let place = disk.path().join("alpha");
        copy_tree(&agent, &place).unwrap();
        fs::remove_dir_all(&agent).unwrap();
        std::os::unix::fs::symlink(&place, &agent).unwrap();
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        let mode = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(place.join("s/sub"), mode).unwrap()
        };
        mode(0o555);
        let before = tree(&place);
        for _ in 0..3 {
            alpha_fails(&pair, &package, "read-only");
            assert_eq!(tree(&place), before);
            assert_eq!(saved(&pair), []);
        }
        mode(0o755);
        assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v2");
        assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_two_agents_share_stays_when_no_copy_can_be_made() {
        let pair = Pair::new();
        pair.share_agent_folder();
        let id = given(&pair, "symlink", &["alpha"]);
        let link = pair.library("replica").join("s/.env");
        std::os::unix::fs::symlink(base(&pair), &link).unwrap();
        setting(&pair, "sync_mode", "copy");
        give(&pair, "source", &id, "beta");
        let package = pair.package();
        for _ in 0..3 {
            let messages = messages(&run(&pair, &package, &all(), false));
            assert_eq!(messages.len(), 1, "{messages:?}");
            assert!(messages[0].starts_with("s: beta: "), "{messages:?}");
            assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
            assert_eq!(targets(&pair), [target(&id, "alpha", "symlink")]);
        }
        fs::remove_file(&link).unwrap();
        for _ in 0..2 {
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
        }
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
        assert!(run(&pair, &package, &all(), false).plan.agents.is_empty());
        assert_eq!(saved(&pair), []);
    }

    #[cfg(unix)]
    #[test]
    fn a_renamed_skill_keeps_its_ignored_links() {
        use std::os::unix::fs::symlink;
        for to in ["t", "cat/t"] {
            let pair = Pair::new();
            let id = given(&pair, "copy", &["alpha"]);
            let library = pair.library("replica");
            // One leads out of the folder, one to a file in it by way of that one.
            let out = if to == "t" {
                "../shared.env"
            } else {
                "../../shared.env"
            };
            fs::write(library.join("shared.env"), "x").unwrap();
            edit(&pair, "source", "s", ".gitignore", ".env*\n");
            sync(&pair);
            symlink(out, library.join("s/.env")).unwrap();
            symlink(".env", library.join("s/.env2")).unwrap();
            move_skill(&pair, "source", &id, to);
            give(&pair, "source", &id, "alpha");
            sync(&pair);
            assert_eq!(names(&pair, "alpha"), ["t"], "{to}");
            let copy = pair.agent("replica", "alpha").join("t");
            assert_eq!(fs::read_to_string(copy.join(".env2")).unwrap(), "x", "{to}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_a_copy_cannot_replace_stays() {
        let pair = Pair::new();
        let id = given(&pair, "symlink", &["alpha"]);
        let link = pair.library("replica").join("s/.env");
        std::os::unix::fs::symlink(base(&pair), &link).unwrap();
        setting(&pair, "sync_mode", "copy");
        forget(&pair, &id, "alpha");
        let package = pair.package();
        alpha_fails(&pair, &package, "link");
        assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1");
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_in_a_read_only_agent_folder_stays_whole() {
        let pair = Pair::new();
        let id = given(&pair, "copy", &["alpha"]);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        let package = pair.package();
        writable(&pair, "alpha", false);
        alpha_fails(&pair, &package, "read-only");
        writable(&pair, "alpha", true);
        assert_eq!(tree(&pair.agent("replica", "alpha").join("s")), owned(V1));
        assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
        assert_eq!(saved(&pair), []);
    }

    #[cfg(unix)]
    #[test]
    fn a_rename_an_agent_folder_refused_is_finished_later() {
        for mode in MODES {
            let pair = Pair::new();
            let id = given(&pair, mode, &["alpha"]);
            move_skill(&pair, "source", &id, "t");
            give(&pair, "source", &id, "alpha");
            let package = pair.package();
            writable(&pair, "alpha", false);
            for _ in 0..2 {
                alpha_fails(&pair, &package, mode);
                assert_eq!(names(&pair, "alpha"), ["s"], "{mode}");
            }
            writable(&pair, "alpha", true);
            assert_eq!(messages(&run(&pair, &package, &all(), false)), [""; 0]);
            assert_eq!(names(&pair, "alpha"), ["t"], "{mode}");
            assert_eq!(seen(&pair, "alpha", "t").unwrap(), "v1", "{mode}");
            assert_eq!(targets(&pair), [target(&id, "alpha", mode)], "{mode}");
            assert_eq!(saved(&pair), [], "{mode}");
            assert!(sync(&pair).plan.agents.is_empty(), "{mode}");
        }
    }

    #[test]
    fn an_agent_folder_with_a_name_of_its_own_keeps_it() {
        let pair = Pair::new();
        given(&pair, "copy", &["alpha"]);
        let agent = pair.agent("replica", "alpha");
        fs::rename(agent.join("s"), agent.join("own")).unwrap();
        pair.on("replica", |store| {
            let mut row = store.get_all_targets().unwrap().remove(0);
            row.target_path = agent.join("own").to_string_lossy().into_owned();
            store.insert_target(&row).unwrap();
        });
        assert!(sync(&pair).plan.agents.is_empty());
        edit(&pair, "source", "s", "SKILL.md", "v2");
        sync(&pair);
        assert_eq!(names(&pair, "alpha"), ["own"]);
        assert_eq!(seen(&pair, "alpha", "own").unwrap(), "v2");
        assert!(sync(&pair).plan.agents.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_local_link_to_a_file_does_not_block_a_first_copy() {
        let pair = Pair::new();
        let id = given(&pair, "copy", &[]);
        let note = base(&pair).join("note");
        fs::write(&note, "n").unwrap();
        std::os::unix::fs::symlink(&note, pair.library("replica").join("s/notes")).unwrap();
        give(&pair, "source", &id, "alpha");
        let report = sync(&pair);
        assert_eq!(outcomes(&report), [("alpha", AgentAction::Deploy, false)]);
        let copy = pair.agent("replica", "alpha").join("s");
        assert_eq!(tree(&copy), owned(&[V1[0], V1[1], ("notes", "n")]));
        assert_eq!(targets(&pair), [target(&id, "alpha", "copy")]);
        assert!(sync(&pair).plan.agents.is_empty());
    }

    #[test]
    fn a_failed_skill_gives_back_what_it_can_and_names_the_rest() {
        for lost in [false, true] {
            for mode in MODES {
                let pair = Pair::new();
                pair.skill("source", "other", &[("SKILL.md", "o")]);
                let id = given(&pair, mode, &["alpha", "beta"]);
                setting(&pair, "disabled_tools", r#"["alpha"]"#);
                take(&pair, "source", &id, "alpha");
                take(&pair, "source", &id, "beta");
                edit(&pair, "source", "s", "SKILL.md", "v2");
                let package = pair.package();
                let new = pair.library("replica").join(".replica-work/new");
                let place = pair.agent("replica", "alpha");
                let hooked = hook(move |at| {
                    if at == "first rename" {
                        fs::remove_dir_all(&new).unwrap();
                        if lost {
                            fs::remove_dir(&place).unwrap();
                            fs::write(&place, "x").unwrap();
                        }
                    }
                });
                let report = run(&pair, &package, &all(), false);
                drop(hooked);
                let messages = messages(&report);
                assert_eq!(messages.len(), 1, "{messages:?}");
                assert_eq!(messages[0].contains("alpha"), lost, "{messages:?}");
                assert!(!messages[0].contains("beta"), "{messages:?}");
                let beta = target(&id, "beta", mode);
                assert_eq!(seen(&pair, "beta", "s").unwrap(), "v1", "{mode}");
                if lost {
                    assert_eq!(targets(&pair), [beta], "{mode}");
                } else {
                    assert_eq!(targets(&pair), [target(&id, "alpha", mode), beta]);
                    assert_eq!(seen(&pair, "alpha", "s").unwrap(), "v1", "{mode}");
                }
            }
        }
    }

    #[test]
    fn another_source_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        let id = pair.on("replica", |_| state::current().unwrap().unwrap().source.id);
        let before = tree(&base(&pair));
        pair.on("source", |store| {
            store
                .set_setting("replica_source_id", "someone-else")
                .unwrap()
        });
        let package = pair.package();
        for dry_run in [true, false] {
            let refused = pair.on("replica", |store| {
                let current = state::current().unwrap().unwrap().source.name;
                let refused = apply(store, &package, &all(), dry_run).err().unwrap();
                (current, refused.to_string())
            });
            assert!(refused.1.contains(&refused.0), "{}", refused.1);
            assert!(refused.1.contains("replica leave"), "{}", refused.1);
            // Both machines have the same name here.
            assert!(refused.1.contains("(someone-)"), "{}", refused.1);
            assert!(
                refused.1.contains(&format!("({})", &id[..8])),
                "{}",
                refused.1
            );
        }
        assert_eq!(tree(&base(&pair)), before);
    }

    #[test]
    fn a_machine_cannot_be_its_own_replica() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        let package = pair.package();
        for dry_run in [true, false] {
            pair.on("source", |store| {
                let refused = apply(store, &package, &all(), dry_run).err().unwrap();
                assert!(refused.to_string().contains("this machine"));
                assert!(!state::is_replica());
            });
        }
    }

    #[test]
    fn records_stay_out_of_the_git_repository() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        pair.skill("replica", "s", &[("SKILL.md", "mine")]);
        sync_with(&pair, &all());
        let names: Vec<_> = fs::read_dir(pair.library("replica"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.contains("lock"))
            .collect();
        assert!(
            names
                .iter()
                .all(|name| ["s", ".skills-manager"].contains(&name.as_str())),
            "{names:?}"
        );
        assert!(base(&pair).join("replica/state.json").exists());
    }

    #[test]
    fn a_conflict_changes_nothing() {
        let pair = Pair::new();
        let id = pair.skill("source", "s", V1);
        sync(&pair);
        pair.skill("replica", "t", &[("SKILL.md", "mine")]);
        move_skill(&pair, "source", &id, "t");
        let before = (rows(&pair), serde_json::to_value(records(&pair)).unwrap());
        let report = sync(&pair);
        assert_eq!(actions(&report), [Action::Conflict]);
        let after = (rows(&pair), serde_json::to_value(records(&pair)).unwrap());
        assert_eq!(after, before);
        assert_eq!(files(&pair, "t"), owned(&[("SKILL.md", "mine")]));
        assert_eq!(files(&pair, "s"), owned(V1));
    }

    #[test]
    fn an_adopted_folder_takes_the_source_spelling() {
        let pair = Pair::new();
        pair.skill("source", "tools/skill", V1);
        let id = pair.skill("replica", "Tools/Skill", V1);
        edit(&pair, "replica", "Tools/Skill", ".env", "secret");
        let report = sync(&pair);
        assert_eq!(actions(&report), [Action::Adopt]);
        assert!(report.saved_to.is_none());
        assert_eq!(rows(&pair), [("tools/skill".to_string(), id)]);
        // As spelled on disk, which a disk that ignores case would hide.
        let found = pair.on("replica", |_| {
            occupant(&pair.library("replica"), "TOOLS/SKILL")
        });
        assert_eq!(found.unwrap().as_deref(), Some("tools/skill"));
        assert!(files(&pair, "tools/skill").contains(&(".env".into(), "secret".into())));
    }

    #[test]
    fn a_reinstalled_skill_takes_over_the_old_record() {
        for point in ["", "old record"] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            let first = pair.skill("source", "s", V1);
            sync(&pair);
            remove_on_source(&pair, &first);
            let second = pair.skill("source", "s", V1);
            let package = pair.package();
            if !point.is_empty() {
                stop_at(&pair, &package, point);
            }
            run(&pair, &package, &ReplaceChoice::default(), false);
            assert!(rows(&pair).contains(&("s".to_string(), first.clone())));
            let records = records(&pair);
            let record = records.iter().find(|r| r.path == "s").unwrap();
            assert_eq!(records.len(), 2);
            assert_eq!((&record.source_id, &record.local_id), (&second, &first));
        }
    }

    #[test]
    fn a_replica_without_metadata_keeps_its_other_skills() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        pair.skill("replica", "mine", V1);
        let package = pair.package();
        pair.on("replica", |store| {
            fs::remove_dir_all(sync_metadata::metadata_dir()).unwrap();
            let _hooked = hook(|at| assert_ne!(at, "metadata"));
            let stopped = catch_unwind(AssertUnwindSafe(|| {
                drop(apply(store, &package, &ReplaceChoice::default(), false))
            }));
            assert!(stopped.is_err());
        });
        assert_eq!(row_paths(&pair), ["mine", "s"]);
    }

    #[test]
    fn added_replaced_and_deleted_skills_are_in_the_audit_log() {
        let pair = Pair::new();
        let gone = pair.skill("source", "gone", V1);
        pair.skill("source", "s", V1);
        sync(&pair);
        remove_on_source(&pair, &gone);
        edit(&pair, "source", "s", "SKILL.md", "v2");
        sync(&pair);
        let mut log = pair.on("replica", |store| {
            let entries = store.list_audit(None).unwrap().into_iter();
            entries
                .map(|e| (e.action, e.skill_name.unwrap_or_default()))
                .collect::<Vec<_>>()
        });
        log.sort();
        let expected = [
            ("install", "gone"),
            ("install", "s"),
            ("remove", "gone"),
            ("update", "s"),
        ];
        assert_eq!(log, expected.map(|(a, s)| (a.to_string(), s.to_string())));
    }

    #[test]
    fn saved_copies_never_overwrite_each_other() {
        let dir = tempfile::tempdir().unwrap();
        for body in ["one", "two", "three"] {
            write(dir.path(), "from/SKILL.md", body);
            save(&dir.path().join("from"), &dir.path().join("saved/s")).unwrap();
        }
        let saved = tree(&dir.path().join("saved"));
        let expected = [
            ("s/SKILL.md", "one"),
            ("s-2/SKILL.md", "two"),
            ("s-3/SKILL.md", "three"),
        ];
        assert_eq!(saved.len(), 3);
        assert!(owned(&expected).iter().all(|file| saved.contains(file)));
    }

    #[test]
    fn a_move_to_another_disk_copies_then_deletes() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "from/a/b.md", "b");
        write(dir.path(), "from/SKILL.md", "s");
        move_across_disks(&dir.path().join("from"), &dir.path().join("to")).unwrap();
        assert_eq!(
            tree(dir.path()),
            owned(&[("to/SKILL.md", "s"), ("to/a/b.md", "b")])
        );
    }

    #[test]
    fn an_edit_during_a_move_to_another_disk_is_kept() {
        // An edit, then a new name.
        for now in [("SKILL.md", "mine"), ("mine.md", "v1")] {
            let dir = tempfile::tempdir().unwrap();
            let (from, to) = (dir.path().join("from"), dir.path().join("to"));
            write(&from, "SKILL.md", "v1");
            let edited = from.clone();
            let _hooked = hook(move |at| {
                if at == "copied" {
                    fs::remove_file(edited.join("SKILL.md")).unwrap();
                    write(&edited, now.0, now.1);
                }
            });
            assert!(move_across_disks(&from, &to).is_err());
            assert_eq!(tree(&from), owned(&[now]));
            assert!(!to.exists());
        }
    }

    #[test]
    fn an_edit_just_before_an_agent_folder_is_set_aside_is_saved() {
        for case in ["copy", "other disk", "taken over", "link", "shared"] {
            let pair = Pair::new();
            let dir = pair.agent("replica", "alpha").join("s");
            match case {
                "taken over" => {
                    setting(&pair, "sync_mode", "copy");
                    let id = pair.skill("source", "s", V1);
                    give(&pair, "source", &id, "alpha");
                    V1.iter().for_each(|(name, body)| write(&dir, name, body));
                }
                "link" => {
                    let id = given(&pair, "symlink", &["alpha"]);
                    take(&pair, "source", &id, "alpha");
                }
                _ => {
                    let agents: &[_] = match case {
                        "shared" => &["alpha", "beta"],
                        _ => &["alpha"],
                    };
                    if case == "shared" {
                        pair.share_agent_folder();
                    }
                    given(&pair, "copy", agents);
                    edit(&pair, "source", "s", "SKILL.md", "v2");
                }
            }
            let package = pair.package();
            let other_disk = (case == "other disk").then_some(case);
            FAULTS.with(|now| now.borrow_mut().extend(other_disk));
            let _faulty = Faulty;
            let _hooked = hook(move |at| {
                // The second agent's turn comes after the first has written v2.
                let now = fs::read_to_string(dir.join("SKILL.md")).unwrap_or_default();
                if at == "agent folder noted" && (case != "shared" || now == "v2") {
                    sync_engine::remove_target(&dir).unwrap();
                    write(&dir, "SKILL.md", "mine");
                }
            });
            run(&pair, &package, &all(), false);
            let kept = saved(&pair).iter().any(|(_, body)| body == "mine");
            assert!(kept, "{case}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_never_goes_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "from/notes/a.md", "a");
        write(dir.path(), "outside/b.md", "b");
        fs::create_dir(dir.path().join("to")).unwrap();
        std::os::unix::fs::symlink("../outside", dir.path().join("to/notes")).unwrap();
        assert!(copy_tree(&dir.path().join("from"), &dir.path().join("to")).is_err());
        assert_eq!(tree(&dir.path().join("outside")), owned(&[("b.md", "b")]));
    }

    #[test]
    fn a_stop_after_a_save_to_another_disk_leaves_nothing_to_put_back() {
        let pair = Pair::new();
        pair.on("replica", |_| {
            write(&work_dir(), "old/SKILL.md", "mine");
            let copy = base(&pair).join("replica-saved/s");
            let hooked = hook(|at| assert_ne!(at, "removing"));
            let moved = || move_across_disks(&work_dir().join("old"), &copy);
            assert!(catch_unwind(AssertUnwindSafe(moved)).is_err());
            drop(hooked);
            assert!(!work_dir().join("old").exists());
            assert_eq!(tree(&copy), owned(&[("SKILL.md", "mine")]));
        });
    }

    // A rename replaces a file, even one edited since it was compared.
    #[test]
    fn a_file_in_the_way_of_one_put_back_is_saved() {
        let pair = Pair::new();
        pair.on("replica", |_| {
            let target = pair.agent("replica", "alpha").join("s");
            write(target.parent().unwrap(), "s", "mine");
            write(&work_dir(), "agent", "mine");
            let aside = Aside {
                target: target.clone(),
                skill: "s".into(),
                agent: "alpha".into(),
                source: PathBuf::new(),
                edited: false,
            };
            let saved = base(&pair).join("replica-saved/s");
            return_aside(&work_dir().join("agent"), &aside, &saved).unwrap();
            assert_eq!(fs::read_to_string(target).unwrap(), "mine");
            assert_eq!(fs::read_to_string(aside.copy(&saved)).unwrap(), "mine");
        });
    }

    // Windows flushes only a file that is open for writing.
    #[test]
    fn a_read_only_file_is_flushed_and_stays_read_only() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "copy/a.md", "a");
        let file = dir.path().join("copy/a.md");
        let set = |readonly| {
            let mut permissions = fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(readonly);
            fs::set_permissions(&file, permissions).unwrap();
        };
        set(true);
        flush(&dir.path().join("copy")).unwrap();
        assert!(fs::metadata(&file).unwrap().permissions().readonly());
        set(false);
    }

    // `Notes.md` and `notes.md` are one file on a disk that ignores case.
    #[test]
    fn a_copy_never_writes_over_another_file() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "from/notes.md", "lower");
        write(dir.path(), "to/notes.md", "upper");
        assert!(copy_tree(&dir.path().join("from"), &dir.path().join("to")).is_err());
        assert_eq!(
            tree(dir.path()),
            owned(&[("from/notes.md", "lower"), ("to/notes.md", "upper")])
        );
    }

    #[test]
    fn what_the_user_put_in_the_work_folder_is_saved() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        let work = pair.library("replica").join(".replica-work");
        for ours in ["new/SKILL.md", "gone/a", "gone-2/a", "agent.partial/a"] {
            write(&work, ours, "ours");
        }
        for ours in ["agent.partial-2", "agent.json", "journal.json"] {
            write(&work, ours, "{");
        }
        let temporary = tempfile::NamedTempFile::new_in(&work).unwrap();
        temporary.keep().unwrap();
        for mine in ["notes.txt", "gone-fishing/a.md", ".tmp-list"] {
            write(&work, mine, "mine");
        }
        assert!(sync(&pair).saved_to.is_some());
        assert!(!work.exists());
        let mine = [
            ("unknown/.tmp-list", "mine"),
            ("unknown/gone-fishing/a.md", "mine"),
            ("unknown/notes.txt", "mine"),
        ];
        assert_eq!(saved(&pair), owned(&mine));
    }

    #[cfg(unix)]
    #[test]
    fn a_work_folder_that_is_a_link_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        let outside = base(&pair).join("outside");
        write(&outside, "notes.md", "mine");
        let work = pair.library("replica").join(".replica-work");
        std::os::unix::fs::symlink(&outside, &work).unwrap();
        let package = pair.package();
        pair.on("replica", |store| {
            let refused = apply(store, &package, &all(), false).err().unwrap();
            assert!(format!("{refused:#}").contains("is a link"), "{refused:#}");
            assert!(state::leave(store).is_err());
        });
        assert_eq!(tree(&outside), owned(&[("notes.md", "mine")]));
        assert_eq!(saved(&pair), []);
    }

    #[test]
    fn a_half_removed_skill_is_not_put_back() {
        let pair = Pair::new();
        let id = pair.skill("source", "s", &[("SKILL.md", "v1"), ("a.md", "a")]);
        pair.skill("source", "other", &[("SKILL.md", "o")]);
        sync(&pair);
        remove_on_source(&pair, &id);
        let work = pair.library("replica").join(".replica-work");
        let package = pair.package();
        let hooked = hook(move |at| {
            if at == "removing" {
                for folder in ["old", "gone"] {
                    let _ = fs::remove_file(work.join(folder).join("SKILL.md"));
                }
                panic!("stopped");
            }
        });
        let stopped = catch_unwind(AssertUnwindSafe(|| run(&pair, &package, &all(), false)));
        assert!(stopped.is_err());
        drop(hooked);
        pair.on("replica", |store| {
            assert!(state::leave(store).unwrap().is_none());
            assert_eq!(store.get_all_skills().unwrap().len(), 1);
        });
        assert_eq!(files(&pair, "s"), []);
        assert_eq!(saved(&pair), []);
    }

    #[test]
    fn a_folder_without_a_readable_journal_is_saved() {
        let pair = Pair::new();
        pair.on("replica", |store| {
            write(&work_dir(), "old/SKILL.md", "mine");
            write(&work_dir(), "journal.json", "{");
            let saved = base(&pair).join("replica-saved/now");
            recover(store, &saved).unwrap();
            assert!(!work_dir().exists());
            assert_eq!(tree(&saved), owned(&[("skills/unknown/SKILL.md", "mine")]));
        });
    }

    #[test]
    fn a_record_that_leads_out_of_the_library_deletes_nothing() {
        let pair = Pair::new();
        pair.skill("source", "s", V1);
        sync(&pair);
        write(&base(&pair), "outside/SKILL.md", "v1");
        pair.on("replica", |_| {
            let record = ReceivedSkill {
                source_id: "gone".into(),
                local_id: "gone".into(),
                path: "../outside".into(),
                files: FileMap::new(),
                links: Vec::new(),
            };
            state::write_json(&state::dir().join("skills/gone.json"), &record).unwrap();
        });
        let report = run(&pair, &pair.package(), &all(), false);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(
            tree(&base(&pair).join("outside")),
            owned(&[("SKILL.md", "v1")])
        );
    }

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::{symlink, PermissionsExt};

        use super::*;

        #[test]
        fn a_linked_skill_folder_is_left_alone() {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            let own = pair.skill("source", "gone", V1);
            sync(&pair);
            remove_on_source(&pair, &own);
            edit(&pair, "source", "s", "SKILL.md", "v2");
            for name in ["s", "gone"] {
                let outside = base(&pair).join("outside").join(name);
                fs::create_dir_all(outside.parent().unwrap()).unwrap();
                fs::rename(pair.library("replica").join(name), &outside).unwrap();
                symlink(&outside, pair.library("replica").join(name)).unwrap();
            }
            let before = tree(&base(&pair).join("outside"));
            let report = run(&pair, &pair.package(), &all(), false);
            assert_eq!(report.failed.len(), 2);
            assert_eq!(tree(&base(&pair).join("outside")), before);
            assert_eq!(row_paths(&pair), ["gone", "s"]);
        }

        #[test]
        fn a_new_skill_is_not_written_through_a_link() {
            let pair = Pair::new();
            pair.skill("source", "a/s", V1);
            let outside = base(&pair).join("outside");
            fs::create_dir_all(&outside).unwrap();
            pair.on("replica", |_| {
                symlink(&outside, pair.library("replica").join("a")).unwrap()
            });
            let report = run(&pair, &pair.package(), &all(), false);
            assert_eq!(report.failed.len(), 1);
            assert_eq!(tree(&outside), []);
        }

        #[test]
        fn a_local_link_is_never_recorded_as_received() {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            pair.skill("replica", "s", V1);
            let link = pair.library("replica").join("s/notes");
            symlink("/dev/null", &link).unwrap();
            sync(&pair);
            assert!(records(&pair)[0].links.is_empty());
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            assert!(!link.exists());
            assert!(saved(&pair)
                .iter()
                .any(|(name, _)| name == "skills/s/notes"));
        }

        #[test]
        fn a_link_to_a_sent_file_is_saved_before_it_goes() {
            const FILES: &[(&str, &str)] =
                &[("SKILL.md", "v1"), ("a.md", "same"), ("b.md", "same")];
            for deleted in [false, true] {
                let pair = Pair::new();
                setting(&pair, "sync_mode", "copy");
                pair.skill("source", "other", &[("SKILL.md", "o")]);
                let id = pair.skill("source", "s", FILES);
                give(&pair, "source", &id, "alpha");
                sync(&pair);
                let folders = [
                    pair.library("replica").join("s"),
                    pair.agent("replica", "alpha").join("s"),
                ];
                for folder in &folders {
                    fs::remove_file(folder.join("b.md")).unwrap();
                    symlink("a.md", folder.join("b.md")).unwrap();
                }
                if deleted {
                    remove_on_source(&pair, &id);
                } else {
                    edit(&pair, "source", "s", "SKILL.md", "v2");
                }
                let report = sync(&pair);
                assert!(report.plan.skills.iter().any(|step| step.save_copy));
                assert!(report.plan.agents[0].save_copy);
                let copies = report.saved_to.unwrap();
                for copy in ["skills/s/b.md", "agents/alpha/s/b.md"] {
                    let link = fs::read_link(copies.join(copy)).unwrap();
                    assert_eq!(link, Path::new("a.md"), "{copy}");
                }
            }
        }

        #[test]
        fn a_kept_link_stays_a_link_and_a_pipe_does_not_hang() {
            let pair = Pair::new();
            pair.skill("source", "s", V1);
            sync(&pair);
            let folder = pair.library("replica").join("s");
            symlink("/dev/null", folder.join(".env")).unwrap();
            let pipe = std::process::Command::new("mkfifo")
                .arg(folder.join("pipe"))
                .status();
            assert!(pipe.unwrap().success());
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            assert_eq!(
                fs::read_link(folder.join(".env")).unwrap(),
                Path::new("/dev/null")
            );
            assert!(fs::symlink_metadata(folder.join("SKILL.md")).is_ok());
        }

        #[test]
        fn private_folders_stay_private() {
            let pair = Pair::new();
            let ignore = (".gitignore", ".env\nkeys/\n");
            pair.skill("source", "s", &[("SKILL.md", "v1"), ignore]);
            sync(&pair);
            edit(&pair, "replica", "s", "keys/id", "secret");
            edit(&pair, "replica", "s", "sub/.env", "secret");
            let folder = pair.library("replica").join("s");
            for name in ["keys", "sub", ""] {
                let private = fs::Permissions::from_mode(0o700);
                fs::set_permissions(folder.join(name), private).unwrap();
            }
            edit(&pair, "source", "s", "SKILL.md", "v2");
            sync(&pair);
            for name in ["keys", "sub", ""] {
                let mode = fs::metadata(folder.join(name))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o700, "{name}");
            }
        }

        #[test]
        fn a_kept_read_only_folder_is_carried() {
            let pair = Pair::new();
            let ignore = (".gitignore", "keys/\n");
            pair.skill("source", "s", &[("SKILL.md", "v1"), ignore]);
            sync(&pair);
            edit(&pair, "replica", "s", "keys/id", "secret");
            let keys = pair.library("replica").join("s/keys");
            fs::set_permissions(&keys, fs::Permissions::from_mode(0o500)).unwrap();
            edit(&pair, "source", "s", "SKILL.md", "v2");
            let report = sync(&pair);
            assert_eq!(messages(&report), [""; 0]);
            assert!(files(&pair, "s").contains(&("keys/id".into(), "secret".into())));
            let mode = fs::metadata(&keys).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
            // The old folder could not be deleted, so it was saved. Let the
            // temporary folder go.
            let old = report.saved_to.unwrap().join("skills/s/keys");
            if old.exists() {
                fs::set_permissions(&old, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }

        #[test]
        fn the_execute_bit_is_set() {
            let dir = tempfile::tempdir().unwrap();
            let is_executable = |body: &str, executable| {
                write(dir.path(), "file", body);
                let file = dir.path().join("file");
                fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
                set_executable(&file, executable).unwrap();
                fs::metadata(&file).unwrap().permissions().mode() & 0o111 != 0
            };
            assert!(is_executable("x", Some(true)));
            assert!(!is_executable("#!/bin/sh", Some(false)));
            assert!(is_executable("#!/bin/sh", None));
            assert!(!is_executable("text", None));
        }
    }
}
