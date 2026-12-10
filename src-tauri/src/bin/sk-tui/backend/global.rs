//! Global mode: every agent's home directory, grouped by the physical
//! directory it writes into.

use std::path::PathBuf;
use std::sync::Arc;

use app_lib::core::skill_store::SkillStore;
use app_lib::core::sync_engine;
use app_lib::core::tool_service::{self, ToolInfo};
use app_lib::core::workspace_ops;

use super::{
    agent_facts, conflicts_of, global_write_mode, home_label, library_label, library_rows,
    load_last_targets, merged_keys, preset_batches, presets, record_error, resolve_targets,
    save_last_targets, settings_key, sync_mode, target_label, unavailable, Backend, Batch,
    BatchPreview, EnableRequest, ExecutePlan, ImportDone, ImportPlan, ImportRequest, ModeInfo,
    Note, Outcome, PlannedRemoval, PresetRequest, Preview, Warning, NO_AGENTS,
};
use crate::model::{Cell, DeployedCell, LinkKind, Snapshot, TargetRow, Unavailable};
use crate::universal;

pub struct GlobalBackend {
    store: Arc<SkillStore>,
    home: PathBuf,
    mode: ModeInfo,
}

impl GlobalBackend {
    pub fn new(store: Arc<SkillStore>, home: PathBuf) -> Self {
        let mode = ModeInfo::Global { home: home.clone() };
        Self { store, home, mode }
    }
}

impl Backend for GlobalBackend {
    fn mode(&self) -> &ModeInfo {
        &self.mode
    }

    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        let store = self.store.as_ref();
        let infos = tool_service::list_tool_info(store);

        // Cline and Warp share `~/.agents/skills`, Amp and Replit share
        // `~/.config/agents/skills`. One row per physical directory: two rows
        // for one directory would read as if each could be controlled on its
        // own, which is not what a deployment does.
        let mut groups: Vec<(PathBuf, Vec<&ToolInfo>)> = Vec::new();
        for info in &infos {
            let dir = PathBuf::from(&info.skills_dir);
            let key = dunce::canonicalize(&dir).unwrap_or(dir);
            match groups.iter_mut().find(|(existing, _)| *existing == key) {
                Some((_, members)) => members.push(info),
                None => groups.push((key, vec![info])),
            }
        }

        let mut targets = Vec::new();
        for (dir, members) in groups {
            let Some(first) = members.first() else {
                continue;
            };
            let deploy_keys: Vec<String> = members
                .iter()
                .filter(|member| member.installed && member.enabled)
                .map(|member| member.key.clone())
                .collect();
            let installed = members.iter().any(|member| member.installed);
            let enabled = members
                .iter()
                .any(|member| member.installed && member.enabled);
            targets.push(TargetRow {
                id: first.key.clone(),
                dir_label: home_label(&dir, &self.home),
                dir,
                member_keys: members.iter().map(|member| member.key.clone()).collect(),
                member_names: members
                    .iter()
                    .map(|member| member.display_name.clone())
                    .collect(),
                selectable: !deploy_keys.is_empty(),
                deploy_keys,
                installed,
                enabled,
                unavailable: unavailable(installed, enabled),
                is_universal: false,
                extra_readers: Vec::new(),
                category: first.category,
            });
        }
        // M6: `~/.agents/skills` is the directory several agents read besides
        // their own. Global mode is not relaxed as project mode is: without an
        // installed, enabled agent that has it as its own directory nothing
        // can be written here, and the row says which agents would do.
        let agents = agent_facts(store);
        if let Some((id, extra_readers)) =
            universal::global_universal(&self.home, &targets, &agents)
        {
            if let Some(target) = targets.iter_mut().find(|target| target.id == id) {
                target.is_universal = true;
                target.extra_readers = extra_readers;
                if !target.selectable {
                    target.unavailable = Some(Unavailable::UniversalNeedsOwner);
                }
            }
        }

        let library = store.get_all_skills()?;
        let tags = store.get_tags_map()?;
        let records = store.get_all_targets()?;
        let skills = library_rows(&library, &tags, &targets, |skill, target| {
            records
                .iter()
                .find(|record| {
                    record.skill_id == skill.id
                        && record.status == "ok"
                        && target.member_keys.contains(&record.tool)
                })
                .map(|record| DeployedCell {
                    path: PathBuf::from(&record.target_path),
                    relative_path: None,
                    // Nothing to compare a home copy against.
                    sync_status: None,
                    enabled: true,
                    link: LinkKind::from_recorded_mode(&record.mode),
                })
        });

