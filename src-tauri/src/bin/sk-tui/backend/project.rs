//! Project mode: one workspace's directory groups, and the copies that live
//! in them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_lib::commands::projects::{self as project_cmd, ProjectAgentTargetDto};
use app_lib::core::skill_store::{ProjectRecord, SkillStore};
use app_lib::core::tool_service::{self, ToolInfo};
use app_lib::core::workspace_ops;

use super::{
    conflicts_of, display_path, library_label, library_rows, load_last_targets, merged_keys,
    preset_batches, presets, project_write_mode, record_error, resolve_targets, save_last_targets,
    settings_key, sync_mode, target_label, unavailable, Backend, Batch, BatchPreview,
    EnableRequest, ExecutePlan, ImportAction, ImportDone, ImportPlan, ImportRequest, ModeInfo,
    Outcome, PlannedRemoval, PresetRequest, Preview, Warning, DEPLOY_OPTIONS, NO_AGENTS,
};
use crate::model::{DeployedCell, LinkKind, ProjectOnlyRow, Snapshot, TargetRow, Unavailable};
use crate::universal;

pub struct ProjectBackend {
    store: Arc<SkillStore>,
    record: ProjectRecord,
    mode: ModeInfo,
}

impl ProjectBackend {
    pub fn new(store: Arc<SkillStore>, record: ProjectRecord, via_ancestor: bool) -> Self {
        let mode = ModeInfo::Project {
            record: record.clone(),
            via_ancestor,
        };
        Self {
            store,
            record,
            mode,
        }
    }
}

impl Backend for ProjectBackend {
    fn mode(&self) -> &ModeInfo {
        &self.mode
    }

    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        let store = self.store.as_ref();
        let record = &self.record;

        let groups = project_cmd::project_agent_groups(store, record);
        let rows = project_cmd::get_project_agent_targets_internal(store, record.id.clone())?;
        let infos = tool_service::list_tool_info(store);
        // One entry per copy, including the ones in a `*-disabled` slot.
        let variants = project_cmd::get_project_skills_internal(store, record.id.clone())?;

        let mut targets: Vec<TargetRow> = groups
            .iter()
            .map(|group| {
                let row = rows.iter().find(|row| row.key == group.key);
                let installed = row.is_some_and(|row| row.installed);
                let enabled = row.is_some_and(|row| row.enabled);
                let dir = PathBuf::from(&group.skills_root);
                TargetRow {
                    id: group.key.clone(),
                    dir_label: dir_label(&dir, Path::new(&record.path)),
                    dir,
                    member_keys: group.shared_by.clone(),
                    member_names: group
                        .shared_by
                        .iter()
                        .map(|key| member_name(key, &infos, row))
                        .collect(),
                    // The project API folds every agent of a directory into
                    // the group, so one key deploys for all of them.
                    deploy_keys: vec![group.key.clone()],
                    installed,
                    enabled,
                    selectable: installed && enabled,
                    unavailable: unavailable(installed, enabled),
                    is_universal: false,
                    extra_readers: Vec::new(),
                    category: category_of(&group.key, &infos),
                }
            })
            .collect();
        // M6: `.agents/skills` is read by convention, so writing it does not
        // depend on which of its readers this machine has. It is selectable
        // with none of them detected; readers the user disabled still refuse.
        let universal_id = universal::project_universal(Path::new(&record.path), &targets);
        if let Some(target) = targets
            .iter_mut()
            .find(|target| Some(&target.id) == universal_id.as_ref())
        {
            target.is_universal = true;
            target.selectable = target.enabled;
            target.unavailable = if target.enabled {
                None
            } else {
                Some(Unavailable::Disabled)
            };
        }

        let library = store.get_all_skills()?;
        let tags = store.get_tags_map()?;
        let skills = library_rows(&library, &tags, &targets, |skill, target| {
            variants
                .iter()
                .find(|variant| {
                    variant.agent == target.id
                        && variant.center_skill_id.as_deref() == Some(skill.id.as_str())
                })
                .map(|variant| DeployedCell {
                    path: PathBuf::from(&variant.path),
                    relative_path: Some(variant.relative_path.clone()),
                    sync_status: Some(variant.sync_status.clone()),
                    enabled: variant.enabled,
                    link: LinkKind::classify(
                        Path::new(&variant.path),
                        Path::new(&skill.central_path),
                    ),
                })
        });

        let project_only = variants
            .iter()
            .filter(|variant| !variant.in_center)
            .map(|variant| ProjectOnlyRow {
                name: variant.name.clone(),
                description: variant.description.clone(),
                tags: variant.tags.clone(),
                relative_path: variant.relative_path.clone(),
                target_id: variant.agent.clone(),
                path: PathBuf::from(&variant.path),
            })
            .collect();

