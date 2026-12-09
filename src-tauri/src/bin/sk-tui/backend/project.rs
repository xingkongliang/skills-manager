//! Project mode: one workspace's directory groups, and the copies that live
//! in them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_lib::commands::projects::{self as project_cmd, ProjectAgentTargetDto};
use app_lib::core::skill_store::{ProjectRecord, SkillStore};
use app_lib::core::tool_service::{self, ToolInfo};
use app_lib::core::workspace_ops;

use super::{
    conflicts_of, display_path, library_rows, load_last_targets, presets, project_write_mode,
    save_last_targets, settings_key, sync_mode, unavailable, Backend, Batch, BatchPreview,
    ExecutePlan, ModeInfo, Outcome, PlannedRemoval, Preview,
};
use crate::model::{DeployedCell, LinkKind, ProjectOnlyRow, Snapshot, TargetRow};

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

        let targets: Vec<TargetRow> = groups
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
                match workspace_ops::deploy_to_project(
                    store,
                    &self.record.id,
                    &batch.add,
                    None,
                    &batch.deploy_keys,
                    false,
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

    fn load_last_targets(&self) -> Vec<String> {
        load_last_targets(self.store.as_ref(), &settings_key(&self.mode))
    }

    fn save_last_targets(&self, target_ids: &[String]) {
        save_last_targets(self.store.as_ref(), &settings_key(&self.mode), target_ids);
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
                .map(|target| {
                    format!(
                        "{}  ({})",
                        target.dir_label,
                        target.member_names.join(" / ")
                    )
                })
                .unwrap_or_else(|| batch.target_id.clone()),
            write_mode: project_write_mode(&batch.member_keys, configured_mode, infos),
            ..BatchPreview::default()
        };

        if !batch.add.is_empty() {
            match workspace_ops::deploy_to_project(
                store,
                &self.record.id,
                &batch.add,
                None,
                &batch.deploy_keys,
                true,
            ) {
                Ok(report) => {
                    for target in report.targets {
                        match target.result.as_str() {
                            "would_create" => preview
                                .creates
                                .push((target.skill, PathBuf::from(target.path))),
                            "already_deployed" => preview.already.push(target.skill),
                            _ => {}
                        }
                    }
                }
                Err(err) => record_error(&mut preview, err),
            }
        }

        if !batch.remove.is_empty() {
            match project_cmd::plan_project_undeploy(
                store,
                &self.record.id,
                &batch.remove,
                &batch.deploy_keys,
            ) {
                Ok(plan) => {
                    for removal in &plan {
                        preview.removes.push(PlannedRemoval {
                            skill_id: removal.skill_id.clone(),
                            skill: removal.skill.clone(),
                            path: PathBuf::from(&removal.path),
                            sync_status: Some(removal.sync_status.clone()),
                            safe: removal.safe,
                        });
                    }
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

fn record_error(preview: &mut BatchPreview, err: anyhow::Error) {
    match conflicts_of(&err) {
        Some(conflicts) => preview.conflicts.extend(conflicts),
        None => preview.error = Some(format!("{err:#}")),
    }
}

fn failed(done: Vec<(String, String)>, batch: &Batch, err: anyhow::Error) -> Outcome {
    Outcome {
        done,
        failed: Some((batch.target_id.clone(), format!("{err:#}"))),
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
    use std::fs;

    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{CustomToolDef, ToolCategory};
    use app_lib::core::workspace_ops;
    use tempfile::{tempdir, TempDir};

    use crate::model::Cell;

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

    /// A store with a custom agent whose project directory is `.test/skills`,
    /// one library skill `demo`, and one registered workspace.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        tool_service::set_custom_tools(
            &store,
            &[CustomToolDef {
                key: "test_agent".to_string(),
                display_name: "Test Agent".to_string(),
                skills_dir: tmp
                    .path()
                    .join("agent-skills")
                    .to_string_lossy()
                    .to_string(),
                project_relative_skills_dir: Some(".test/skills".to_string()),
                category: ToolCategory::Coding,
                icon: None,
            }],
        )
        .unwrap();

        let central = tmp.path().join("central/demo");
        write_skill(&central, "demo");
        store
            .insert_skill(&SkillRecord {
                id: "skill-demo".to_string(),
                name: "demo".to_string(),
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
            })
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

    #[test]
    fn a_deployed_skill_is_an_in_sync_cell_on_a_selectable_target() {
        let fx = fixture();
        deploy(&fx);

        let snapshot = snapshot(&fx);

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

        let snapshot = snapshot(&fx);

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

    fn app(fx: &Fx) -> crate::app::App {
        crate::app::App::new(Box::new(backend(fx)), crate::i18n::Lang::Zh).expect("snapshot")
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
        let backend = backend(&fx);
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
        let snapshot = snapshot(&fx);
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
        let backend = backend(&fx);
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
        let backend = backend(&fx);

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
        let backend = backend(&fx);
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
        tool_service::set_custom_tools(
            &fx.store,
            &[
                CustomToolDef {
                    key: "agent_a".to_string(),
                    display_name: "Agent A".to_string(),
                    skills_dir: fx.tmp.path().join("a").to_string_lossy().to_string(),
                    project_relative_skills_dir: Some(".a/skills".to_string()),
                    category: ToolCategory::Coding,
                    icon: None,
                },
                CustomToolDef {
                    key: "agent_b".to_string(),
                    display_name: "Agent B".to_string(),
                    skills_dir: fx.tmp.path().join("b").to_string_lossy().to_string(),
                    project_relative_skills_dir: Some(".b/skills".to_string()),
                    category: ToolCategory::Coding,
                    icon: None,
                },
            ],
        )
        .unwrap();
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
        tool_service::set_custom_tools(
            &fx.store,
            &[
                CustomToolDef {
                    key: "agent_a".to_string(),
                    display_name: "Agent A".to_string(),
                    skills_dir: fx.tmp.path().join("a").to_string_lossy().to_string(),
                    project_relative_skills_dir: Some(".a/skills".to_string()),
                    category: ToolCategory::Coding,
                    icon: None,
                },
                CustomToolDef {
                    key: "agent_b".to_string(),
                    display_name: "Agent B".to_string(),
                    skills_dir: fx.tmp.path().join("b").to_string_lossy().to_string(),
                    project_relative_skills_dir: Some(".b/skills".to_string()),
                    category: ToolCategory::Coding,
                    icon: None,
                },
            ],
        )
        .unwrap();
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
}