        Ok(Snapshot {
            sync_mode: sync_mode(store)?,
            targets,
            skills,
            project_only: Vec::new(),
            presets: presets(store)?,
            library_label: library_label(),
        })
    }

    fn preview(&self, batches: &[Batch]) -> Preview {
        let store = self.store.as_ref();
        // A failed snapshot is reported per batch, like any other error: the
        // batches that can still be planned are.
        let snapshot = self.snapshot().ok();
        let configured = store.get_setting("sync_mode").ok().flatten();
        let mut preview = Preview {
            batches: batches
                .iter()
                .map(|batch| preview_batch(store, batch, snapshot.as_ref(), configured.as_deref()))
                .collect(),
        };
        let Some(snapshot) = &snapshot else {
            return preview;
        };
        // M6: a skill this plan puts in `~/.agents/skills`, which an agent
        // that also reads it keeps in its own directory, would be loaded
        // twice. The plan as a whole decides what stays where: a copy the
        // same changeset removes from the reader's directory is no duplicate.
        let Some(universal) = snapshot.targets.iter().find(|target| target.is_universal) else {
            return preview;
        };
        let touched: Vec<String> = batches
            .iter()
            .find(|batch| batch.target_id == universal.id)
            .map(|batch| batch.add.clone())
            .unwrap_or_default();
        self.warn_duplicates(
            &mut preview,
            snapshot,
            &touched,
            |target, skill| match batches.iter().find(|batch| batch.target_id == target) {
                Some(batch) if batch.add.iter().any(|id| id == skill) => true,
                Some(batch) if batch.remove.iter().any(|id| id == skill) => false,
                _ => is_deployed(snapshot, target, skill),
            },
        );
        preview
    }

    fn execute(&self, plan: &ExecutePlan) -> Outcome {
        let store = self.store.as_ref();
        let mut done: Vec<(String, String)> = Vec::new();
        let mut preserved: Vec<String> = Vec::new();
        for batch in &plan.batches {
            if !batch.remove.is_empty() {
                // Every member key, so records of members that are no longer
                // installed are cleaned up as well.
                match workspace_ops::run_skill_deployment(
                    store,
                    &batch.remove,
                    &batch.member_keys,
                    false,
                    false,
                ) {
                    Ok(report) => {
                        preserved.extend(report.preserved);
                        done.extend(
                            batch
                                .remove
                                .iter()
                                .map(|id| (batch.target_id.clone(), id.clone())),
                        );
                    }
                    Err(err) => return failed(done, preserved, batch, err),
                }
            }
            if !batch.add.is_empty() {
                match workspace_ops::run_skill_deployment(
                    store,
                    &batch.add,
                    &batch.deploy_keys,
                    true,
                    false,
                ) {
                    Ok(_) => done.extend(
                        batch
                            .add
                            .iter()
                            .map(|id| (batch.target_id.clone(), id.clone())),
                    ),
                    Err(err) => return failed(done, preserved, batch, err),
                }
            }
        }
        Outcome {
            done,
            failed: None,
            preserved,
        }
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    fn preset_preview(&self, req: &PresetRequest) -> Preview {
        let store = self.store.as_ref();
        let snapshot = self.snapshot().ok();
        let configured = store.get_setting("sync_mode").ok().flatten();
        let targets = resolve_targets(snapshot.as_ref(), &req.targets);
        let mut preview = Preview {
            batches: preset_batches(&targets, &req.targets, |target| {
                global_write_mode(&target.member_keys, configured.as_deref())
            }),
        };
        let Some(snapshot) = snapshot else {
            preview.fail_all("could not read the current state");
            return preview;
        };
        let members = match store.get_skills_for_scenario(&req.preset_id) {
            // Only members the library still has: the API skips the others.
            Ok(members) if !members.is_empty() => members,
            Ok(_) => {
                preview.fail_all(preset_empty(store, &req.preset_id));
                return preview;
            }
            Err(err) => {
                preview.fail_all(format!("{err:#}"));
                return preview;
            }
        };

        // What is already there, and what a removal would take away, both come
        // from the snapshot: the global API has no dry run that reports paths.
        for batch in &mut preview.batches {
            let Some(target) = snapshot.target(&batch.target_id) else {
                continue;
            };
            for member in &members {
                let Some(row) = snapshot.skills.iter().find(|skill| skill.id == member.id) else {
                    continue;
                };
                match row.cells.get(&target.id).and_then(Cell::deployed) {
                    Some(cell) if !req.deploy => batch.removes.push(PlannedRemoval {
                        skill_id: row.id.clone(),
                        skill: row.name.clone(),
                        path: cell.path.clone(),
                        sync_status: cell.sync_status.clone(),
                        safe: true,
                    }),
                    Some(_) => batch.already.push(row.name.clone()),
                    None if req.deploy => batch.creates.push((
                        row.name.clone(),
                        target
                            .dir
                            .join(sync_engine::target_dir_name(&row.central_path, &row.name)),
                    )),
                    None => batch.not_deployed.push(row.name.clone()),
                }
            }
            if !req.deploy && !batch.removes.is_empty() {
                batch.notes.push(Note::Preserved);
            }
        }
        if !req.deploy {
            return preview;
        }
        // M6, as for a changeset: the preset's members that a reader of
        // `~/.agents/skills` already has in its own directory.
        if let Some(universal) = snapshot.targets.iter().find(|target| target.is_universal) {
            let touched: Vec<String> = preview
                .batches
                .iter()
                .find(|batch| batch.target_id == universal.id)
                .map(|batch| {
                    batch
                        .creates
                        .iter()
                        .filter_map(|(name, _)| {
                            members
                                .iter()
                                .find(|member| member.name == *name)
                                .map(|member| member.id.clone())
                        })
                        .collect()
                })
                .unwrap_or_default();
            self.warn_duplicates(&mut preview, &snapshot, &touched, |target, skill| {
                (target == universal.id && touched.iter().any(|id| id == skill))
                    || is_deployed(&snapshot, target, skill)
            });
        }

        // Deployment needs the keys that can be written to; an empty list
        // would mean "every installed agent" to the API.
        let agents = merged_keys(&request_rows(req, &snapshot), |target| &target.deploy_keys);
        if agents.is_empty() {
            preview.fail_all(NO_AGENTS);
            return preview;
        }
        // The dry run is what checks ownership of the target paths; a refusal
        // here is the same one the real deployment would hit.
        match workspace_ops::run_preset_deployment(store, &req.preset_id, &agents, true, true) {
            Ok(_) => {}
            // The batch was refused as a whole and names only the paths in the
            // way. Dry-run each target on its own, so every batch says what
            // belongs to it.
            Err(err) if conflicts_of(&err).is_some() => {
                for batch in &mut preview.batches {
                    let Some(target) = snapshot.target(&batch.target_id) else {
                        continue;
                    };
                    if target.deploy_keys.is_empty() {
                        continue;
                    }
                    if let Err(err) = workspace_ops::run_preset_deployment(
                        store,
                        &req.preset_id,
                        &target.deploy_keys,
                        true,
                        true,
                    ) {
                        record_error(batch, err);
                    }
                }
            }
            Err(err) => preview.fail_all(format!("{err:#}")),
        }
        preview
    }

    fn preset_execute(&self, req: &PresetRequest, _force_remove: bool) -> Outcome {
        let store = self.store.as_ref();
        let snapshot = match self.snapshot() {
            Ok(snapshot) => snapshot,
            Err(err) => return failed_whole(format!("{err:#}")),
        };
        let rows = request_rows(req, &snapshot);
        // Removal passes every member key, so records of members that are no
        // longer installed are cleaned up too (as in M4).
        let agents = if req.deploy {
            merged_keys(&rows, |target| &target.deploy_keys)
        } else {
            merged_keys(&rows, |target| &target.member_keys)
        };
        if agents.is_empty() {
            return failed_whole(NO_AGENTS.to_string());
        }
        match workspace_ops::run_preset_deployment(
            store,
            &req.preset_id,
            &agents,
            req.deploy,
            false,
        ) {
            Ok(report) => {
                let skill_ids: Vec<String> = store
                    .get_skills_for_scenario(&req.preset_id)
                    .map(|skills| skills.into_iter().map(|skill| skill.id).collect())
                    .unwrap_or_default();
                Outcome {
                    done: rows
                        .iter()
                        .flat_map(|target| {
                            skill_ids
                                .iter()
                                .map(move |skill| (target.id.clone(), skill.clone()))
                        })
                        .collect(),
                    failed: None,
                    preserved: report.preserved,
                }
            }
            Err(err) => failed_whole(format!("{err:#}")),
        }
    }

    /// A home copy has no disabled slot to move to, and nothing is
    /// workspace-only in global mode; `App` never asks.
    fn set_skill_enabled(&self, _request: &EnableRequest) -> Result<(), String> {
        Err("enabling and disabling a skill is for a workspace".to_string())
    }

    fn plan_import(&self, _request: &ImportRequest) -> Result<ImportPlan, String> {
        Err("importing is for a workspace".to_string())
    }

    fn run_import(&self, _request: &ImportRequest, _force: bool) -> Result<ImportDone, String> {
        Err("importing is for a workspace".to_string())
    }

    fn load_last_targets(&self) -> Vec<String> {
        load_last_targets(self.store.as_ref(), &settings_key(&self.mode))
    }

    fn save_last_targets(&self, target_ids: &[String]) {
        save_last_targets(self.store.as_ref(), &settings_key(&self.mode), target_ids);
    }
}