        Ok(Snapshot {
            sync_mode: sync_mode(store)?,
            targets,
            skills,
            project_only,
            presets: presets(store)?,
            library_label: library_label(),
        })
    }

    fn preview(&self, batches: &[Batch]) -> Preview {
        let store = self.store.as_ref();
        let snapshot = self.snapshot().ok();
        let infos = tool_service::list_tool_info(store);
        let configured = store.get_setting("sync_mode").ok().flatten();
        Preview {
            batches: batches
                .iter()
                .map(|batch| {
                    self.preview_batch(
                        store,
                        batch,
                        snapshot.as_ref(),
                        &infos,
                        configured.as_deref(),
                    )
                })
                .collect(),
        }
    }

    fn execute(&self, plan: &ExecutePlan) -> Outcome {
        let store = self.store.as_ref();
        let mut done: Vec<(String, String)> = Vec::new();
        for batch in &plan.batches {
            // Removals first: a skill that moves from one slot to another must
            // not be refused because its old copy is still in the way.
            if !batch.remove.is_empty() {
                let force = plan.force_remove_targets.contains(&batch.target_id);
                match workspace_ops::undeploy_from_project(
                    store,
                    &self.record.id,
                    &batch.remove,
                    None,
                    &batch.deploy_keys,
                    force,
                    false,
                ) {
                    Ok(report) => {
                        for id in &batch.remove {
                            let name = skill_name(store, id);
                            if !report.not_deployed.contains(&name) {
                                done.push((batch.target_id.clone(), id.clone()));
                            }
                        }
                    }
                    Err(err) => return failed(done, batch, err),
                }
            }
            if !batch.add.is_empty() {
                match workspace_ops::deploy_to_project_with(
                    store,
                    &self.record.id,
                    &batch.add,
                    None,
                    &batch.deploy_keys,
                    false,
                    DEPLOY_OPTIONS,
                ) {
                    Ok(report) => {
                        for id in &batch.add {
                            let name = skill_name(store, id);
                            let created = report
                                .targets
                                .iter()
                                .any(|target| target.skill == name && target.result == "created");
                            if created {
                                done.push((batch.target_id.clone(), id.clone()));
                            }
                        }
                    }
                    Err(err) => return failed(done, batch, err),
                }
            }
        }
        Outcome {
            done,
            failed: None,
            preserved: Vec::new(),
        }
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    fn preset_preview(&self, req: &PresetRequest) -> Preview {
        let store = self.store.as_ref();
        let snapshot = self.snapshot().ok();
        let infos = tool_service::list_tool_info(store);
        let configured = store.get_setting("sync_mode").ok().flatten();
        let targets = resolve_targets(snapshot.as_ref(), &req.targets);
        let mut preview = Preview {
            batches: preset_batches(&targets, &req.targets, |target| {
                project_write_mode(&target.member_keys, configured.as_deref(), &infos)
            }),
        };
        let Some(snapshot) = snapshot else {
            preview.fail_all("could not read the current state");
            return preview;
        };
        let rows = request_rows(req, &snapshot);
        // One call for every target, like `projects deploy --agent a --agent
        // b`: the keys of the directory groups, merged.
        let agents = merged_keys(&rows, |target| &target.deploy_keys);
        if agents.is_empty() {
            // An empty list would mean "every agent" to the API. `App` refuses
            // before asking; this is the belt to that brace.
            preview.fail_all(NO_AGENTS);
            return preview;
        }

        if req.deploy {
            match workspace_ops::deploy_to_project_with(
                store,
                &self.record.id,
                &[],
                Some(&req.preset_id),
                &agents,
                true,
                DEPLOY_OPTIONS,
            ) {
                Ok(report) => split_deploy_report(&mut preview, &report.targets),
                // One conflict refuses the whole batch, and a refused report
                // names nothing else. Plan each target on its own, so the
                // preview says which targets are clear and which are not.
                Err(err) if conflicts_of(&err).is_some() => {
                    for batch in &mut preview.batches {
                        let Some(target) = rows.iter().find(|target| target.id == batch.target_id)
                        else {
                            continue;
                        };
                        match workspace_ops::deploy_to_project_with(
                            store,
                            &self.record.id,
                            &[],
                            Some(&req.preset_id),
                            &target.deploy_keys,
                            true,
                            DEPLOY_OPTIONS,
                        ) {
                            Ok(report) => fill_deploy_batch(batch, &report.targets),
                            Err(err) => record_error(batch, err),
                        }
                    }
                }
                Err(err) => preview.fail_all(format!("{err:#}")),
            }
            for batch in &mut preview.batches {
                note_universal_links(Some(&snapshot), batch);
            }
            return preview;
        }

        let skill_ids = match store.get_skill_ids_for_scenario(&req.preset_id) {
            Ok(ids) => ids,
            Err(err) => {
                preview.fail_all(format!("{err:#}"));
                return preview;
            }
        };
        if skill_ids.is_empty() {
            preview.fail_all(preset_empty(store, &req.preset_id));
            return preview;
        }
        match project_cmd::plan_project_undeploy(store, &self.record.id, &skill_ids, &agents) {
            Ok(plan) => {
                for batch in &mut preview.batches {
                    batch.removes.extend(
                        plan.iter()
                            .filter(|removal| removal.agent == batch.target_id)
                            .map(removal_of),
                    );
                    // Members with no copy on this target: listed, as for a
                    // single skill in M4.
                    for id in &skill_ids {
                        if !plan.iter().any(|removal| {
                            removal.agent == batch.target_id && &removal.skill_id == id
                        }) {
                            batch.not_deployed.push(skill_name(store, id));
                        }
                    }
                }
            }
            Err(err) => preview.fail_all(format!("{err:#}")),
        }
        preview
    }

    fn preset_execute(&self, req: &PresetRequest, force_remove: bool) -> Outcome {
        let store = self.store.as_ref();
        let snapshot = match self.snapshot() {
            Ok(snapshot) => snapshot,
            Err(err) => return failed_whole(format!("{err:#}")),
        };
        let agents = merged_keys(&request_rows(req, &snapshot), |target| &target.deploy_keys);
        if agents.is_empty() {
            return failed_whole(NO_AGENTS.to_string());
        }
        // The calls the preview dry-ran, for real. A refusal refuses the whole
        // batch, before anything is written.
        let run = if req.deploy {
            workspace_ops::deploy_to_project_with(
                store,
                &self.record.id,
                &[],
                Some(&req.preset_id),
                &agents,
                false,
                DEPLOY_OPTIONS,
            )
            .map(|report| (report, "created"))
        } else {
            workspace_ops::undeploy_from_project(
                store,
                &self.record.id,
                &[],
                Some(&req.preset_id),
                &agents,
                force_remove,
                false,
            )
            .map(|report| (report, "removed"))
        };
        match run {
            Ok((report, result)) => Outcome {
                done: report
                    .targets
                    .iter()
                    .filter(|target| target.result == result)
                    .map(|target| {
                        (
                            target.agent.clone(),
                            member_id(store, &req.preset_id, &target.skill),
                        )
                    })
                    .collect(),
                failed: None,
                preserved: Vec::new(),
            },
            Err(err) => failed_whole(format!("{err:#}")),
        }
    }

    fn set_skill_enabled(&self, request: &EnableRequest) -> Result<(), String> {
        // The desktop app's own switch: a rename within the workspace,
        // refused when something else sits in the way.
        project_cmd::toggle_project_skill_internal(
            self.store.as_ref(),
            self.record.id.clone(),
            request.relative_path.clone(),
            request.target_id.clone(),
            request.enable,
        )
        .map_err(|err| err.to_string())
    }

    fn plan_import(&self, request: &ImportRequest) -> Result<ImportPlan, String> {
        // The dry run decides; the refusal it would meet without `force`
        // is kept, since that is what the user is asked to override.
        let plan = project_cmd::plan_project_import(
            self.store.as_ref(),
            &self.record.id,
            &request.relative_path,
            &request.target_id,
        )
        .map_err(|err| err.to_string())?;
        let refusal = project_cmd::project_import_refusal(&plan, false).map(|err| err.to_string());
        Ok(ImportPlan {
            action: import_action(&plan.action),
            name: plan.name,
            central_path: plan.central_path,
            refusal,
        })
    }

    fn run_import(&self, request: &ImportRequest, force: bool) -> Result<ImportDone, String> {
        // Takes the library's lock itself, and plans again under it.
        let done = project_cmd::import_project_skill_to_center_internal(
            self.store.as_ref(),
            self.record.id.clone(),
            request.relative_path.clone(),
            request.target_id.clone(),
            force,
        )
        .map_err(|err| err.to_string())?;
        Ok(ImportDone {
            action: import_action(&done.action),
            name: done.name,
            central_path: done.central_path,
        })
    }

    fn load_last_targets(&self) -> Vec<String> {
        load_last_targets(self.store.as_ref(), &settings_key(&self.mode))
    }

    fn save_last_targets(&self, target_ids: &[String]) {
        save_last_targets(self.store.as_ref(), &settings_key(&self.mode), target_ids);
    }
}

fn import_action(action: &project_cmd::ProjectImportAction) -> ImportAction {
    use project_cmd::ProjectImportAction as Lib;
    match action {
        Lib::Create => ImportAction::Create,
        Lib::Unchanged => ImportAction::Unchanged,
        Lib::Overwrite => ImportAction::Overwrite,
    }
}

impl ProjectBackend {
    fn preview_batch(
        &self,
        store: &SkillStore,
        batch: &Batch,
        snapshot: Option<&Snapshot>,
        infos: &[tool_service::ToolInfo],
        configured_mode: Option<&str>,
    ) -> BatchPreview {
        let target = snapshot.and_then(|snapshot| snapshot.target(&batch.target_id));
        let mut preview = BatchPreview {
            target_id: batch.target_id.clone(),
            target_label: target
                .map(target_label)
                .unwrap_or_else(|| batch.target_id.clone()),
            write_mode: project_write_mode(&batch.member_keys, configured_mode, infos),
            ..BatchPreview::default()
        };

        if !batch.add.is_empty() {
            match workspace_ops::deploy_to_project_with(
                store,
                &self.record.id,
                &batch.add,
                None,
                &batch.deploy_keys,
                true,
                DEPLOY_OPTIONS,
            ) {
                Ok(report) => fill_deploy_batch(&mut preview, &report.targets),
                Err(err) => record_error(&mut preview, err),
            }
            note_universal_links(snapshot, &mut preview);
        }

        if !batch.remove.is_empty() {
            match project_cmd::plan_project_undeploy(
                store,
                &self.record.id,
                &batch.remove,
                &batch.deploy_keys,
            ) {
                Ok(plan) => {
                    preview.removes.extend(plan.iter().map(removal_of));
                    // The plan is the authority on what a removal would touch,
                    // so what it does not list is not deployed here.
                    for id in &batch.remove {
                        if !plan.iter().any(|removal| &removal.skill_id == id) {
                            preview.not_deployed.push(skill_name(store, id));
                        }
                    }
                }
                Err(err) => record_error(&mut preview, anyhow::Error::new(err)),
            }
        }

        preview
    }
}