impl GlobalBackend {
    /// M6: put on the universal directory's batch, as warnings, every `touched`
    /// skill that an agent reading `~/.agents/skills` as an extra directory
    /// would also load from its own directory once the plan has run.
    /// `effective_after(target, skill)` is the snapshot plus the plan.
    fn warn_duplicates(
        &self,
        preview: &mut Preview,
        snapshot: &Snapshot,
        touched: &[String],
        effective_after: impl Fn(&str, &str) -> bool,
    ) {
        let Some(universal) = snapshot.targets.iter().find(|target| target.is_universal) else {
            return;
        };
        let agents = agent_facts(self.store.as_ref());
        let readers: Vec<(String, String, String)> =
            universal::extra_readers(universal, &snapshot.targets, &agents)
                .into_iter()
                .map(|reader| (reader.key, reader.name, reader.own_target_id))
                .collect();
        let warnings =
            universal::duplicate_warnings(&universal.id, &readers, effective_after, touched);
        if warnings.is_empty() {
            return;
        }
        if let Some(batch) = preview
            .batches
            .iter_mut()
            .find(|batch| batch.target_id == universal.id)
        {
            batch
                .warnings
                .extend(warnings.into_iter().map(Warning::Duplicate));
        }
    }
}

/// Whether the snapshot has `skill` deployed on `target`.
fn is_deployed(snapshot: &Snapshot, target: &str, skill: &str) -> bool {
    snapshot
        .skills
        .iter()
        .find(|row| row.id == skill)
        .and_then(|row| row.cells.get(target))
        .is_some_and(Cell::is_deployed)
}

fn preview_batch(
    store: &SkillStore,
    batch: &Batch,
    snapshot: Option<&Snapshot>,
    configured_mode: Option<&str>,
) -> BatchPreview {
    let target = snapshot.and_then(|snapshot| snapshot.target(&batch.target_id));
    let mut preview = BatchPreview {
        target_id: batch.target_id.clone(),
        target_label: target
            .map(target_label)
            .unwrap_or_else(|| batch.target_id.clone()),
        write_mode: global_write_mode(&batch.member_keys, configured_mode),
        ..BatchPreview::default()
    };

    let Some(snapshot) = snapshot else {
        preview.error = Some("could not read the current state".to_string());
        return preview;
    };

    // What is already there, and what a removal would take away, both come
    // from the snapshot: the global API has no dry run that reports paths.
    for id in &batch.add {
        let Some(row) = snapshot.skills.iter().find(|skill| &skill.id == id) else {
            continue;
        };
        match row.cells.get(&batch.target_id).and_then(Cell::deployed) {
            Some(_) => preview.already.push(row.name.clone()),
            None => {
                let Some(target) = target else { continue };
                preview.creates.push((
                    row.name.clone(),
                    target
                        .dir
                        .join(sync_engine::target_dir_name(&row.central_path, &row.name)),
                ));
            }
        }
    }

    if !batch.add.is_empty() {
        // The dry run is what checks ownership of the target paths; a refusal
        // here is the same one the real deployment would hit.
        if let Err(err) =
            workspace_ops::run_skill_deployment(store, &batch.add, &batch.deploy_keys, true, true)
        {
            record_error(&mut preview, err);
        }
    }

    for id in &batch.remove {
        let Some(row) = snapshot.skills.iter().find(|skill| &skill.id == id) else {
            continue;
        };
        match row.cells.get(&batch.target_id).and_then(Cell::deployed) {
            Some(cell) => preview.removes.push(PlannedRemoval {
                skill_id: row.id.clone(),
                skill: row.name.clone(),
                path: cell.path.clone(),
                sync_status: cell.sync_status.clone(),
                safe: true,
            }),
            None => preview.not_deployed.push(row.name.clone()),
        }
    }
    if !preview.removes.is_empty() {
        preview.notes.push(Note::Preserved);
    }

    preview
}

/// The rows a preset request names, in request order.
fn request_rows<'a>(req: &PresetRequest, snapshot: &'a Snapshot) -> Vec<&'a TargetRow> {
    resolve_targets(Some(snapshot), &req.targets)
        .into_iter()
        .flatten()
        .collect()
}

/// What the API says of a preset without members, so the preview says it too.
fn preset_empty(store: &SkillStore, preset_id: &str) -> String {
    let name = store
        .get_all_scenarios()
        .ok()
        .and_then(|scenarios| {
            scenarios
                .into_iter()
                .find(|scenario| scenario.id == preset_id)
                .map(|scenario| scenario.name)
        })
        .unwrap_or_else(|| preset_id.to_string());
    format!("preset has no skills: {name}")
}

fn failed(
    done: Vec<(String, String)>,
    preserved: Vec<String>,
    batch: &Batch,
    err: anyhow::Error,
) -> Outcome {
    Outcome {
        done,
        failed: Some((batch.target_id.clone(), format!("{err:#}"))),
        preserved,
    }
}