/// The rows a preset request names, in request order.
fn request_rows<'a>(req: &PresetRequest, snapshot: &'a Snapshot) -> Vec<&'a TargetRow> {
    resolve_targets(Some(snapshot), &req.targets)
        .into_iter()
        .flatten()
        .collect()
}

/// Sort one dry run over several directory groups into the batch of each
/// group: the report carries the group's key as `agent`.
fn split_deploy_report(preview: &mut Preview, targets: &[workspace_ops::ProjectTargetReport]) {
    for batch in &mut preview.batches {
        fill_deploy_batch(batch, targets);
    }
}

/// Put what a dry run says about one directory group on that group's batch.
fn fill_deploy_batch(batch: &mut BatchPreview, targets: &[workspace_ops::ProjectTargetReport]) {
    for target in targets
        .iter()
        .filter(|target| target.agent == batch.target_id)
    {
        match target.result.as_str() {
            "would_create" => batch
                .creates
                .push((target.skill.clone(), PathBuf::from(&target.path))),
            "already_deployed" => batch.already.push(target.skill.clone()),
            _ => {}
        }
    }
}

/// What a planned copy would take away, in the shape the preview shows.
fn removal_of(removal: &project_cmd::ProjectRemovalTarget) -> PlannedRemoval {
    PlannedRemoval {
        skill_id: removal.skill_id.clone(),
        skill: removal.skill.clone(),
        path: PathBuf::from(&removal.path),
        sync_status: Some(removal.sync_status.clone()),
        safe: removal.safe,
    }
}

/// The id of the preset member a report line names. Names are not unique,
/// but `Outcome::done` only counts pairs, so the first member of that name
/// will do; a skill that is gone from the library keeps its name.
fn member_id(store: &SkillStore, preset_id: &str, name: &str) -> String {
    store
        .get_skills_for_scenario(preset_id)
        .ok()
        .and_then(|skills| {
            skills
                .into_iter()
                .find(|skill| skill.name == name)
                .map(|skill| skill.id)
        })
        .unwrap_or_else(|| name.to_string())
}