/// A failure of the whole request, not of one target: an empty target id.
fn failed_whole(message: String) -> Outcome {
    Outcome {
        done: Vec::new(),
        failed: Some((String::new(), message)),
        preserved: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{self, CustomToolDef, ToolCategory};
    use app_lib::core::workspace_ops;
    use tempfile::{tempdir, TempDir};

    use crate::app::{App, Pane, Pending};
    use crate::changeset::Op;
    use crate::i18n::Lang;
    use crate::model::{target_display_order, Cell, Unavailable};
    use crate::universal::DuplicateWarning;

    struct Fx {
        _tmp: TempDir,
        store: Arc<SkillStore>,
        home: PathBuf,
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\n---\n# {name}\n"),
        )
        .unwrap();
    }

    /// A library skill whose copy lives at `central`.
    fn skill_record(id: &str, name: &str, central: &Path) -> SkillRecord {
        SkillRecord {
            id: id.to_string(),
            name: name.to_string(),
            description: None,
            source_type: "local".to_string(),
            source_ref: None,
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: central.to_string_lossy().to_string(),
            content_hash: None,
            enabled: true,
            created_at: 1,
            updated_at: 1,
            status: "ok".to_string(),
            update_status: "local_only".to_string(),
            last_checked_at: None,
            last_check_error: None,
        }
    }

    /// Two custom agents that write into one directory, and one library
    /// skill `demo`.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        let shared = home.join(".agents/skills");
        fs::create_dir_all(&shared).unwrap();

        let agent = |key: &str, display_name: &str| CustomToolDef {
            key: key.to_string(),
            display_name: display_name.to_string(),
            skills_dir: shared.to_string_lossy().to_string(),
            project_relative_skills_dir: None,
            category: ToolCategory::Coding,
            icon: None,
        };
        tool_service::set_custom_tools(
            &store,
            &[agent("agent_a", "Agent A"), agent("agent_b", "Agent B")],
        )
        .unwrap();
        // Copy mode keeps the test off symlink privileges on Windows.
        store.set_setting("sync_mode", "copy").unwrap();

        let central = tmp.path().join("central/demo");
        write_skill(&central, "demo");
        store
            .insert_skill(&skill_record("skill-demo", "demo", &central))
            .unwrap();

        Fx {
            _tmp: tmp,
            store,
            home,
        }
    }

    #[test]
    fn agents_sharing_a_directory_become_one_selectable_row() {
        let fx = fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["agent_a".to_string(), "agent_b".to_string()],
            true,
            false,
        )
        .unwrap();

        let snapshot = GlobalBackend::new(fx.store.clone(), fx.home.clone())
            .snapshot()
            .unwrap();

        let shared = snapshot
            .targets
            .iter()
            .find(|target| target.dir_label == "~/.agents/skills")
            .expect("the shared directory row");
        assert!(shared.selectable);
        assert_eq!(shared.unavailable, None);
        assert_eq!(shared.member_keys.len(), 2);
        assert!(shared.deploy_keys.contains(&"agent_a".to_string()));
        assert!(shared.deploy_keys.contains(&"agent_b".to_string()));

        let demo = snapshot
            .skills
            .iter()
            .find(|skill| skill.name == "demo")
            .expect("the library skill");
        let cell = demo
            .cells
            .get(&shared.id)
            .and_then(Cell::deployed)
            .expect("demo is deployed");
        assert_eq!(cell.sync_status, None);
        assert!(cell.enabled);
        assert_eq!(cell.link, LinkKind::Copy);
    }

    // ── M4: preview and execute ────────────────────────────────────────────

    fn backend(fx: &Fx) -> GlobalBackend {
        GlobalBackend::new(fx.store.clone(), fx.home.clone())
    }

    /// The one target this fixture has: the directory both agents share.
    fn shared_batch(add: &[&str], remove: &[&str]) -> Batch {
        Batch {
            target_id: "agent_a".to_string(),
            deploy_keys: vec!["agent_a".to_string(), "agent_b".to_string()],
            member_keys: vec!["agent_a".to_string(), "agent_b".to_string()],
            add: add.iter().map(|id| id.to_string()).collect(),
            remove: remove.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// G1: one directory, one entry on disk, a record for every member.
    #[test]
    fn deploying_records_every_member_and_writes_the_directory_once() {
        let fx = fixture();
        let backend = backend(&fx);
        let batch = shared_batch(&["skill-demo"], &[]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        assert!(!preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert_eq!(preview.batches[0].creates.len(), 1);

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        let records = fx.store.get_all_targets().unwrap();
        for key in ["agent_a", "agent_b"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.tool == key && record.status == "ok"),
                "no ok record for {key}: {records:?}"
            );
        }
        let entries: Vec<_> = fs::read_dir(fx.home.join(".agents/skills"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries, vec![fx.home.join(".agents/skills/demo")]);
    }

    /// G2: removing takes the records and the directory entry with it.
    #[test]
    fn removing_deletes_every_record_and_the_directory_entry() {
        let fx = fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["agent_a".to_string(), "agent_b".to_string()],
            true,
            false,
        )
        .unwrap();
        let backend = backend(&fx);
        let batch = shared_batch(&[], &["skill-demo"]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        assert_eq!(preview.batches[0].removes.len(), 1);
        assert!(preview.batches[0].removes[0].safe);
        assert!(!preview.batches[0].notes.is_empty(), "the preserved note");

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        assert!(fx.store.get_all_targets().unwrap().is_empty());
        assert!(!fx.home.join(".agents/skills/demo").exists());
    }

    /// G3: something else in the way blocks the plan.
    #[test]
    fn a_foreign_directory_blocks_the_preview() {
        let fx = fixture();
        let occupied = fx.home.join(".agents/skills/demo");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join("notes.txt"), "someone else's files").unwrap();
        let backend = backend(&fx);

        let preview = backend.preview(&[shared_batch(&["skill-demo"], &[])]);

        assert!(preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert!(!preview.batches[0].conflicts.is_empty());
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    use app_lib::core::skill_store::ScenarioRecord;

    /// The fixture, plus the preset "Web" holding `demo`.
    fn preset_fixture() -> Fx {
        let fx = fixture();
        fx.store
            .insert_scenario(&ScenarioRecord {
                id: "preset-web".to_string(),
                name: "Web".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        fx.store
            .add_skill_to_scenario("preset-web", "skill-demo")
            .unwrap();
        fx
    }

    fn request(deploy: bool, targets: &[&str]) -> PresetRequest {
        PresetRequest {
            preset_id: "preset-web".to_string(),
            deploy,
            targets: targets.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn audit_actions(fx: &Fx) -> Vec<String> {
        fx.store
            .list_audit(None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect()
    }

    /// R4: one shared directory, one entry on disk, a record for every
    /// member, and the preset's own audit action.
    #[test]
    fn a_preset_deploy_records_every_member_under_its_own_action() {
        let fx = preset_fixture();
        let backend = backend(&fx);
        let request = request(true, &["agent_a"]);

        let preview = backend.preset_preview(&request);
        assert_eq!(preview.batches.len(), 1);
        assert!(!preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert_eq!(
            preview.batches[0].creates,
            vec![("demo".to_string(), fx.home.join(".agents/skills/demo"))]
        );

        let outcome = backend.preset_execute(&request, false);

        assert_eq!(outcome.failed, None);
        assert_eq!(
            outcome.done,
            vec![("agent_a".to_string(), "skill-demo".to_string())]
        );
        let records = fx.store.get_all_targets().unwrap();
        for key in ["agent_a", "agent_b"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.tool == key && record.status == "ok"),
                "no ok record for {key}: {records:?}"
            );
        }
        let entries: Vec<_> = fs::read_dir(fx.home.join(".agents/skills"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries, vec![fx.home.join(".agents/skills/demo")]);
        let actions = audit_actions(&fx);
        assert_eq!(actions.len(), 2, "{actions:?}");
        assert!(actions.iter().all(|action| action == "deploy_preset"));
    }

    #[test]
    fn a_preset_undeploy_takes_the_records_and_the_entry_with_it() {
        let fx = preset_fixture();
        let backend = backend(&fx);
        backend
            .preset_execute(&request(true, &["agent_a"]), false)
            .failed
            .is_none()
            .then_some(())
            .expect("deployed");
        let request = request(false, &["agent_a"]);

        let preview = backend.preset_preview(&request);
        let batch = &preview.batches[0];
        assert_eq!(batch.removes.len(), 1);
        assert!(batch.removes[0].safe);
        assert!(batch.removes[0].path.ends_with("demo"));
        assert!(!batch.notes.is_empty(), "the preserved note");
        assert!(batch.not_deployed.is_empty());

        let outcome = backend.preset_execute(&request, false);

        assert_eq!(outcome.failed, None);
        assert_eq!(
            outcome.done,
            vec![("agent_a".to_string(), "skill-demo".to_string())]
        );
        assert!(fx.store.get_all_targets().unwrap().is_empty());
        assert!(!fx.home.join(".agents/skills/demo").exists());
        let actions = audit_actions(&fx);
        assert_eq!(actions.len(), 4, "{actions:?}");
        assert!(actions[..2]
            .iter()
            .all(|action| action == "undeploy_preset"));
        assert!(actions[2..].iter().all(|action| action == "deploy_preset"));
        assert_eq!(
            fx.store.get_skill_ids_for_scenario("preset-web").unwrap(),
            vec!["skill-demo".to_string()],
            "membership is not the deployment"
        );
    }

    #[test]
    fn a_foreign_directory_blocks_the_preset_preview() {
        let fx = preset_fixture();
        let occupied = fx.home.join(".agents/skills/demo");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join("notes.txt"), "someone else's files").unwrap();
        let backend = backend(&fx);

        let preview = backend.preset_preview(&request(true, &["agent_a"]));

        assert!(preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert!(
            preview.batches[0]
                .conflicts
                .iter()
                .any(|(path, _)| *path == occupied),
            "{:?}",
            preview.batches[0]
        );
        let outcome = backend.preset_execute(&request(true, &["agent_a"]), false);
        assert!(outcome.failed.is_some());
        assert!(fx.store.get_all_targets().unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(occupied.join("notes.txt")).unwrap(),
            "someone else's files"
        );
    }

    /// An empty agent list would mean every installed agent to the API: a
    /// request without a usable target is refused before it.
    #[test]
    fn a_preset_request_without_a_usable_target_is_refused_before_the_api() {
        let fx = preset_fixture();
        let backend = backend(&fx);
        let request = request(true, &[]);

        let preview = backend.preset_preview(&request);
        assert!(preview.batches.is_empty());

        let outcome = backend.preset_execute(&request, false);

        assert!(outcome.failed.is_some());
        assert!(outcome.done.is_empty());
        assert!(fx.store.get_all_targets().unwrap().is_empty());
        assert!(!fx.home.join(".agents/skills/demo").exists());
    }

    // ── M6: the universal `~/.agents/skills` directory ───────────────────────

    /// A home nothing is installed in, with no custom agent: the only
    /// targets are the built-in agents', all of them unavailable.
    fn home_fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        store.set_setting("sync_mode", "copy").unwrap();
        let central = tmp.path().join("central/demo");
        write_skill(&central, "demo");
        store
            .insert_skill(&skill_record("skill-demo", "demo", &central))
            .unwrap();
        Fx {
            _tmp: tmp,
            store,
            home,
        }
    }

    /// Disable every built-in agent but `kept`, so nothing depends on what
    /// the machine running the tests has installed.
    fn disable_all_but(store: &SkillStore, kept: &[&str]) {
        let disabled: Vec<String> = tool_adapters::default_tool_adapters()
            .into_iter()
            .filter(|adapter| !kept.contains(&adapter.key.as_str()))
            .map(|adapter| adapter.key)
            .collect();
        tool_service::set_disabled_tools(store, &disabled).unwrap();
    }

    /// A path override makes an agent count as installed, wherever it points.
    fn point_at(store: &SkillStore, key: &str, dir: &Path) {
        let mut paths = tool_service::get_custom_tool_paths(store);
        paths.insert(key.to_string(), dir.to_string_lossy().to_string());
        tool_service::set_custom_tool_paths(store, &paths).unwrap();
    }

    fn universal(snapshot: &Snapshot) -> &TargetRow {
        snapshot
            .targets
            .iter()
            .find(|target| target.is_universal)
            .expect("the universal row")
    }

    /// The universal row's batch (`cline` is the key its group is filed
    /// under), in the shape the changeset hands the backend.
    fn universal_batch(add: &[&str], remove: &[&str]) -> Batch {
        Batch {
            target_id: "cline".to_string(),
            deploy_keys: vec!["cline".to_string(), "warp".to_string()],
            member_keys: vec!["cline".to_string(), "warp".to_string()],
            add: add.iter().map(|id| id.to_string()).collect(),
            remove: remove.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// U4: Cline and Warp pointing at `~/.agents/skills` make the universal
    /// row listed first and selectable, and a deploy records both keys.
    #[test]
    fn the_universal_directory_is_listed_first_when_an_owner_is_installed() {
        let fx = home_fixture();
        disable_all_but(&fx.store, &["cline", "warp"]);
        point_at(&fx.store, "cline", &fx.home.join(".agents/skills"));
        point_at(&fx.store, "warp", &fx.home.join(".agents/skills"));
        let backend = backend(&fx);

        let snapshot = backend.snapshot().unwrap();

        let order = target_display_order(&snapshot.targets);
        let row = universal(&snapshot);
        assert_eq!(&snapshot.targets[order[0]].id, &row.id, "listed first");
        assert_eq!(row.id, "cline");
        assert_eq!(row.dir_label, "~/.agents/skills");
        assert!(row.selectable);
        assert_eq!(row.unavailable, None);
        let mut owners = row.member_keys.clone();
        owners.sort();
        assert_eq!(owners, ["cline", "warp"]);
        assert!(owners.iter().all(|key| row.deploy_keys.contains(key)));
        assert!(
            row.extra_readers.is_empty(),
            "every other agent is disabled: {:?}",
            row.extra_readers
        );

        let preview = backend.preview(&[universal_batch(&["skill-demo"], &[])]);
        assert!(!preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        let outcome = backend.execute(&ExecutePlan {
            batches: vec![universal_batch(&["skill-demo"], &[])],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None, "{outcome:?}");
        let records = fx.store.get_all_targets().unwrap();
        for key in ["cline", "warp"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.tool == key && record.status == "ok"),
                "no ok record for {key}: {records:?}"
            );
        }
        assert!(fx.home.join(".agents/skills/demo").is_dir());
        assert_eq!(backend.snapshot().unwrap().deployed_count("cline"), 1);
    }

    /// U5: with neither owner installed nor enabled, the row cannot be
    /// selected and says what it needs; it still leads the rows that cannot
    /// be used.
    #[test]
    fn the_universal_directory_needs_an_installed_and_enabled_owner() {
        let fx = home_fixture();
        tool_service::set_disabled_tools(&fx.store, &["cline".to_string(), "warp".to_string()])
            .unwrap();

        let snapshot = backend(&fx).snapshot().unwrap();

        let row = universal(&snapshot);
        assert!(!row.selectable);
        assert!(row.deploy_keys.is_empty());
        assert_eq!(row.unavailable, Some(Unavailable::UniversalNeedsOwner));
        assert!(
            row.member_names.iter().any(|name| name == "Cline")
                && row.member_names.iter().any(|name| name == "Warp"),
            "the names the reason is worded with: {:?}",
            row.member_names
        );
        let selectable = snapshot.targets.iter().filter(|t| t.selectable).count();
        let order = target_display_order(&snapshot.targets);
        assert_eq!(
            &snapshot.targets[order[selectable]].id, &row.id,
            "first among the rows that cannot be used"
        );

        // Nothing to deploy with: a batch for it is refused before anything
        // could be written, by the guard against an empty agent list.
        let outcome = backend(&fx).execute(&ExecutePlan {
            batches: vec![universal_batch(&["skill-demo"], &[])],
            force_remove_targets: Default::default(),
        });
        // The batch carries keys the row no longer does, so the API is
        // asked with them: it refuses the disabled agents.
        assert!(outcome.failed.is_some(), "{outcome:?}");
        assert!(!fx.home.join(".agents").exists());
    }

    /// Cline and Warp own `~/.agents/skills`; Codex reads it as an extra
    /// directory besides its own `~/.codex/skills`; every other agent is
    /// disabled.
    fn reader_fixture() -> Fx {
        let fx = home_fixture();
        disable_all_but(&fx.store, &["cline", "warp", "codex"]);
        point_at(&fx.store, "cline", &fx.home.join(".agents/skills"));
        point_at(&fx.store, "warp", &fx.home.join(".agents/skills"));
        point_at(&fx.store, "codex", &fx.home.join(".codex/skills"));
        fx
    }

    fn codex_warning() -> Warning {
        Warning::Duplicate(DuplicateWarning {
            skill_id: "skill-demo".to_string(),
            reader_key: "codex".to_string(),
            reader_name: "Codex".to_string(),
            own_target_id: "codex".to_string(),
        })
    }

    fn press(app: &mut App, code: ratatui::crossterm::event::KeyCode) {
        app.on_key(ratatui::crossterm::event::KeyEvent::new(
            code,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
    }

    /// The preview that is open, and what it is about.
    fn preview_of(app: &App) -> (&Preview, &Pending) {
        match &app.modal {
            Some(crate::app::Modal::Preview {
                preview, pending, ..
            }) => (preview, pending),
            other => panic!("no preview open: {other:?}"),
        }
    }

    /// M6 2.5: a plan that puts a skill in `~/.agents/skills` while Codex,
    /// which reads that directory besides its own, has it in `~/.codex/skills`,
    /// warns on the universal batch. A plan that removes Codex's copy on the
    /// way leaves one copy, so it says nothing.
    #[test]
    fn a_skill_a_reader_would_load_twice_is_warned_about() {
        let fx = reader_fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["codex".to_string()],
            true,
            false,
        )
        .unwrap();
        let backend = backend(&fx);
        let snapshot = backend.snapshot().unwrap();
        let row = universal(&snapshot);
        assert_eq!(row.extra_readers, vec!["Codex".to_string()]);

        let preview = backend.preview(&[universal_batch(&["skill-demo"], &[])]);

        assert_eq!(preview.batches[0].warnings, vec![codex_warning()]);

        // Codex's own copy goes in the same plan: one copy is left, nothing
        // to warn about, and the removal is planned on Codex's batch.
        let codex = Batch {
            target_id: "codex".to_string(),
            deploy_keys: vec!["codex".to_string()],
            member_keys: vec!["codex".to_string()],
            add: Vec::new(),
            remove: vec!["skill-demo".to_string()],
        };
        let preview = backend.preview(&[universal_batch(&["skill-demo"], &[]), codex]);
        assert!(
            preview.batches[0].warnings.is_empty(),
            "{:?}",
            preview.batches[0]
        );
        assert_eq!(preview.batches[1].removes.len(), 1);

        // The preset preview carries the warning for a deploy, and nothing
        // for an undeploy: it removes, it does not duplicate.
        fx.store
            .insert_scenario(&ScenarioRecord {
                id: "preset-web".to_string(),
                name: "Web".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        fx.store
            .add_skill_to_scenario("preset-web", "skill-demo")
            .unwrap();
        let preview = backend.preset_preview(&request(true, &["cline"]));
        assert_eq!(preview.batches[0].creates.len(), 1);
        assert_eq!(preview.batches[0].warnings, vec![codex_warning()]);

        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["cline".to_string(), "warp".to_string()],
            true,
            false,
        )
        .unwrap();
        let preview = backend.preset_preview(&request(false, &["cline"]));
        assert!(preview
            .batches
            .iter()
            .all(|batch| batch.warnings.is_empty()));
    }

    /// `D`: the reader's own copy is dropped from the changeset, the preview
    /// is made again with that removal, and the plan that runs leaves the
    /// skill in `~/.agents/skills` alone.
    #[test]
    fn d_drops_the_readers_own_copy_and_the_plan_runs_without_the_duplicate() {
        let fx = reader_fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["codex".to_string()],
            true,
            false,
        )
        .unwrap();
        let mut app = crate::backend::fake::started(Box::new(backend(&fx)), Lang::Zh);
        app.selected_targets = vec!["cline".to_string()];
        app.focus = Pane::Skills;
        press(&mut app, ratatui::crossterm::event::KeyCode::Char(' '));
        press(&mut app, ratatui::crossterm::event::KeyCode::Char('a'));
        let (preview, _) = preview_of(&app);
        assert_eq!(preview.batches[0].duplicates().len(), 1);

        press(&mut app, ratatui::crossterm::event::KeyCode::Char('D'));

        assert_eq!(app.changeset.pending("cline", "skill-demo"), Some(Op::Add));
        assert_eq!(
            app.changeset.pending("codex", "skill-demo"),
            Some(Op::Remove)
        );
        let (preview, pending) = preview_of(&app);
        assert!(matches!(pending, Pending::Changeset(_)));
        assert!(
            preview
                .batches
                .iter()
                .all(|batch| batch.duplicates().is_empty()),
            "nothing is loaded twice any more: {:?}",
            preview.batches
        );
        let codex = preview
            .batches
            .iter()
            .find(|batch| batch.target_id == "codex")
            .expect("Codex's batch, with the removal");
        assert_eq!(codex.removes.len(), 1);

        press(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let job = app.take_job().expect("Enter queues the execution");
        app.run_job(job);

        assert!(
            !fx.home.join(".codex/skills/demo").exists(),
            "Codex's own copy is gone"
        );
        assert!(
            fx.home.join(".agents/skills/demo").is_dir(),
            "loaded from the universal directory alone"
        );
        assert!(app.changeset.is_empty());
    }
}