/// M6: a universal directory that would get links says so (#653). Antigravity
/// reads `.agents/skills` but loads only copies, so these links are for the
/// other readers; the directory is written as links precisely when no usable
/// Antigravity is around, which is what the write mode already says.
fn note_universal_links(snapshot: Option<&Snapshot>, batch: &mut BatchPreview) {
    let Some(target) = snapshot.and_then(|snapshot| snapshot.target(&batch.target_id)) else {
        return;
    };
    let antigravity_reads = target
        .member_keys
        .iter()
        .any(|key| key == app_lib::core::sync_engine::ANTIGRAVITY);
    if target.is_universal
        && antigravity_reads
        && !batch.creates.is_empty()
        && batch.write_mode == crate::model::SyncModeLabel::Symlink
    {
        batch.warnings.push(Warning::UniversalLinks);
    }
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

fn failed(done: Vec<(String, String)>, batch: &Batch, err: anyhow::Error) -> Outcome {
    Outcome {
        done,
        failed: Some((batch.target_id.clone(), format!("{err:#}"))),
        preserved: Vec::new(),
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

/// The display name of a library skill, or its id when the record is gone.
fn skill_name(store: &SkillStore, id: &str) -> String {
    store
        .get_skill_by_id(id)
        .ok()
        .flatten()
        .map(|skill| skill.name)
        .unwrap_or_else(|| id.to_string())
}

/// The directory relative to the workspace; a linked workspace's root is the
/// workspace itself, which has no relative form worth showing.
fn dir_label(dir: &Path, workspace: &Path) -> String {
    match dir.strip_prefix(workspace) {
        Ok(relative) if !relative.as_os_str().is_empty() => display_path(relative),
        _ => display_path(dir),
    }
}

fn member_name(key: &str, infos: &[ToolInfo], row: Option<&ProjectAgentTargetDto>) -> String {
    if let Some(info) = infos.iter().find(|info| info.key == key) {
        return info.display_name.clone();
    }
    // A linked workspace is filed under an agent the adapter list may not
    // carry; its row still knows the name.
    row.filter(|row| row.key == key)
        .map(|row| row.display_name.clone())
        .unwrap_or_else(|| key.to_string())
}

fn category_of(key: &str, infos: &[ToolInfo]) -> app_lib::core::tool_adapters::ToolCategory {
    infos
        .iter()
        .find(|info| info.key == key)
        .map(|info| info.category)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;

    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{self, CustomToolDef, ToolCategory, UNIVERSAL_SKILLS_DIR};
    use app_lib::core::workspace_ops;
    use tempfile::{tempdir, TempDir};

    use crate::model::{target_display_order, Cell, SyncModeLabel, Unavailable};

    struct Fx {
        tmp: TempDir,
        store: Arc<SkillStore>,
        record: ProjectRecord,
        repo: PathBuf,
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

    /// An installed agent (a path override counts as installed) that reads
    /// `relative` in a workspace.
    fn custom_agent(tmp: &TempDir, key: &str, display_name: &str, relative: &str) -> CustomToolDef {
        CustomToolDef {
            key: key.to_string(),
            display_name: display_name.to_string(),
            skills_dir: tmp.path().join(key).to_string_lossy().to_string(),
            project_relative_skills_dir: Some(relative.to_string()),
            category: ToolCategory::Coding,
            icon: None,
        }
    }

    /// A store with a custom agent whose project directory is `.test/skills`,
    /// one library skill `demo`, and one registered workspace.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let central = tmp.path().join("central/demo");
        fixture_in(tmp, central)
    }

    /// The same, with `demo` under the library directory of an isolated
    /// library: what the import tests need, since the library's metadata is
    /// written next to its skills. The caller takes [`LIBRARY`] first.
    fn library_fixture() -> (Fx, LibraryGuard) {
        let tmp = tempdir().unwrap();
        let library = LibraryGuard::new(tmp.path().join("center"));
        let central = central_repo::skills_dir().join("demo");
        (fixture_in(tmp, central), library)
    }

    fn fixture_in(tmp: TempDir, central: PathBuf) -> Fx {
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        tool_service::set_custom_tools(
            &store,
            &[custom_agent(
                &tmp,
                "test_agent",
                "Test Agent",
                ".test/skills",
            )],
        )
        .unwrap();

        write_skill(&central, "demo");
        store
            .insert_skill(&skill_record("skill-demo", "demo", &central))
            .unwrap();

        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        project_cmd::add_project_internal(&store, repo.to_string_lossy().to_string()).unwrap();
        let repo = dunce::canonicalize(&repo).unwrap();
        let record = store.get_all_projects().unwrap().remove(0);
        Fx {
            tmp,
            store,
            record,
            repo,
        }
    }

    fn deploy(fx: &Fx) {
        workspace_ops::deploy_to_project(
            &fx.store,
            &fx.record.id,
            &["demo".to_string()],
            None,
            &["test_agent".to_string()],
            false,
        )
        .unwrap();
    }

    fn snapshot(fx: &Fx) -> Snapshot {
        ProjectBackend::new(fx.store.clone(), fx.record.clone(), false)
            .snapshot()
            .unwrap()
    }

    impl Fx {
        fn backend(&self) -> ProjectBackend {
            backend(self)
        }

        fn snapshot(&self) -> Snapshot {
            snapshot(self)
        }
    }

    #[test]
    fn a_deployed_skill_is_an_in_sync_cell_on_a_selectable_target() {
        let fx = fixture();
        deploy(&fx);

        let snapshot = fx.snapshot();

        let target = snapshot
            .targets
            .iter()
            .find(|target| target.dir_label == ".test/skills")
            .expect("the .test/skills row");
        assert!(target.selectable);
        assert_eq!(target.unavailable, None);
        assert_eq!(target.deploy_keys, vec!["test_agent".to_string()]);
        assert_eq!(target.member_names, vec!["Test Agent".to_string()]);

        let demo = snapshot
            .skills
            .iter()
            .find(|skill| skill.name == "demo")
            .expect("the library skill");
        let cell = demo
            .cells
            .get(&target.id)
            .and_then(Cell::deployed)
            .expect("demo is deployed");
        assert_eq!(cell.sync_status.as_deref(), Some("in_sync"));
        assert!(cell.enabled);
        assert_eq!(snapshot.deployed_count(&target.id), 1);
    }

    #[test]
    fn a_workspace_skill_outside_the_library_is_listed_on_its_own() {
        let fx = fixture();
        deploy(&fx);
        write_skill(&fx.repo.join(".test/skills/local-only"), "local-only");

        let snapshot = fx.snapshot();

        let local = snapshot
            .project_only
            .iter()
            .find(|row| row.name == "local-only")
            .expect("the workspace-only skill");
        assert_eq!(local.target_id, "test_agent");
        assert_eq!(local.relative_path, "local-only");
        assert_eq!(snapshot.project_only.len(), 1);
    }

    #[test]
    fn building_a_snapshot_writes_nothing() {
        let fx = fixture();
        deploy(&fx);
        let skills_dir = fx.repo.join(".test/skills");
        let before = fs::read_dir(&skills_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        let projects = fx.store.get_all_projects().unwrap().len();

        let _ = snapshot(&fx);

        let after = fs::read_dir(&skills_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(after, before);
        assert_eq!(fx.store.get_all_projects().unwrap().len(), projects);
    }

    // ── M4: preview and execute ────────────────────────────────────────────

    fn backend(fx: &Fx) -> ProjectBackend {
        ProjectBackend::new(fx.store.clone(), fx.record.clone(), false)
    }

    fn batch(target_id: &str, add: &[&str], remove: &[&str]) -> Batch {
        Batch {
            target_id: target_id.to_string(),
            deploy_keys: vec![target_id.to_string()],
            member_keys: vec![target_id.to_string()],
            add: add.iter().map(|id| id.to_string()).collect(),
            remove: remove.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// An app over the real backend, as once the event loop has drawn its
    /// first frame and read the snapshot.
    fn app(fx: &Fx) -> crate::app::App {
        crate::backend::fake::started(Box::new(backend(fx)), crate::i18n::Lang::Zh)
    }

    fn press(app: &mut crate::app::App, code: ratatui::crossterm::event::KeyCode) {
        app.on_key(ratatui::crossterm::event::KeyEvent::new(
            code,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
    }

    /// Queue the current skill for the selected targets and open the preview.
    fn toggle_and_preview(app: &mut crate::app::App) {
        app.focus = crate::app::Pane::Skills;
        press(app, ratatui::crossterm::event::KeyCode::Char(' '));
        press(app, ratatui::crossterm::event::KeyCode::Char('a'));
    }

    /// P1: the default sync mode writes a link into the library copy.
    #[test]
    fn deploying_writes_a_link_to_the_library_copy() {
        let fx = fixture();
        let backend = fx.backend();
        let batch = batch("test_agent", &["skill-demo"], &[]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        let expected = fx.repo.join(".test/skills/demo");
        assert!(
            preview.batches[0]
                .creates
                .iter()
                .any(|(skill, path)| skill == "demo" && *path == expected),
            "{:?}",
            preview.batches[0].creates
        );
        assert!(!preview.batches[0].is_blocked());

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        assert_eq!(
            outcome.done,
            vec![("test_agent".to_string(), "skill-demo".to_string())]
        );
        let central =
            dunce::canonicalize(fx.store.get_all_skills().unwrap()[0].central_path.clone())
                .unwrap();
        #[cfg(unix)]
        assert_eq!(
            app_lib::core::sync_engine::classify_target(&expected, Some(&central)).unwrap(),
            app_lib::core::sync_engine::TargetState::LinkToSource
        );
        let snapshot = fx.snapshot();
        let cell = snapshot.skills[0]
            .cells
            .get("test_agent")
            .and_then(Cell::deployed)
            .expect("demo is deployed");
        assert_eq!(cell.path, expected);
    }

    /// P2: `sync_mode = "copy"` writes a real directory with the same content.
    #[test]
    fn deploying_in_copy_mode_writes_a_real_directory() {
        let fx = fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        let backend = fx.backend();
        let batch = batch("test_agent", &["skill-demo"], &[]);

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        let copy = fx.repo.join(".test/skills/demo");
        assert!(copy.is_dir());
        assert!(!fs::symlink_metadata(&copy)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            fs::read_to_string(copy.join("SKILL.md")).unwrap(),
            fs::read_to_string(
                PathBuf::from(&fx.store.get_all_skills().unwrap()[0].central_path).join("SKILL.md")
            )
            .unwrap()
        );
    }

    /// A directory that is not a skill at all: no `SKILL.md`, so the scan
    /// does not recognize it and the plan has to call it a conflict.
    fn write_foreign_dir(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("notes.txt"), "someone else's files").unwrap();
    }

    /// P3: something else in the way blocks the plan and nothing is written.
    #[test]
    fn a_foreign_directory_blocks_the_preview_and_nothing_is_written() {
        let fx = fixture();
        let occupied = fx.repo.join(".test/skills/demo");
        write_foreign_dir(&occupied);
        let backend = fx.backend();

        let preview = backend.preview(&[batch("test_agent", &["skill-demo"], &[])]);

        assert!(preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert!(
            preview.batches[0]
                .conflicts
                .iter()
                .any(|(path, _)| path == &occupied),
            "{:?}",
            preview.batches[0].conflicts
        );
        assert_eq!(
            fs::read_to_string(occupied.join("notes.txt")).unwrap(),
            "someone else's files"
        );
    }

    /// P4: an edited copy is only removed when the removal is forced.
    #[test]
    fn an_edited_copy_is_refused_until_the_removal_is_forced() {
        let fx = fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        deploy(&fx);
        let copy = fx.repo.join(".test/skills/demo");
        fs::write(copy.join("SKILL.md"), "---\nname: demo\n---\n# edited\n").unwrap();
        let backend = fx.backend();
        let batch = batch("test_agent", &[], &["skill-demo"]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        assert!(!preview.batches[0].removes[0].safe);

        let refused = backend.execute(&ExecutePlan {
            batches: vec![batch.clone()],
            force_remove_targets: Default::default(),
        });
        assert!(refused.failed.is_some(), "{refused:?}");
        assert!(copy.exists(), "the edited copy survives a refused removal");

        let forced = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: ["test_agent".to_string()].into_iter().collect(),
        });
        assert_eq!(forced.failed, None);
        assert!(!copy.exists());
    }

    /// P5: a batch that fails after the preview leaves the earlier one done
    /// and its own entries pending.
    #[test]
    fn a_failing_second_batch_keeps_its_changes_pending() {
        let fx = fixture();
        set_two_agents(&fx);
        let mut app = app(&fx);
        app.selected_targets = vec!["agent_a".to_string(), "agent_b".to_string()];
        toggle_and_preview(&mut app);

        // The conflict appears after the preview, so execution has to
        // re-plan and refuse the second batch.
        write_foreign_dir(&fx.repo.join(".b/skills/demo"));
        press(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let job = app.take_job().expect("Enter queues the execution");
        app.run_job(job);

        assert!(
            fx.repo.join(".a/skills/demo").exists(),
            "the first batch ran"
        );
        assert_eq!(
            fs::read_to_string(fx.repo.join(".b/skills/demo/notes.txt")).unwrap(),
            "someone else's files"
        );
        assert_eq!(
            app.changeset.pending("agent_a", "skill-demo"),
            None,
            "what took effect is dropped"
        );
        assert_eq!(
            app.changeset.pending("agent_b", "skill-demo"),
            Some(crate::changeset::Op::Add),
            "what did not is kept for a retry"
        );
    }

    /// Replace the fixture's agent by two: `.a/skills` and `.b/skills`.
    fn set_two_agents(fx: &Fx) {
        tool_service::set_custom_tools(
            &fx.store,
            &[
                custom_agent(&fx.tmp, "agent_a", "Agent A", ".a/skills"),
                custom_agent(&fx.tmp, "agent_b", "Agent B", ".b/skills"),
            ],
        )
        .unwrap();
    }

    /// P6: a successful execution remembers the selected targets.
    #[test]
    fn a_successful_execution_remembers_the_selected_targets() {
        let fx = fixture();
        let mut app = app(&fx);
        app.selected_targets = vec!["test_agent".to_string()];
        toggle_and_preview(&mut app);
        press(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let job = app.take_job().expect("Enter queues the execution");
        app.run_job(job);

        let stored = fx
            .store
            .get_setting(&format!("project_last_used_export_agents:{}", fx.record.id))
            .unwrap()
            .expect("the setting was written");
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&stored).unwrap(),
            vec!["test_agent".to_string()]
        );
    }

    /// A blocked plan is not executable: Enter does nothing, and `s` runs only
    /// the batches that are clear.
    #[test]
    fn a_blocked_preview_only_executes_the_clear_batches() {
        let fx = fixture();
        set_two_agents(&fx);
        write_foreign_dir(&fx.repo.join(".b/skills/demo"));
        let mut app = app(&fx);
        app.selected_targets = vec!["agent_a".to_string(), "agent_b".to_string()];
        toggle_and_preview(&mut app);

        press(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        assert!(
            app.take_job().is_none(),
            "Enter on a blocked plan writes nothing"
        );

        press(&mut app, ratatui::crossterm::event::KeyCode::Char('s'));
        let job = app.take_job().expect("s queues the clear batches");
        app.run_job(job);

        assert!(
            fx.repo.join(".a/skills/demo").exists(),
            "the clear batch ran"
        );
        assert_eq!(
            fs::read_to_string(fx.repo.join(".b/skills/demo/notes.txt")).unwrap(),
            "someone else's files",
            "the blocked batch wrote nothing"
        );
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    use app_lib::core::skill_store::ScenarioRecord;

    /// Two directory groups (`.a/skills` and `.b/skills`), the library skills
    /// `one` and `two`, and the preset "Web" holding both.
    struct Pfx {
        /// Kept for its lifetime: the workspace and the library live in it.
        _tmp: TempDir,
        store: Arc<SkillStore>,
        record: ProjectRecord,
        repo: PathBuf,
        preset_id: String,
    }

    fn preset_fixture() -> Pfx {
        let fx = fixture();
        set_two_agents(&fx);
        for name in ["one", "two"] {
            let central = fx.tmp.path().join("central").join(name);
            write_skill(&central, name);
            fx.store
                .insert_skill(&skill_record(&format!("skill-{name}"), name, &central))
                .unwrap();
        }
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
            .add_skill_to_scenario("preset-web", "skill-one")
            .unwrap();
        fx.store
            .add_skill_to_scenario("preset-web", "skill-two")
            .unwrap();
        Pfx {
            _tmp: fx.tmp,
            store: fx.store,
            record: fx.record,
            repo: fx.repo,
            preset_id: "preset-web".to_string(),
        }
    }

    impl Pfx {
        fn copy(&self, target: &str, skill: &str) -> PathBuf {
            self.repo.join(format!(
                ".{}/skills/{skill}",
                target.trim_start_matches("agent_")
            ))
        }

        fn request(&self, deploy: bool, targets: &[&str]) -> PresetRequest {
            PresetRequest {
                preset_id: self.preset_id.clone(),
                deploy,
                targets: targets.iter().map(|id| id.to_string()).collect(),
            }
        }

        fn backend(&self) -> ProjectBackend {
            ProjectBackend::new(self.store.clone(), self.record.clone(), false)
        }

        fn snapshot(&self) -> Snapshot {
            self.backend().snapshot().unwrap()
        }
    }

    /// R1: one call over two targets creates both skills on each, and the
    /// preview splits them the same way.
    #[test]
    fn a_preset_deploys_to_every_selected_target_in_one_call() {
        let fx = preset_fixture();
        let backend = fx.backend();
        let request = fx.request(true, &["agent_a", "agent_b"]);

        let preview = backend.preset_preview(&request);

        assert_eq!(preview.batches.len(), 2);
        assert!(!preview.batches.iter().any(|batch| batch.is_blocked()));
        for (batch, target) in preview.batches.iter().zip(["a", "b"]) {
            assert_eq!(batch.creates.len(), 2, "{batch:?}");
            for (skill, path) in &batch.creates {
                assert_eq!(*path, fx.copy(target, skill), "{batch:?}");
            }
        }

        let outcome = backend.preset_execute(&request, false);

        assert_eq!(outcome.failed, None);
        assert_eq!(outcome.done.len(), 4);
        for target in ["a", "b"] {
            for skill in ["one", "two"] {
                assert!(
                    fx.copy(target, skill).is_dir(),
                    "{}",
                    fx.copy(target, skill).display()
                );
            }
        }
        let snapshot = fx.snapshot();
        for target in ["agent_a", "agent_b"] {
            assert_eq!(snapshot.deployed_count(target), 2, "{target}");
        }
        let audits: Vec<String> = fx
            .store
            .list_audit(None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        assert_eq!(audits, vec!["deploy"; 4]);
    }

    /// R2: one directory in the way on one target blocks the batch, and a
    /// batch that is run anyway is refused as a whole: nothing is written on
    /// the clear target either.
    #[test]
    fn a_conflict_on_one_target_blocks_the_whole_preset_batch() {
        let fx = preset_fixture();
        let occupied = fx.copy("b", "one");
        write_foreign_dir(&occupied);
        let backend = fx.backend();
        let request = fx.request(true, &["agent_a", "agent_b"]);

        let preview = backend.preset_preview(&request);

        let clear = &preview.batches[0];
        assert_eq!(clear.target_id, "agent_a");
        assert!(!clear.is_blocked(), "the clear target still shows its plan");
        assert_eq!(clear.creates.len(), 2);
        let blocked = &preview.batches[1];
        assert_eq!(blocked.target_id, "agent_b");
        assert!(blocked.is_blocked());
        assert!(
            blocked.conflicts.iter().any(|(path, _)| *path == occupied),
            "{blocked:?}"
        );

        let outcome = backend.preset_execute(&request, false);

        assert!(outcome.failed.is_some(), "{outcome:?}");
        assert!(outcome.done.is_empty());
        assert!(
            !fx.repo.join(".a/skills/one").exists(),
            "the clear target was not written"
        );
        assert!(!fx.repo.join(".a").exists());
        assert_eq!(
            fs::read_to_string(occupied.join("notes.txt")).unwrap(),
            "someone else's files"
        );
        assert!(fx.store.list_audit(None).unwrap().is_empty());
    }

    /// R3: an undeploy takes the copies and leaves the preset's membership
    /// alone; it does not touch which preset is active.
    #[test]
    fn an_undeploy_removes_the_copies_and_leaves_the_preset_alone() {
        let fx = preset_fixture();
        let backend = fx.backend();
        fx.store.set_setting("active_scenario", "other").unwrap();
        backend
            .preset_execute(&fx.request(true, &["agent_a", "agent_b"]), false)
            .failed
            .is_none()
            .then_some(())
            .expect("the deploy went through");
        let request = fx.request(false, &["agent_a", "agent_b"]);

        let preview = backend.preset_preview(&request);

        assert_eq!(preview.batches.len(), 2);
        for (batch, target) in preview.batches.iter().zip(["a", "b"]) {
            assert_eq!(batch.removes.len(), 2, "{batch:?}");
            assert!(batch.removes.iter().all(|removal| removal.safe));
            for removal in &batch.removes {
                assert_eq!(removal.path, fx.copy(target, &removal.skill));
            }
            assert!(batch.not_deployed.is_empty());
        }

        let outcome = backend.preset_execute(&request, false);

        assert_eq!(outcome.failed, None);
        assert_eq!(outcome.done.len(), 4);
        for target in ["a", "b"] {
            for skill in ["one", "two"] {
                assert!(!fx.copy(target, skill).exists());
            }
        }
        let mut members = fx.store.get_skill_ids_for_scenario(&fx.preset_id).unwrap();
        members.sort();
        assert_eq!(
            members,
            vec!["skill-one".to_string(), "skill-two".to_string()]
        );
        assert_eq!(
            fx.store.get_setting("active_scenario").unwrap().as_deref(),
            Some("other")
        );
        let snapshot = fx.snapshot();
        assert_eq!(snapshot.deployed_count("agent_a"), 0);
        assert_eq!(snapshot.deployed_count("agent_b"), 0);
        // Newest first: the four undeploys of this call, then the deploys.
        let actions: Vec<String> = fx
            .store
            .list_audit(None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        assert_eq!(actions.len(), 8);
        assert!(actions[..4].iter().all(|action| action == "undeploy"));
        assert!(actions[4..].iter().all(|action| action == "deploy"));
    }

    /// A member with no copy on a target is listed as not deployed there, and
    /// the undeploy runs for the rest.
    #[test]
    fn an_undeploy_lists_the_members_a_target_does_not_have() {
        let fx = preset_fixture();
        let backend = fx.backend();
        backend
            .preset_execute(&fx.request(true, &["agent_a", "agent_b"]), false)
            .failed
            .is_none()
            .then_some(())
            .unwrap();
        // `one` was removed from agent_a by hand.
        workspace_ops::undeploy_from_project(
            &fx.store,
            &fx.record.id,
            &["skill-one".to_string()],
            None,
            &["agent_a".to_string()],
            false,
            false,
        )
        .unwrap();
        let request = fx.request(false, &["agent_a", "agent_b"]);

        let preview = backend.preset_preview(&request);

        let a = &preview.batches[0];
        assert_eq!(a.removes.len(), 1);
        assert_eq!(a.removes[0].skill, "two");
        assert_eq!(a.not_deployed, vec!["one".to_string()]);
        let b = &preview.batches[1];
        assert_eq!(b.removes.len(), 2);
        assert!(b.not_deployed.is_empty());

        let outcome = backend.preset_execute(&request, false);

        assert_eq!(outcome.failed, None);
        assert_eq!(outcome.done.len(), 3);
        assert!(!fx.copy("a", "two").exists());
        assert!(!fx.copy("b", "one").exists());
        assert!(!fx.copy("b", "two").exists());
    }

    /// An edited copy is the same second confirmation as for one skill: the
    /// batch is refused without `force`, and removed with it.
    #[test]
    fn an_edited_copy_blocks_the_preset_undeploy_until_it_is_forced() {
        let fx = preset_fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        let backend = fx.backend();
        backend
            .preset_execute(&fx.request(true, &["agent_a", "agent_b"]), false)
            .failed
            .is_none()
            .then_some(())
            .unwrap();
        let edited = fx.copy("b", "one");
        fs::write(
            edited.join("SKILL.md"),
            "---\\nname: one\\n---\\n# edited\\n",
        )
        .unwrap();
        let request = fx.request(false, &["agent_a", "agent_b"]);

        let preview = backend.preset_preview(&request);
        let unsafe_removals: Vec<&str> = preview
            .batches
            .iter()
            .flat_map(|batch| batch.unsafe_removals())
            .map(|removal| removal.skill.as_str())
            .collect();
        assert_eq!(
            unsafe_removals,
            vec!["one"],
            "only the edited copy, on agent_b"
        );

        let refused = backend.preset_execute(&request, false);
        assert!(refused.failed.is_some(), "{refused:?}");
        assert!(refused.done.is_empty());
        assert!(fx.copy("a", "one").exists(), "the whole batch was refused");
        assert!(edited.exists());

        let forced = backend.preset_execute(&request, true);
        assert_eq!(forced.failed, None);
        assert_eq!(forced.done.len(), 4);
        assert!(!edited.exists());
        assert!(!fx.copy("a", "two").exists());
    }

    /// The guard against an empty agent list: a request without targets is
    /// refused before the API, which would read it as "every agent".
    #[test]
    fn a_preset_request_without_targets_is_refused_before_the_api() {
        let fx = preset_fixture();
        let backend = fx.backend();
        let request = fx.request(true, &[]);

        let preview = backend.preset_preview(&request);

        assert!(preview.batches.is_empty());
        let outcome = backend.preset_execute(&request, false);
        assert!(outcome.failed.is_some());
        assert!(outcome.done.is_empty());
        assert!(!fx.repo.join(".a").exists());
        assert!(!fx.repo.join(".b").exists());
    }

    // ── M7 O1: enable and disable ───────────────────────────────────────────

    /// `e`, `y`: the copy moves to the disabled slot, the snapshot says so,
    /// and `e`, `y` again brings it back. The whole way through the app,
    /// the way a user does it.
    #[test]
    fn e_moves_a_copy_to_the_disabled_slot_and_back() {
        let fx = fixture();
        deploy(&fx);
        let mut app = app(&fx);
        app.focus = crate::app::Pane::Skills;
        // The universal directory is listed first (M6); the copy is on the
        // custom agent's directory.
        app.selected_targets = vec!["test_agent".to_string()];
        let enabled = fx.repo.join(".test/skills/demo");
        let disabled = fx.repo.join(".test/skills-disabled/demo");
        let cell = |snapshot: &Snapshot| {
            snapshot.skills[0]
                .cells
                .get("test_agent")
                .and_then(Cell::deployed)
                .map(|cell| (cell.enabled, cell.relative_path.clone()))
                .expect("demo is deployed")
        };
        assert_eq!(cell(&fx.snapshot()), (true, Some("demo".to_string())));

        press(&mut app, ratatui::crossterm::event::KeyCode::Char('e'));
        assert!(matches!(
            app.modal,
            Some(crate::app::Modal::ConfirmToggle { .. })
        ));
        assert!(disabled_path_absent(&disabled));
        press(&mut app, ratatui::crossterm::event::KeyCode::Char('y'));
        let job = app.take_job().expect("y queues the move");
        app.run_job(job);

        assert!(app.modal.is_none(), "{:?}", app.modal);
        assert!(!enabled.exists(), "the copy left the skills directory");
        assert!(disabled.is_dir(), "and sits in the disabled one");
        assert!(!cell(&fx.snapshot()).0, "in the disabled slot");
        assert_eq!(
            app.status.clone().map(|status| status.text),
            Some("已禁用 demo".to_string())
        );

        // And back.
        press(&mut app, ratatui::crossterm::event::KeyCode::Char('e'));
        match &app.modal {
            Some(crate::app::Modal::ConfirmToggle { request, .. }) => assert!(request.enable),
            other => panic!("{other:?}"),
        }
        press(&mut app, ratatui::crossterm::event::KeyCode::Char('y'));
        let job = app.take_job().expect("y queues the move");
        app.run_job(job);

        assert!(enabled.is_dir());
        assert!(!disabled.exists());
        assert!(cell(&fx.snapshot()).0, "back in the skills directory");
        assert_eq!(
            app.status.map(|status| status.text),
            Some("已启用 demo".to_string())
        );
        // The workspace was not re-registered or otherwise written beyond
        // the two moves: the library copy is where it was.
        assert!(fx.tmp.path().join("central/demo/SKILL.md").is_file());
    }

    fn disabled_path_absent(path: &std::path::Path) -> bool {
        !path.exists()
    }

    /// A refusal is the library's message: a copy that is not there.
    #[test]
    fn a_move_the_library_refuses_is_its_message_in_the_status_line() {
        let fx = fixture();
        deploy(&fx);
        let backend = fx.backend();
        let request = EnableRequest {
            target_id: "test_agent".to_string(),
            skill_id: "skill-demo".to_string(),
            relative_path: "demo".to_string(),
            enable: true,
        };
        // Enabled already, with nothing in the disabled slot: a no-op...
        backend.set_skill_enabled(&request).unwrap();
        // ...but a copy that is nowhere is not found, in the library's words.
        let request = EnableRequest {
            relative_path: "gone".to_string(),
            ..request
        };
        let err = backend.set_skill_enabled(&request).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    // ── M7 O2: import a workspace-only skill ────────────────────────────────

    /// The library under a temporary directory for one test. sk-tui's tests
    /// cannot use the lib's `cfg(test)` override, and importing writes the
    /// library, so this goes through the runtime override the CLI uses. The
    /// setting is process-wide: tests that move the library take [`LIBRARY`]
    /// first, so they do not move it under each other.
    static LIBRARY: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct LibraryGuard(PathBuf);

    impl LibraryGuard {
        fn new(path: PathBuf) -> Self {
            central_repo::set_runtime_base_dir_override(Some(path.clone()));
            Self(path)
        }
    }

    impl Drop for LibraryGuard {
        fn drop(&mut self) {
            central_repo::set_runtime_base_dir_override(None);
        }
    }

    use app_lib::core::central_repo;

    /// `G`, `i`, Enter: a skill that only exists in the workspace becomes a
    /// library skill, its copy is the deployment of that skill (in sync), and
    /// the pane no longer lists it as workspace-only.
    #[test]
    fn i_imports_a_workspace_only_skill_into_the_library() {
        let _serial = LIBRARY.lock().unwrap_or_else(|err| err.into_inner());
        let (fx, library) = library_fixture();
        deploy(&fx);
        write_skill(&fx.repo.join(".test/skills/local-only"), "local-only");
        let mut app = app(&fx);
        app.selected_targets = vec!["test_agent".to_string()];
        app.focus = crate::app::Pane::Skills;
        assert_eq!(fx.snapshot().project_only.len(), 1);
        assert!(fx
            .store
            .get_all_skills()
            .unwrap()
            .iter()
            .all(|s| s.name != "local-only"));

        press(&mut app, ratatui::crossterm::event::KeyCode::Char('G'));
        assert_eq!(
            app.current_project_only()
                .map(|row| row.relative_path.as_str()),
            Some("local-only")
        );
        press(&mut app, ratatui::crossterm::event::KeyCode::Char('i'));
        match &app.modal {
            Some(crate::app::Modal::ImportPreview { plan, .. }) => {
                assert_eq!(plan.action, ImportAction::Create);
                assert_eq!(plan.name, "local-only");
                assert!(!plan.needs_force(), "{plan:?}");
            }
            other => panic!("{other:?}"),
        }
        assert!(
            fx.store
                .get_all_skills()
                .unwrap()
                .iter()
                .all(|s| s.name != "local-only"),
            "planning writes nothing"
        );
        assert_eq!(
            fx.store
                .list_audit(None)
                .unwrap()
                .iter()
                .filter(|e| e.action == "import")
                .count(),
            0
        );

        press(&mut app, ratatui::crossterm::event::KeyCode::Enter);
        let job = app.take_job().expect("Enter queues the import");
        app.run_job(job);

        assert!(app.modal.is_none(), "{:?}", app.modal);
        let skills = fx.store.get_all_skills().unwrap();
        let imported = skills
            .iter()
            .find(|skill| skill.name == "local-only")
            .expect("in the library");
        let central = PathBuf::from(&imported.central_path);
        assert_eq!(
            central,
            library.0.join("skills").join("local-only"),
            "under the library directory"
        );
        assert!(central.join("SKILL.md").is_file());
        assert_eq!(imported.source_type, "local");
        assert!(
            fx.store
                .list_audit(None)
                .unwrap()
                .iter()
                .any(|entry| entry.action == "import"),
            "audited, as the desktop app's import is"
        );

        let snapshot = fx.snapshot();
        assert!(snapshot.project_only.is_empty(), "no longer workspace-only");
        let row = snapshot
            .skills
            .iter()
            .find(|skill| skill.name == "local-only")
            .expect("a library skill now");
        let cell = row
            .cells
            .get("test_agent")
            .and_then(Cell::deployed)
            .expect("the same copy, now a deployment");
        assert_eq!(cell.sync_status.as_deref(), Some("in_sync"));
        assert!(cell.enabled);
        let status = app.status.clone().expect("what was done");
        assert_eq!(
            status.text,
            format!("已导入 local-only：{}", imported.central_path)
        );
        // The workspace copy itself did not move.
        assert!(fx.repo.join(".test/skills/local-only/SKILL.md").is_file());
    }

    /// A copy that differs from the library's is an overwrite: planned with
    /// the library's refusal, refused without `force`, run with it.
    #[test]
    fn an_import_that_overwrites_is_planned_with_the_refusal_and_needs_force() {
        let _serial = LIBRARY.lock().unwrap_or_else(|err| err.into_inner());
        let (fx, library) = library_fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        deploy(&fx);
        let copy = fx.repo.join(".test/skills/demo");
        fs::write(copy.join("SKILL.md"), "---\nname: demo\n---\n# edited\n").unwrap();
        let backend = fx.backend();
        let request = ImportRequest {
            target_id: "test_agent".to_string(),
            relative_path: "demo".to_string(),
        };

        let plan = backend.plan_import(&request).unwrap();

        assert_eq!(plan.action, ImportAction::Overwrite);
        assert!(
            plan.refusal
                .as_deref()
                .is_some_and(|r| r.contains("Refusing")),
            "{plan:?}"
        );
        assert!(plan
            .central_path
            .as_deref()
            .is_some_and(|p| p.ends_with("demo")));
        let library_file = library.0.join("skills/demo/SKILL.md");
        let before = fs::read_to_string(&library_file).unwrap();

        let refused = backend.run_import(&request, false).unwrap_err();
        assert!(refused.contains("Refusing"), "{refused}");
        assert_eq!(
            fs::read_to_string(&library_file).unwrap(),
            before,
            "a refused import writes nothing"
        );

        let done = backend.run_import(&request, true).unwrap();
        assert_eq!(done.action, ImportAction::Overwrite);
        assert_eq!(
            done.central_path.as_deref().map(PathBuf::from),
            Some(library.0.join("skills/demo"))
        );
        assert!(fs::read_to_string(&library_file)
            .unwrap()
            .contains("# edited"));
    }

    /// A plan the library refuses, before anything: its message, as it is.
    #[test]
    fn a_plan_the_library_refuses_is_its_message() {
        let _serial = LIBRARY.lock().unwrap_or_else(|err| err.into_inner());
        let (fx, _library) = library_fixture();
        let request = ImportRequest {
            target_id: "test_agent".to_string(),
            relative_path: "not-there".to_string(),
        };

        let err = fx.backend().plan_import(&request).unwrap_err();

        assert!(err.contains("not found"), "{err}");
        let err = fx.backend().run_import(&request, false).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    // ── M6: the universal `.agents/skills` directory ─────────────────────────

    /// The snapshot's row for `.agents/skills`: the group of every built-in
    /// agent that reads it, none of which the fixture installs.
    fn universal_row(snapshot: &Snapshot) -> &TargetRow {
        snapshot
            .targets
            .iter()
            .find(|target| target.is_universal)
            .expect("the universal row")
    }

    fn universal_batch(target: &TargetRow) -> Batch {
        Batch {
            target_id: target.id.clone(),
            deploy_keys: vec![target.id.clone()],
            member_keys: target.member_keys.clone(),
            add: vec!["skill-demo".to_string()],
            remove: Vec::new(),
        }
    }

    fn execute(backend: &ProjectBackend, batch: Batch) -> Outcome {
        backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        })
    }

    /// U3: `.agents/skills` is listed first and selectable although no agent
    /// that reads it is installed, and a deploy lands in
    /// `<repo>/.agents/skills`. The CLI's call, without the option, still
    /// refuses the directory when no reader is detected.
    #[test]
    fn the_universal_directory_is_selectable_and_deployable_without_a_reader() {
        let fx = fixture();
        let snapshot = fx.snapshot();
        let universal = universal_row(&snapshot);
        assert_eq!(universal.dir, fx.repo.join(".agents/skills"));
        assert_eq!(universal.dir_label, ".agents/skills");
        assert!(universal.member_keys.contains(&"warp".to_string()));
        assert!(universal.member_keys.contains(&"antigravity".to_string()));
        assert!(universal.selectable);
        assert_eq!(universal.unavailable, None);
        assert!(
            universal.extra_readers.is_empty(),
            "project mode lists the readers it has"
        );
        // First in the pane, whatever this machine has installed.
        let order = target_display_order(&snapshot.targets);
        assert_eq!(&snapshot.targets[order[0]].id, &universal.id);

        if !universal.installed {
            let err = workspace_ops::deploy_to_project(
                &fx.store,
                &fx.record.id,
                &["demo".to_string()],
                None,
                &[universal.id.clone()],
                true,
            )
            .unwrap_err();
            assert!(format!("{err:#}").contains("not installed"), "{err}");
        }

        let backend = fx.backend();
        let preview = backend.preview(std::slice::from_ref(&universal_batch(universal)));
        assert!(!preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert_eq!(preview.batches[0].creates.len(), 1);
        let outcome = execute(&backend, universal_batch(universal));

        assert_eq!(outcome.failed, None, "{outcome:?}");
        assert_eq!(
            outcome.done,
            vec![(universal.id.clone(), "skill-demo".to_string())]
        );
        assert!(fx.repo.join(".agents/skills/demo/SKILL.md").is_file());
        let after = fx.snapshot();
        assert_eq!(after.deployed_count(&universal.id), 1);
    }

    /// Readers the user disabled refuse the directory, option or not: the
    /// row cannot be selected and a deploy through the backend is refused.
    #[test]
    fn a_universal_directory_whose_readers_are_disabled_is_not_selectable() {
        let fx = fixture();
        let readers: Vec<String> = tool_adapters::default_tool_adapters()
            .into_iter()
            .filter(|adapter| adapter.project_relative_skills_dir() == UNIVERSAL_SKILLS_DIR)
            .map(|adapter| adapter.key)
            .collect();
        tool_service::set_disabled_tools(&fx.store, &readers).unwrap();
        let snapshot = fx.snapshot();
        let universal = universal_row(&snapshot);
        assert!(!universal.selectable);
        assert_eq!(universal.unavailable, Some(Unavailable::Disabled));

        let outcome = execute(&fx.backend(), universal_batch(universal));

        let (_, message) = outcome.failed.expect("refused");
        assert!(message.contains("disabled"), "{message}");
        assert!(outcome.done.is_empty());
        assert!(!fx.repo.join(".agents").exists());
    }

    /// M6 2.4: with no usable Antigravity around, `.agents/skills` gets the
    /// configured links, and the preview says Antigravity would not load
    /// them. With Antigravity usable the plan is copies, and nothing is said.
    #[test]
    fn the_preview_warns_about_the_links_antigravity_would_not_load() {
        let fx = fixture();
        tool_service::set_disabled_tools(&fx.store, &["antigravity".to_string()]).unwrap();
        let snapshot = fx.snapshot();
        let preview = fx
            .backend()
            .preview(std::slice::from_ref(&universal_batch(universal_row(
                &snapshot,
            ))));
        assert_eq!(preview.batches[0].write_mode, SyncModeLabel::Symlink);
        assert_eq!(preview.batches[0].warnings, vec![Warning::UniversalLinks]);

        // Usable: a path override counts as installed, and it is enabled again.
        tool_service::set_disabled_tools(&fx.store, &[]).unwrap();
        let global = fx.tmp.path().join("antigravity-global");
        tool_service::set_custom_tool_paths(
            &fx.store,
            &HashMap::from([(
                "antigravity".to_string(),
                global.to_string_lossy().to_string(),
            )]),
        )
        .unwrap();
        let snapshot = fx.snapshot();
        let preview = fx
            .backend()
            .preview(std::slice::from_ref(&universal_batch(universal_row(
                &snapshot,
            ))));
        assert_eq!(preview.batches[0].write_mode, SyncModeLabel::Copy);
        assert!(
            preview.batches[0].warnings.is_empty(),
            "{:?}",
            preview.batches[0]
        );

        // Another directory's links are nobody's problem.
        let plain = batch("test_agent", &["skill-demo"], &[]);
        let preview = fx.backend().preview(std::slice::from_ref(&plain));
        assert!(preview.batches[0].warnings.is_empty());
    }

    /// The preset preview says the same thing, on the universal directory's
    /// batch only, and only when something is created there.
    #[test]
    fn a_preset_deploy_into_the_universal_directory_carries_the_link_warning() {
        let fx = preset_fixture();
        tool_service::set_disabled_tools(&fx.store, &["antigravity".to_string()]).unwrap();
        let backend = fx.backend();
        let universal = universal_row(&fx.snapshot()).id.clone();

        let preview = backend.preset_preview(&fx.request(true, &[&universal, "agent_a"]));

        let universal_batch = preview
            .batches
            .iter()
            .find(|batch| batch.target_id == universal)
            .unwrap();
        assert_eq!(universal_batch.creates.len(), 2);
        assert_eq!(universal_batch.warnings, vec![Warning::UniversalLinks]);
        assert!(
            preview
                .batches
                .iter()
                .filter(|batch| batch.target_id == "agent_a")
                .all(|batch| batch.warnings.is_empty()),
            "another directory's links are nobody's problem: {:?}",
            preview.batches
        );

        // Deployed for real, into `.agents/skills`.
        backend
            .preset_execute(&fx.request(true, &[&universal]), false)
            .failed
            .is_none()
            .then_some(())
            .expect("deployed");
        assert!(fx.repo.join(".agents/skills/one").exists());
        // An undeploy creates nothing, so it has nothing to say.
        let preview = backend.preset_preview(&fx.request(false, &[&universal]));
        assert!(preview
            .batches
            .iter()
            .all(|batch| batch.warnings.is_empty()));
    }
}
