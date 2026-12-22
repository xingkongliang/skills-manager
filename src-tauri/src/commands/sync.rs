use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::core::{error::AppError, scenario_service, skill_store::SkillStore, sync_engine};

/// Sync commands fire one call per `(skill, agent)` pair when PresetBar
/// applies a preset from the in-app workspace view. Route through the
/// coalescing refresh so a burst rebuilds the tray at most once per window
/// instead of once per row.
fn schedule_tray_refresh(app: &AppHandle) {
    crate::schedule_tray_refresh(app);
}

fn sync_skill_to_tool_internal(
    store: &SkillStore,
    skill_id: &str,
    tool: &str,
) -> Result<(), AppError> {
    scenario_service::sync_single_skill_to_tool(
        store,
        skill_id,
        tool,
        scenario_service::DeployIntent::Managed,
    )
}

#[tauri::command]
pub async fn sync_skill_to_tool(
    app: AppHandle,
    skill_id: String,
    tool: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let outcome = sync_skill_to_tool_internal(&store, &skill_id, &tool);
        log_sync_outcome(&store, "enable", &skill_id, &tool, outcome.as_ref());
        outcome
    })
    .await?;
    if result.is_ok() {
        schedule_tray_refresh(&app);
    }
    result
}

/// `force` deletes a copy holding content the library lacks; without it such a
/// copy refuses the call with nothing changed.
pub(crate) fn unsync_skill_from_tool_internal(
    store: &SkillStore,
    skill_id: &str,
    tool: &str,
    force: bool,
) -> Result<(), AppError> {
    if !force {
        scenario_service::refuse_edited_copies(store, &[skill_id.into()], &[tool.into()])?;
    }
    let targets = store
        .get_targets_for_skill(skill_id)
        .map_err(AppError::db)?;

    // Toggling a skill off is the GUI twin of `skills undeploy`, so it
    // needs the same protection: the row says we deployed here, but if
    // the user has since replaced our artifact with content of their
    // own, that content is not ours to delete (#363).
    if let Some(target) = targets.iter().find(|t| t.tool == tool) {
        let target_path = PathBuf::from(&target.target_path);
        // Several tools can resolve to one skills directory, so this
        // exact path may still be deployed for another (skill, tool)
        // that is staying. `apply_remove` has this survivor check;
        // without it here, switching agent A off deletes agent B's
        // live deployment.
        // Compared as directory entries, the way deployment pools them: an
        // agent reaching this directory through a symlinked parent still uses it.
        let mut memo = std::collections::HashMap::new();
        let key = scenario_service::ownership_key(&target_path, &mut memo);
        let still_referenced = store
            .get_all_targets()
            .map_err(AppError::db)?
            .into_iter()
            .any(|other| {
                !(other.skill_id == skill_id && other.tool == tool)
                    && scenario_service::ownership_key(Path::new(&other.target_path), &mut memo)
                        == key
            });
        if still_referenced {
            log::debug!(
                "unsync: keeping {} (still referenced by another target)",
                target_path.display()
            );
        } else {
            let source = scenario_service::library_source(store, skill_id);
            let outcome = if force {
                sync_engine::remove_recorded_deployment_anyway(
                    &target_path,
                    &target.mode,
                    source.as_deref(),
                )
            } else {
                sync_engine::remove_recorded_deployment(
                    &target_path,
                    &target.mode,
                    source.as_deref(),
                    &scenario_service::recorded_hashes(&[target]),
                )
            };
            match outcome {
                Ok(true) => {}
                Ok(false) => log::warn!(
                    "unsync: preserving {} — no longer matches its recorded {} deployment; \
                     removing the record only",
                    target_path.display(),
                    target.mode
                ),
                Err(e) => {
                    log::warn!("unsync: failed to remove {}: {e}", target_path.display())
                }
            }
        }
    }

    store.delete_target(skill_id, tool).map_err(AppError::db)
}

/// Taking a skill out of a folder takes it from every agent reading that
/// folder. Without `shared` that is refused with nothing changed: the app asks
/// first. With it the records of the others go too, and the files with the last
/// of them.
fn remove_skill_from_tool(
    store: &SkillStore,
    skill_id: &str,
    tool: &str,
    force: bool,
    shared: bool,
) -> Result<(), AppError> {
    let folders = scenario_service::shared_folders(store, &[skill_id.into()], &[tool.into()])?;
    if let (false, Some(folder)) = (shared, folders.first()) {
        return Err(AppError::invalid_input(format!(
            "{} is also read by {}. Nothing was changed. Refresh and try again",
            folder.path,
            folder.others.join(", ")
        )));
    }
    let mut tools = vec![tool.to_string()];
    tools.extend(folders.into_iter().flat_map(|folder| folder.recorded).map(|row| row.tool));
    if !force {
        scenario_service::refuse_edited_copies(store, &[skill_id.into()], &tools)?;
    }
    for tool in &tools {
        unsync_skill_from_tool_internal(store, skill_id, tool, force)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn unsync_skill_from_tool(
    app: AppHandle,
    skill_id: String,
    tool: String,
    force: Option<bool>,
    shared: Option<bool>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let (force, shared) = (force.unwrap_or(false), shared.unwrap_or(false));
        let outcome = remove_skill_from_tool(&store, &skill_id, &tool, force, shared);
        log_sync_outcome(&store, "disable", &skill_id, &tool, outcome.as_ref());
        outcome
    })
    .await?;
    if result.is_ok() {
        schedule_tray_refresh(&app);
    }
    result
}

pub(crate) fn log_sync_outcome(
    store: &SkillStore,
    action: &str,
    skill_id: &str,
    tool: &str,
    outcome: Result<&(), &AppError>,
) {
    let name = store
        .get_skill_by_id(skill_id)
        .ok()
        .flatten()
        .map(|s| s.name)
        .unwrap_or_default();
    let mut draft = crate::core::audit_log::AuditDraft::new(action)
        .skill(skill_id.to_string(), name)
        .tool(tool.to_string());
    draft = match outcome {
        Ok(_) => draft.ok(),
        Err(e) => draft.fail(e.to_string()),
    };
    store.log_audit(draft);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::skill_store::{ScenarioRecord, SkillRecord, SkillTargetRecord};
    use crate::core::tool_adapters::CustomToolDef;
    use crate::core::{central_repo, sync_metadata, tool_adapters};
    use std::fs;
    use tempfile::tempdir;

    fn sample_skill(id: &str, name: &str, central_path: &std::path::Path) -> SkillRecord {
        SkillRecord {
            id: id.to_string(),
            name: name.to_string(),
            description: None,
            source_type: "import".to_string(),
            source_ref: Some(central_path.to_string_lossy().to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: central_path.to_string_lossy().to_string(),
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

    fn write_skill_dir(base: &std::path::Path, dir_name: &str, marker: &str) -> PathBuf {
        let dir = base.join(dir_name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {dir_name}\n---\n"),
        )
        .unwrap();
        fs::write(dir.join("unique.txt"), marker).unwrap();
        dir
    }

    fn configure_single_custom_tool(store: &SkillStore, target_base: &std::path::Path) {
        let custom_tools = vec![CustomToolDef {
            key: "test_agent".to_string(),
            display_name: "Test Agent".to_string(),
            skills_dir: target_base.to_string_lossy().to_string(),
            project_relative_skills_dir: None,
            category: Default::default(),
            icon: None,
        }];
        store
            .set_setting(
                "custom_tools",
                &serde_json::to_string(&custom_tools).unwrap(),
            )
            .unwrap();
        let disabled_builtin_tools: Vec<String> = tool_adapters::default_tool_adapters()
            .into_iter()
            .map(|adapter| adapter.key)
            .collect();
        store
            .set_setting(
                "disabled_tools",
                &serde_json::to_string(&disabled_builtin_tools).unwrap(),
            )
            .unwrap();
        store.set_setting("sync_mode", "copy").unwrap();
    }

    /// Two agents resolving to one skills directory, which is what makes a
    /// single filesystem object be claimed by several `skill_targets` rows
    /// (the table is unique on `(skill_id, tool)`, not on `target_path`).
    fn configure_two_custom_tools_sharing_a_dir(store: &SkillStore, shared: &std::path::Path) {
        configure_custom_tools(store, &[("agent_a", shared), ("agent_b", shared)]);
    }

    /// Custom agents `(key, skills dir)`, every built-in disabled, copy mode.
    fn configure_custom_tools(store: &SkillStore, tools: &[(&str, &std::path::Path)]) {
        let custom_tools: Vec<CustomToolDef> = tools
            .iter()
            .map(|(key, dir)| CustomToolDef {
                key: key.to_string(),
                display_name: key.to_string(),
                skills_dir: dir.to_string_lossy().to_string(),
                project_relative_skills_dir: None,
                category: Default::default(),
                icon: None,
            })
            .collect();
        store
            .set_setting(
                "custom_tools",
                &serde_json::to_string(&custom_tools).unwrap(),
            )
            .unwrap();
        let disabled_builtin_tools: Vec<String> = tool_adapters::default_tool_adapters()
            .into_iter()
            .map(|adapter| adapter.key)
            .collect();
        store
            .set_setting(
                "disabled_tools",
                &serde_json::to_string(&disabled_builtin_tools).unwrap(),
            )
            .unwrap();
        store.set_setting("sync_mode", "copy").unwrap();
    }

    #[test]
    fn shared_skills_dir_deploys_to_both_agents_in_one_batch() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let source_base = tmp.path().join("central");
        let shared = tmp.path().join("shared-agent-skills");
        fs::create_dir_all(&source_base).unwrap();
        fs::create_dir_all(&shared).unwrap();
        configure_two_custom_tools_sharing_a_dir(&store, &shared);

        let dir = write_skill_dir(&source_base, "shared-skill", "content");
        store
            .insert_skill(&sample_skill("s1", "shared-skill", &dir))
            .unwrap();

        scenario_service::apply_skills_to_tools(
            &store,
            &["s1".to_string()],
            &["agent_a".to_string(), "agent_b".to_string()],
            scenario_service::BatchApplyMode::Add,
        )
        .expect("a shared target directory must not make the second agent refuse");

        assert_eq!(
            fs::read_to_string(shared.join("shared-skill/unique.txt")).unwrap(),
            "content"
        );
        let rows = store.get_targets_for_skill("s1").unwrap();
        assert_eq!(rows.len(), 2, "both agents should be recorded: {rows:?}");
    }

    /// The app used to drop one record and keep the files, and the agent went
    /// on loading the skill it was said to be without.
    #[test]
    fn removing_from_a_shared_dir_needs_shared_and_takes_every_record() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let shared = tmp.path().join("shared-agent-skills");
        fs::create_dir_all(&shared).unwrap();
        configure_two_custom_tools_sharing_a_dir(&store, &shared);
        let dir = write_skill_dir(&tmp.path().join("central"), "shared-skill", "content");
        store.insert_skill(&sample_skill("s1", "shared-skill", &dir)).unwrap();
        let copy = shared.join("shared-skill");
        let deploy = |tools: &[&str]| {
            let tools: Vec<String> = tools.iter().map(|tool| tool.to_string()).collect();
            scenario_service::add_skills_to_tools(&store, &["s1".to_string()], &tools).unwrap();
        };

        let infos = crate::core::tool_service::list_tool_info(&store);
        let agent_a = infos.iter().find(|info| info.key == "agent_a").unwrap();
        assert_eq!(agent_a.read_by, ["agent_b"]);

        // Recorded for both, for this one, or only for the other one.
        for recorded in [&["agent_a", "agent_b"][..], &["agent_a"], &["agent_b"]] {
            deploy(recorded);
            let err = remove_skill_from_tool(&store, "s1", "agent_a", false, false).unwrap_err();
            assert!(err.message.contains("is also read by agent_b"), "{}", err.message);
            assert!(copy.join("SKILL.md").is_file());

            fs::write(copy.join("unique.txt"), "edited").unwrap();
            let err = remove_skill_from_tool(&store, "s1", "agent_a", false, true).unwrap_err();
            assert!(matches!(err.kind, crate::core::error::ErrorKind::TargetConflict));
            assert_eq!(store.get_targets_for_skill("s1").unwrap().len(), recorded.len());
            fs::write(copy.join("unique.txt"), "content").unwrap();

            remove_skill_from_tool(&store, "s1", "agent_a", false, true).unwrap();
            assert!(!copy.exists());
            assert!(store.get_targets_for_skill("s1").unwrap().is_empty());
        }
    }

    /// Contradictory rows for one path are ambiguous evidence, and a fix whose
    /// purpose is preservation must refuse rather than guess. Regression for the
    /// hole that survived three review rounds: evidence has to be pooled from
    /// every row on the path, including rows this batch did not select.
    #[test]
    fn contradictory_rows_on_a_shared_path_refuse_to_replace_user_content() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let source_base = tmp.path().join("central");
        let shared = tmp.path().join("shared-agent-skills");
        fs::create_dir_all(&source_base).unwrap();
        fs::create_dir_all(&shared).unwrap();
        configure_two_custom_tools_sharing_a_dir(&store, &shared);

        let dir = write_skill_dir(&source_base, "shared-skill", "content");
        store
            .insert_skill(&sample_skill("s1", "shared-skill", &dir))
            .unwrap();

        // A real directory of the user's now sits at the shared target.
        let target = shared.join("shared-skill");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("mine.txt"), "DO_NOT_OVERWRITE").unwrap();

        // Two rows disagree about what we put there. Only agent_a is selected
        // below, so the contradicting agent_b row is exactly the "unselected
        // row" that pooling from the batch alone would have missed.
        for (tool, mode) in [("agent_a", "copy"), ("agent_b", "symlink")] {
            store
                .insert_target(&crate::core::skill_store::SkillTargetRecord {
                    id: format!("t-{tool}"),
                    skill_id: "s1".to_string(),
                    tool: tool.to_string(),
                    target_path: target.to_string_lossy().to_string(),
                    mode: mode.to_string(),
                    status: "ok".to_string(),
                    synced_at: Some(1),
                    last_error: None,
                    source_hash: Some("h1".to_string()),
                })
                .unwrap();
        }

        let result = scenario_service::apply_skills_to_tools(
            &store,
            &["s1".to_string()],
            &["agent_a".to_string()],
            scenario_service::BatchApplyMode::Add,
        );

        assert!(
            result.is_err(),
            "contradictory records must refuse, not guess a mode"
        );
        assert_eq!(
            fs::read_to_string(target.join("mine.txt")).unwrap(),
            "DO_NOT_OVERWRITE"
        );
    }

    /// #435: removing a skill from one agent used to delete whatever sat at
    /// the recorded path. A real directory that replaced our symlink is the
    /// user's — preserve it and drop only the record.
    #[test]
    fn unsync_preserves_user_content_that_replaced_a_recorded_link() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let target = tmp.path().join("agent-skills").join("my-skill");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("mine.txt"), "DO_NOT_OVERWRITE").unwrap();
        store
            .insert_skill(&sample_skill("s1", "my-skill", &tmp.path().join("central")))
            .unwrap();
        store
            .insert_target(&crate::core::skill_store::SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "s1".to_string(),
                tool: "agent_a".to_string(),
                target_path: target.to_string_lossy().to_string(),
                mode: "symlink".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        unsync_skill_from_tool_internal(&store, "s1", "agent_a", false).unwrap();

        assert_eq!(
            fs::read_to_string(target.join("mine.txt")).unwrap(),
            "DO_NOT_OVERWRITE",
            "the user's directory must survive the uncheck"
        );
        assert!(store.get_targets_for_skill("s1").unwrap().is_empty());
    }

    /// Removing from one tool must not delete a deployment another tool shares.
    #[test]
    fn unsync_keeps_a_deployment_another_tool_shares() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let target = tmp.path().join("agent-skills").join("my-skill");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("SKILL.md"), "---\nname: my-skill\n---\n").unwrap();
        store
            .insert_skill(&sample_skill("s1", "my-skill", &tmp.path().join("central")))
            .unwrap();
        for (id, tool) in [("t1", "agent_a"), ("t2", "agent_b")] {
            store
                .insert_target(&crate::core::skill_store::SkillTargetRecord {
                    id: id.to_string(),
                    skill_id: "s1".to_string(),
                    tool: tool.to_string(),
                    target_path: target.to_string_lossy().to_string(),
                    mode: "copy".to_string(),
                    status: "ok".to_string(),
                    synced_at: Some(1),
                    last_error: None,
                    source_hash: None,
                })
                .unwrap();
        }

        unsync_skill_from_tool_internal(&store, "s1", "agent_a", false).unwrap();

        assert!(target.exists(), "agent_b still deploys this path");
        let remaining = store.get_targets_for_skill("s1").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].tool, "agent_b");
    }

    struct ActivePresetRepo {
        _lock: std::sync::MutexGuard<'static, ()>,
        _tmp: tempfile::TempDir,
        store: SkillStore,
        deployed: PathBuf,
    }

    impl Drop for ActivePresetRepo {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(None);
        }
    }

    /// One skill in the legacy active preset, deployed to `test_agent`, with
    /// the sync metadata written: the state of a running app that was
    /// upgraded from a version whose launches replayed that preset.
    fn deployed_active_preset_repo() -> ActivePresetRepo {
        let lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = SkillStore::new(&base.join("test.db")).unwrap();
        let target_base = tmp.path().join("agent-skills");
        fs::create_dir_all(&target_base).unwrap();
        configure_single_custom_tool(&store, &target_base);

        let dir = write_skill_dir(&central_repo::skills_dir(), "my-skill", "content");
        store
            .insert_skill(&sample_skill("s1", "my-skill", &dir))
            .unwrap();
        store
            .insert_scenario(&ScenarioRecord {
                id: "active".to_string(),
                name: "Active".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario("active", "s1").unwrap();
        store.set_active_scenario("active").unwrap();
        scenario_service::sync_scenario_skills(&store, "active").unwrap();
        sync_metadata::write_all_from_db(&store).unwrap();

        let deployed = target_base.join("my-skill");
        assert!(deployed.exists());
        ActivePresetRepo {
            _lock: lock,
            _tmp: tmp,
            store,
            deployed,
        }
    }

    /// What a launch does once the database is open, the app's and then the
    /// CLI's (`app_state::prepare_store`).
    fn restart(store: &SkillStore) {
        for app in [true, false] {
            crate::core::app_state::prepare_store(store, app, false, &mut Default::default())
                .unwrap();
        }
    }

    /// Launches used to deploy the active preset, so a skill only added to it
    /// (the library card's switch is "membership only") reached every agent
    /// at the next start. A launch deploys nothing now.
    #[test]
    fn a_skill_added_to_the_active_preset_is_not_deployed_by_a_restart() {
        let repo = deployed_active_preset_repo();
        let dir = write_skill_dir(&central_repo::skills_dir(), "new-skill", "new");
        repo.store
            .insert_skill(&sample_skill("s2", "new-skill", &dir))
            .unwrap();
        repo.store.add_skill_to_scenario("active", "s2").unwrap();
        sync_metadata::write_all_from_db(&repo.store).unwrap();

        restart(&repo.store);

        let agent_dir = repo.deployed.parent().unwrap();
        assert!(
            !agent_dir.join("new-skill").exists(),
            "the restart deployed it"
        );
        assert!(repo.store.get_targets_for_skill("s2").unwrap().is_empty());
        assert!(
            repo.deployed.exists(),
            "the restart removed what was deployed"
        );
    }

    /// A restore brings back the library and its presets, the active one
    /// included, and the next launch used to deploy that preset. With the
    /// deploy step skipped, neither the restore nor the launch writes to the
    /// agent's folder.
    #[test]
    fn a_restore_and_the_next_launch_leave_the_agents_folder_alone() {
        let repo = deployed_active_preset_repo();
        let dir = write_skill_dir(&central_repo::skills_dir(), "restored-skill", "restored");
        repo.store
            .insert_skill(&sample_skill("s2", "restored-skill", &dir))
            .unwrap();
        repo.store.add_skill_to_scenario("active", "s2").unwrap();
        sync_metadata::write_all_from_db(&repo.store).unwrap();
        let agent_dir = repo.deployed.parent().unwrap();
        let listing = || {
            let mut names: Vec<_> = fs::read_dir(agent_dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let before = listing();

        // What a clone or re-clone runs once the files are in place.
        crate::commands::git_backup::reconcile_skills_index_unlocked(&repo.store).unwrap();
        restart(&repo.store);

        assert_eq!(listing(), before);
        assert!(repo.store.get_targets_for_skill("s2").unwrap().is_empty());
        assert_eq!(
            recorded_tools(&repo.store, "s1"),
            vec!["test_agent".to_string()]
        );
    }

    /// #549: removing an active-preset skill from one agent in the workspace
    /// view turned its toggle off in the database only. The next launch
    /// reindexed the old toggle from the sync metadata, and the startup sync
    /// deployed the skill again.
    #[test]
    fn removed_active_preset_skill_stays_removed_after_restart() {
        let repo = deployed_active_preset_repo();

        unsync_skill_from_tool_internal(&repo.store, "s1", "test_agent", false).unwrap();
        assert!(!repo.deployed.exists());

        restart(&repo.store);

        assert!(
            !repo.deployed.exists(),
            "the removed skill was deployed again on restart"
        );
    }

    /// `install --sync-preset X` added the skill to X but only deployed it
    /// when X was the active preset, and reported it synced either way.
    #[test]
    fn install_sync_deploys_to_a_preset_that_is_not_active() {
        let repo = deployed_active_preset_repo();
        let dir = write_skill_dir(&central_repo::skills_dir(), "new-skill", "new");
        repo.store
            .insert_skill(&sample_skill("s2", "new-skill", &dir))
            .unwrap();
        repo.store
            .insert_scenario(&ScenarioRecord {
                id: "other".to_string(),
                name: "Other".to_string(),
                description: None,
                icon: None,
                sort_order: 1,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        repo.store.add_skill_to_scenario("other", "s2").unwrap();

        scenario_service::deploy_skill_to_enabled_agents(&repo.store, "s2").unwrap();

        assert!(repo.deployed.parent().unwrap().join("new-skill").exists());
        assert_eq!(
            recorded_tools(&repo.store, "s2"),
            vec!["test_agent".to_string()]
        );
    }

    /// The detail sheet's per-preset agent toggles are gone, so a toggle an
    /// older version turned off could never be turned back on, yet `presets
    /// apply` and `skills sync` still skipped that agent. They no longer read
    /// the toggles, and working out the targets no longer writes them.
    #[test]
    fn an_old_preset_toggle_no_longer_hides_an_agent() {
        let repo = deployed_active_preset_repo();
        repo.store
            .set_scenario_skill_tool_enabled("active", "s1", "test_agent", false)
            .unwrap();
        unsync_skill_from_tool_internal(&repo.store, "s1", "test_agent", false).unwrap();

        scenario_service::sync_scenario_skills(&repo.store, "active").unwrap();

        assert!(repo.deployed.exists(), "the old toggle still hid the agent");
        let dir = write_skill_dir(&central_repo::skills_dir(), "fresh", "fresh");
        repo.store
            .insert_skill(&sample_skill("s2", "fresh", &dir))
            .unwrap();
        repo.store.add_skill_to_scenario("active", "s2").unwrap();
        scenario_service::collect_scenario_sync_targets(&repo.store, "active").unwrap();
        assert!(
            repo.store
                .get_enabled_tools_for_scenario_skill("active", "s2")
                .unwrap()
                .is_empty(),
            "a preview wrote toggle rows"
        );
    }

    /// The same gap in the other direction: a skill added back must still be
    /// deployed after a restart, even with the preset's old toggle off.
    #[test]
    fn readded_active_preset_skill_stays_deployed_after_restart() {
        let repo = deployed_active_preset_repo();
        repo.store
            .set_scenario_skill_tool_enabled("active", "s1", "test_agent", false)
            .unwrap();
        sync_metadata::write_all_from_db(&repo.store).unwrap();
        unsync_skill_from_tool_internal(&repo.store, "s1", "test_agent", false).unwrap();

        sync_skill_to_tool_internal(&repo.store, "s1", "test_agent").unwrap();
        restart(&repo.store);

        assert!(repo.deployed.exists());
        assert_eq!(
            recorded_tools(&repo.store, "s1"),
            vec!["test_agent".to_string()]
        );
    }

    /// The tray's remove action and the CLI's `presets undeploy` / `skills
    /// undeploy` go through the batch remove, which left the active preset's
    /// toggles on: the next launch deployed the skill again (#549).
    #[test]
    fn batch_removed_active_preset_skill_stays_removed_after_restart() {
        let repo = deployed_active_preset_repo();

        scenario_service::apply_skills_to_tools(
            &repo.store,
            &["s1".to_string()],
            &["test_agent".to_string()],
            scenario_service::BatchApplyMode::Remove,
        )
        .unwrap();
        assert!(!repo.deployed.exists());

        restart(&repo.store);

        assert!(
            !repo.deployed.exists(),
            "the removed skill was deployed again on restart"
        );
    }

    /// A removal no longer turns the preset's agent toggle off, so the next
    /// explicit sync of the preset (`skills sync --preset`) deploys the skill
    /// again instead of skipping it for good.
    #[test]
    fn a_removed_skill_is_deployed_again_by_the_next_preset_sync() {
        let repo = deployed_active_preset_repo();
        for remove in REMOVALS.map(|(_, remove)| remove) {
            remove(&repo.store, "s1", "test_agent").unwrap();
            assert!(!repo.deployed.exists());

            scenario_service::sync_scenario_skills(&repo.store, "active").unwrap();

            assert!(repo.deployed.exists());
        }
    }

    /// Removing from an agent the skill was never deployed to (the tray
    /// removes from every coding agent) must also keep the next launch from
    /// deploying it there.
    #[test]
    fn batch_remove_from_an_undeployed_agent_keeps_it_off_after_restart() {
        let repo = deployed_active_preset_repo();
        repo.store.delete_target("s1", "test_agent").unwrap();
        fs::remove_dir_all(&repo.deployed).unwrap();

        scenario_service::apply_skills_to_tools(
            &repo.store,
            &["s1".to_string()],
            &["test_agent".to_string()],
            scenario_service::BatchApplyMode::Remove,
        )
        .unwrap();
        restart(&repo.store);

        assert!(!repo.deployed.exists());
    }

    /// Deploying it again after a batch removal survives a restart, and the
    /// preset's preview still counts it.
    #[test]
    fn batch_redeployed_active_preset_skill_is_back_in_the_preset_after_restart() {
        let repo = deployed_active_preset_repo();
        let skill = ["s1".to_string()];
        let agent = ["test_agent".to_string()];
        scenario_service::apply_skills_to_tools(
            &repo.store,
            &skill,
            &agent,
            scenario_service::BatchApplyMode::Remove,
        )
        .unwrap();

        scenario_service::apply_skills_to_tools(
            &repo.store,
            &skill,
            &agent,
            scenario_service::BatchApplyMode::Add,
        )
        .unwrap();
        restart(&repo.store);

        assert!(repo.deployed.exists());
        let preview = scenario_service::preview_scenario_sync(&repo.store, "active").unwrap();
        assert!(
            preview
                .iter()
                .any(|target| target.skill_id == "s1" && target.tool == "test_agent"),
            "the redeployed skill is missing from the preset: {preview:?}"
        );
    }

    #[test]
    fn sync_skill_to_tool_keeps_duplicate_skill_names_separate() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let source_base = tmp.path().join("central");
        let target_base = tmp.path().join("agent-skills");
        fs::create_dir_all(&source_base).unwrap();
        fs::create_dir_all(&target_base).unwrap();
        configure_single_custom_tool(&store, &target_base);

        let first_dir = write_skill_dir(&source_base, "skill123", "first");
        let second_dir = write_skill_dir(&source_base, "skill123-2", "second");
        store
            .insert_skill(&sample_skill("first", "skill123", &first_dir))
            .unwrap();
        store
            .insert_skill(&sample_skill("second", "skill123", &second_dir))
            .unwrap();

        sync_skill_to_tool_internal(&store, "first", "test_agent").unwrap();
        sync_skill_to_tool_internal(&store, "second", "test_agent").unwrap();

        assert_eq!(
            fs::read_to_string(target_base.join("skill123/unique.txt")).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(target_base.join("skill123-2/unique.txt")).unwrap(),
            "second"
        );
    }

    /// Two agents on one skills directory, copy mode, and skill `s1` whose
    /// deployment directory is `shared/demo`.
    fn shared_dir_with_one_skill() -> (tempfile::TempDir, SkillStore, PathBuf) {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let shared = tmp.path().join("shared");
        fs::create_dir_all(&shared).unwrap();
        configure_two_custom_tools_sharing_a_dir(&store, &shared);
        let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
        store
            .insert_skill(&sample_skill("s1", "demo", &dir))
            .unwrap();
        (tmp, store, shared.join("demo"))
    }

    fn recorded_tools(store: &SkillStore, skill_id: &str) -> Vec<String> {
        let mut tools: Vec<String> = store
            .get_targets_for_skill(skill_id)
            .unwrap()
            .into_iter()
            .map(|row| row.tool)
            .collect();
        tools.sort();
        tools
    }

    /// Cluster 37 A5: deploying one agent at a time to two agents that share
    /// a skills directory refused the second one in copy mode — the
    /// directory the first one wrote has no row of the second agent's. The
    /// skill detail sheet then showed "pending sync" for it forever.
    #[test]
    fn shared_skills_dir_deploys_to_both_agents_one_at_a_time() {
        let (_tmp, store, target) = shared_dir_with_one_skill();

        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        sync_skill_to_tool_internal(&store, "s1", "agent_b")
            .expect("the directory agent_a's deployment wrote must not be refused");

        assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
        for row in store.get_targets_for_skill("s1").unwrap() {
            assert_eq!(PathBuf::from(&row.target_path), target);
            assert_eq!(row.mode, "copy");
        }
        assert_eq!(
            fs::read_to_string(target.join("unique.txt")).unwrap(),
            "library"
        );
    }

    fn add_active_preset(store: &SkillStore, skill_ids: &[&str]) {
        store
            .insert_scenario(&ScenarioRecord {
                id: "p".to_string(),
                name: "P".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        for skill_id in skill_ids {
            store.add_skill_to_scenario("p", skill_id).unwrap();
        }
        store.set_active_scenario("p").unwrap();
    }

    fn add_other_preset(store: &SkillStore, skill_ids: &[&str]) {
        store
            .insert_scenario(&ScenarioRecord {
                id: "other".to_string(),
                name: "Other".to_string(),
                description: None,
                icon: None,
                sort_order: 1,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        for skill_id in skill_ids {
            store.add_skill_to_scenario("other", skill_id).unwrap();
        }
    }

    fn disable_agent(store: &SkillStore, key: &str) {
        let mut disabled = crate::core::tool_service::get_disabled_tools(store);
        disabled.push(key.to_string());
        crate::core::tool_service::set_disabled_tools(store, &disabled).unwrap();
    }

    /// A disabled agent keeps its records now. Removing another preset's
    /// skills (`presets deactivate`, `presets apply`) found the disabled
    /// agent's row on a directory it shares with an enabled one, and deleted
    /// the directory the enabled agent still deploys from.
    #[test]
    fn removing_a_preset_keeps_a_directory_a_kept_agent_shares() {
        let (_tmp, store, target) = shared_dir_with_one_skill();
        add_active_preset(&store, &["s1"]);
        scenario_service::sync_scenario_skills(&store, "p").unwrap();
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
        disable_agent(&store, "agent_b");
        add_other_preset(&store, &["s1"]);

        let kept = scenario_service::collect_scenario_sync_targets(&store, "p").unwrap();
        scenario_service::unsync_obsolete_scenario_targets(&store, "other", &kept).unwrap();

        assert!(
            target.join("unique.txt").exists(),
            "agent_a's directory was deleted"
        );
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a"]);
    }

    /// Switching presets hands a shared directory from a disabled agent to the
    /// enabled one that takes it. Keeping the old copy because the new preset
    /// deploys there left it without any record, and the deploy refused it.
    #[test]
    fn applying_a_preset_hands_a_shared_directory_to_the_agent_that_takes_it() {
        let (_tmp, store, target) = shared_dir_with_one_skill();
        add_active_preset(&store, &["s1"]);
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        disable_agent(&store, "agent_a");
        add_other_preset(&store, &["s1"]);

        let refused = scenario_service::apply_scenario_to_default(&store, "other").unwrap();

        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(recorded_tools(&store, "s1"), ["agent_b"]);
        assert!(target.join("unique.txt").exists());
    }

    /// Moving one agent off a shared directory and syncing only that agent
    /// (`skills sync --tool`) released the directory the other agent still
    /// deploys from: only this run's targets were asked who uses it.
    #[test]
    fn syncing_one_moved_agent_keeps_the_directory_its_neighbour_uses() {
        let (tmp, store, target) = shared_dir_with_one_skill();
        let _lock = central_repo::test_base_dir_lock();
        central_repo::set_test_base_dir_override(Some(tmp.path().join("repo")));
        add_active_preset(&store, &["s1"]);
        scenario_service::sync_scenario_skills(&store, "p").unwrap();
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&moved).unwrap();
        configure_custom_tools(
            &store,
            &[("agent_a", &moved), ("agent_b", &tmp.path().join("shared"))],
        );

        let only_a: Vec<_> = scenario_service::collect_scenario_sync_targets(&store, "p")
            .unwrap()
            .into_iter()
            .filter(|target| target.tool == "agent_a")
            .collect();
        scenario_service::sync_desired_targets(&store, &only_a).unwrap();
        central_repo::set_test_base_dir_override(None);

        assert!(
            target.join("unique.txt").exists(),
            "agent_b's directory was released"
        );
        assert!(moved.join("demo/unique.txt").exists());
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
    }

    /// A disabled agent keeps its records now. Its row on a shared directory
    /// authorized the batch deploy to the other agent to replace the copy,
    /// edits included: nobody's skip check guards a dormant agent's copy.
    #[test]
    fn a_batch_deploy_does_not_overwrite_a_disabled_agents_edited_copy() {
        let (_tmp, store, target) = shared_dir_with_one_skill();
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        fs::write(target.join(".gitignore"), "edited\n").unwrap();
        disable_agent(&store, "agent_a");

        let batch = scenario_service::apply_skills_to_tools(
            &store,
            &["s1".to_string()],
            &["agent_b".to_string()],
            scenario_service::BatchApplyMode::Add,
        );

        assert!(batch.is_err(), "the edited copy was replaced");
        assert_eq!(
            fs::read_to_string(target.join(".gitignore")).unwrap(),
            "edited\n"
        );
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a"]);
    }

    /// The same, with nothing edited: the copy is exactly the library's, so
    /// the deploy to the other agent goes ahead.
    #[test]
    fn a_batch_deploy_takes_over_a_disabled_agents_unedited_copy() {
        let (_tmp, store, target) = shared_dir_with_one_skill();
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        disable_agent(&store, "agent_a");

        scenario_service::apply_skills_to_tools(
            &store,
            &["s1".to_string()],
            &["agent_b".to_string()],
            scenario_service::BatchApplyMode::Add,
        )
        .unwrap();

        assert!(target.join("unique.txt").exists());
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
    }

    /// Updates rewrite copy-mode deployments. A disabled agent keeps its
    /// records now, and the update rewrote its copy, edits included.
    #[test]
    fn an_update_leaves_a_disabled_agents_copy_alone() {
        let (_tmp, store, target) = shared_dir_with_one_skill();
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        fs::write(target.join("unique.txt"), "edited").unwrap();
        disable_agent(&store, "agent_a");
        let mut skill = store.get_skill_by_id("s1").unwrap().unwrap();
        // As if nobody had edited it: being dormant alone has to protect it.
        let unedited = std::collections::HashSet::from(["agent_a".to_string()]);
        skill.content_hash = Some("updated".to_string());
        store
            .update_skill_after_reinstall(
                &skill.id,
                &skill.name,
                skill.description.as_deref(),
                &skill.source_type,
                skill.source_ref.as_deref(),
                None,
                None,
                None,
                None,
                None,
                skill.content_hash.as_deref(),
                &skill.update_status,
            )
            .unwrap();

        crate::commands::skills::resync_copy_targets(&store, "s1", &unedited).unwrap();

        assert_eq!(
            fs::read_to_string(target.join("unique.txt")).unwrap(),
            "edited"
        );
    }

    /// In one run, an agent taking over a shared directory and then another
    /// agent moving off it: the record just made must keep the directory.
    #[test]
    fn a_directory_taken_over_in_the_same_run_is_not_released() {
        let (tmp, store, target) = shared_dir_with_one_skill();
        let _lock = central_repo::test_base_dir_lock();
        central_repo::set_test_base_dir_override(Some(tmp.path().join("repo")));
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&moved).unwrap();
        // agent_b comes first, so it adopts the copy before agent_a moves.
        configure_custom_tools(
            &store,
            &[("agent_b", &tmp.path().join("shared")), ("agent_a", &moved)],
        );

        let outcome = scenario_service::deploy_skill_to_enabled_agents(&store, "s1").unwrap();
        central_repo::set_test_base_dir_override(None);

        assert!(outcome.failed.is_empty(), "{outcome:?}");
        assert!(
            target.join("unique.txt").exists(),
            "agent_b's directory was released"
        );
        assert!(moved.join("demo/unique.txt").exists());
    }

    /// Two skills' records can name one directory (an imported skill keeps
    /// its original folder name). Deactivating the active preset removed the
    /// directory although the other skill's record still names it.
    #[test]
    fn deactivating_a_preset_keeps_a_directory_another_skill_records() {
        let (tmp, store, target) = shared_dir_with_one_skill();
        add_active_preset(&store, &["s1"]);
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        let other = write_skill_dir(&tmp.path().join("central2"), "other", "other");
        store
            .insert_skill(&sample_skill("s2", "other", &other))
            .unwrap();
        let mut row = store.get_targets_for_skill("s1").unwrap().remove(0);
        row.id = "s2-row".to_string();
        row.skill_id = "s2".to_string();
        store.insert_target(&row).unwrap();

        scenario_service::unsync_scenario_skills(&store, "p").unwrap();

        assert!(
            target.join("unique.txt").exists(),
            "s2's directory was removed"
        );
        assert_eq!(recorded_tools(&store, "s2"), ["agent_a"]);
        assert!(recorded_tools(&store, "s1").is_empty());
    }

    /// An agent pointed elsewhere keeps its records now; an update rewrote
    /// the copy at its old folder, edits included.
    #[test]
    fn an_update_leaves_a_moved_agents_copy_alone() {
        let (tmp, store, target) = shared_dir_with_one_skill();
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        fs::write(target.join("unique.txt"), "edited").unwrap();
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&moved).unwrap();
        configure_custom_tools(&store, &[("agent_a", &moved)]);
        let mut skill = store.get_skill_by_id("s1").unwrap().unwrap();
        // As if nobody had edited it: being dormant alone has to protect it.
        let unedited = std::collections::HashSet::from(["agent_a".to_string()]);
        skill.content_hash = Some("updated".to_string());
        store
            .update_skill_after_reinstall(
                &skill.id,
                &skill.name,
                skill.description.as_deref(),
                &skill.source_type,
                skill.source_ref.as_deref(),
                None,
                None,
                None,
                None,
                None,
                skill.content_hash.as_deref(),
                &skill.update_status,
            )
            .unwrap();

        crate::commands::skills::resync_copy_targets(&store, "s1", &unedited).unwrap();

        assert_eq!(
            fs::read_to_string(target.join("unique.txt")).unwrap(),
            "edited"
        );
    }

    /// The agent's old folder was later linked into the library, so its
    /// recorded "copy" is the library's own directory. Moving the agent and
    /// syncing it released that path into kept-copies, taking the skill out
    /// of the library.
    #[cfg(unix)]
    #[test]
    fn releasing_an_old_path_never_moves_the_library_itself() {
        let tmp = tempdir().unwrap();
        let _lock = central_repo::test_base_dir_lock();
        central_repo::set_test_base_dir_override(Some(tmp.path().join("repo")));
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let agent = tmp.path().join("agent");
        fs::create_dir_all(&agent).unwrap();
        configure_custom_tools(&store, &[("agent_a", &agent)]);
        let library = write_skill_dir(&central_repo::skills_dir(), "demo", "library");
        store
            .insert_skill(&sample_skill("s1", "demo", &library))
            .unwrap();
        add_active_preset(&store, &["s1"]);
        scenario_service::sync_scenario_skills(&store, "p").unwrap();
        fs::remove_dir_all(&agent).unwrap();
        std::os::unix::fs::symlink(central_repo::skills_dir(), &agent).unwrap();
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&moved).unwrap();
        configure_custom_tools(&store, &[("agent_a", &moved)]);

        let desired = scenario_service::collect_scenario_sync_targets(&store, "p").unwrap();
        scenario_service::sync_desired_targets(&store, &desired).unwrap();
        central_repo::set_test_base_dir_override(None);

        assert!(
            library.join("SKILL.md").is_file(),
            "the library lost the skill"
        );
    }

    /// The agent's path renamed to another spelling of the same folder: the
    /// restore and batch dialogs see the record as missing (they compare text)
    /// and deploy again. Its own record still describes the folder, so an
    /// edited copy whose library is unchanged must be left as it is.
    #[cfg(unix)]
    #[test]
    fn redeploying_through_a_renamed_spelling_keeps_an_edited_copy() {
        for batch in [false, true] {
            let tmp = tempdir().unwrap();
            let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
            let real = tmp.path().join("real/skills");
            fs::create_dir_all(&real).unwrap();
            std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("link")).unwrap();
            configure_custom_tools(&store, &[("agent_a", &tmp.path().join("link/skills"))]);
            let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
            let mut skill = sample_skill("s1", "demo", &dir);
            skill.content_hash = Some("v1".to_string());
            store.insert_skill(&skill).unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            fs::write(real.join("demo/unique.txt"), "edited").unwrap();
            configure_custom_tools(&store, &[("agent_a", &real)]);

            if batch {
                scenario_service::apply_skills_to_tools(
                    &store,
                    &["s1".to_string()],
                    &["agent_a".to_string()],
                    scenario_service::BatchApplyMode::Add,
                )
                .unwrap();
            } else {
                sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            }

            assert_eq!(
                fs::read_to_string(real.join("demo/unique.txt")).unwrap(),
                "edited",
                "batch: {batch}"
            );
        }
    }

    /// Hermes reads categories below its folder. A category replaced by a link
    /// to another folder that holds a same-named skill of the user's: the
    /// record still names the path, but not the folder now there, so neither a
    /// redeploy nor a batch deploy may replace it.
    #[cfg(unix)]
    #[test]
    fn a_category_linked_elsewhere_is_not_hermes_own_folder() {
        for batch in [false, true] {
            let tmp = tempdir().unwrap();
            let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
            let root = tmp.path().join("hermes-skills");
            fs::create_dir_all(root.join("tools")).unwrap();
            configure_custom_tools(&store, &[]);
            store
                .set_setting(
                    "custom_tool_paths",
                    &serde_json::json!({ "hermes": root.to_string_lossy() }).to_string(),
                )
                .unwrap();
            let others: Vec<String> = tool_adapters::default_tool_adapters()
                .into_iter()
                .map(|adapter| adapter.key)
                .filter(|key| key != "hermes")
                .collect();
            crate::core::tool_service::set_disabled_tools(&store, &others).unwrap();
            let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
            // The library moved on since the recorded deploy (v1).
            let mut skill = sample_skill("s1", "demo", &dir);
            skill.content_hash = Some("v2".to_string());
            store.insert_skill(&skill).unwrap();
            let recorded = root.join("tools/demo");
            write_skill_dir(&root.join("tools"), "demo", "library");
            store
                .insert_target(&SkillTargetRecord {
                    id: "t1".to_string(),
                    skill_id: "s1".to_string(),
                    tool: "hermes".to_string(),
                    target_path: recorded.to_string_lossy().to_string(),
                    mode: "copy".to_string(),
                    status: "ok".to_string(),
                    synced_at: Some(1),
                    last_error: None,
                    source_hash: Some("v1".to_string()),
                })
                .unwrap();
            let elsewhere = tmp.path().join("elsewhere");
            write_skill_dir(&elsewhere, "demo", "the user's own");
            fs::remove_dir_all(root.join("tools")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, root.join("tools")).unwrap();

            let result = if batch {
                scenario_service::apply_skills_to_tools(
                    &store,
                    &["s1".to_string()],
                    &["hermes".to_string()],
                    scenario_service::BatchApplyMode::Add,
                )
                .map(drop)
            } else {
                sync_skill_to_tool_internal(&store, "s1", "hermes").map(drop)
            };

            assert!(result.is_err(), "batch: {batch}");
            assert_eq!(
                fs::read_to_string(elsewhere.join("demo/unique.txt")).unwrap(),
                "the user's own",
                "batch: {batch}"
            );
        }
    }

    /// Our link, inside a Hermes category that was moved away and linked back.
    /// A deploy leaves it where it is, so it has to show as deployed: shown as
    /// missing, it would be offered again and again and never change.
    #[cfg(unix)]
    #[test]
    fn what_a_deploy_leaves_in_place_shows_as_deployed() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let root = tmp.path().join("hermes-skills");
        configure_custom_tools(&store, &[]);
        crate::core::tool_service::set_custom_tool_paths(
            &store,
            &std::collections::HashMap::from([(
                "hermes".to_string(),
                root.to_string_lossy().to_string(),
            )]),
        )
        .unwrap();
        let others: Vec<String> = tool_adapters::default_tool_adapters()
            .into_iter()
            .map(|adapter| adapter.key)
            .filter(|key| key != "hermes")
            .collect();
        crate::core::tool_service::set_disabled_tools(&store, &others).unwrap();
        let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
        store.insert_skill(&sample_skill("s1", "demo", &dir)).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&dir, elsewhere.join("demo")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("tools")).unwrap();
        store
            .insert_target(&SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "s1".to_string(),
                tool: "hermes".to_string(),
                target_path: root.join("tools/demo").to_string_lossy().to_string(),
                mode: "symlink".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        sync_skill_to_tool_internal(&store, "s1", "hermes").unwrap();

        assert!(!root.join("demo").exists(), "nothing new was written");
        let rows = store.get_all_targets().unwrap();
        assert_eq!(scenario_service::deployed_records(&store, rows).unwrap().len(), 1);
    }

    /// An agent that reads only its top level, pointed at the parent of its
    /// old folder, does not read the copy left in that subfolder: the record
    /// is dormant and authorizes no batch overwrite for the agent there now.
    #[test]
    fn a_copy_left_below_an_agents_new_folder_is_dormant() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let parent = tmp.path().join("skills");
        let archive = parent.join("archive");
        fs::create_dir_all(&archive).unwrap();
        configure_custom_tools(&store, &[("agent_a", &archive)]);
        let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
        store
            .insert_skill(&sample_skill("s1", "demo", &dir))
            .unwrap();
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        fs::write(archive.join("demo/.gitignore"), "edited\n").unwrap();
        configure_custom_tools(&store, &[("agent_a", &parent), ("agent_b", &archive)]);

        let batch = scenario_service::apply_skills_to_tools(
            &store,
            &["s1".to_string()],
            &["agent_b".to_string()],
            scenario_service::BatchApplyMode::Add,
        );

        assert!(batch.is_err(), "the edited copy was replaced");
        assert_eq!(
            fs::read_to_string(archive.join("demo/.gitignore")).unwrap(),
            "edited\n"
        );
    }

    /// The same directory spelled through a symlinked parent is the kept
    /// deployment, not a leaving one: its record must survive.
    #[cfg(unix)]
    #[test]
    fn removing_a_preset_keeps_a_record_spelled_through_a_symlink() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let real = tmp.path().join("real/skills");
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("link")).unwrap();
        configure_custom_tools(&store, &[("agent_a", &tmp.path().join("link/skills"))]);
        let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
        store
            .insert_skill(&sample_skill("s1", "demo", &dir))
            .unwrap();
        add_active_preset(&store, &["s1"]);
        scenario_service::sync_scenario_skills(&store, "p").unwrap();
        // The agent's path is now spelled without the link.
        configure_custom_tools(&store, &[("agent_a", &real)]);
        add_other_preset(&store, &["s1"]);

        let kept = scenario_service::collect_scenario_sync_targets(&store, "p").unwrap();
        scenario_service::unsync_obsolete_scenario_targets(&store, "other", &kept).unwrap();

        assert_eq!(recorded_tools(&store, "s1"), ["agent_a"]);
        assert!(real.join("demo/unique.txt").exists());
    }

    /// The preset paths deploy pair by pair too: a whole preset (`presets
    /// apply`, `skills sync`) and one skill to its preset's agents
    /// (`install --sync-preset`).
    #[test]
    fn shared_skills_dir_preset_sync_deploys_to_both_agents() {
        for active_only in [false, true] {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            add_active_preset(&store, &["s1"]);

            if active_only {
                scenario_service::deploy_skill_to_enabled_agents(&store, "s1").unwrap();
            } else {
                let refusals = scenario_service::sync_scenario_skills(&store, "p").unwrap();
                assert!(refusals.is_empty(), "{refusals:?}");
            }

            assert_eq!(
                recorded_tools(&store, "s1"),
                ["agent_a", "agent_b"],
                "active_only={active_only}"
            );
            assert!(target.join("unique.txt").exists());
        }

        // `presets sync --tool agent_b` (and its `--dry-run` preflight) after
        // agent_a alone was deployed.
        let (_tmp, store, _target) = shared_dir_with_one_skill();
        add_active_preset(&store, &["s1"]);
        sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
        let only_b: Vec<_> = scenario_service::collect_scenario_sync_targets(&store, "p")
            .unwrap()
            .into_iter()
            .filter(|target| target.tool == "agent_b")
            .collect();
        scenario_service::preflight_scenario_sync_targets(&store, &only_b)
            .expect("the dry run must agree with the sync");
        let refusals = scenario_service::sync_desired_targets(&store, &only_b).unwrap();
        assert!(refusals.is_empty(), "{refusals:?}");
        assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
    }

    /// Another agent's row vouches for the directory only when it records
    /// this skill at this path. Content we have no record of, or another
    /// skill's deployment on the same path, is still refused and left alone.
    #[test]
    fn shared_skills_dir_still_refuses_content_that_is_not_this_skills_deployment() {
        // Nothing recorded there at all: the user's own directory.
        let (_tmp, store, target) = shared_dir_with_one_skill();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("mine.txt"), "USER").unwrap();
        assert!(sync_skill_to_tool_internal(&store, "s1", "agent_b").is_err());
        assert_eq!(fs::read_to_string(target.join("mine.txt")).unwrap(), "USER");
        assert!(recorded_tools(&store, "s1").is_empty());

        // Another library skill deployed by agent_a to the same path (its
        // central directory has the same basename).
        let (tmp, store, target) = shared_dir_with_one_skill();
        let other = write_skill_dir(&tmp.path().join("central-2"), "demo", "other skill");
        store
            .insert_skill(&sample_skill("s2", "demo", &other))
            .unwrap();
        sync_skill_to_tool_internal(&store, "s2", "agent_a").unwrap();
        assert!(
            sync_skill_to_tool_internal(&store, "s1", "agent_b").is_err(),
            "s2's row must not vouch for deploying s1 over it"
        );
        // The batch accepts any agreeing row of another agent, so only the
        // same-skill requirement stands between s2's deployment and s1.
        assert!(
            scenario_service::apply_skills_to_tools(
                &store,
                &["s1".to_string()],
                &["agent_b".to_string()],
                scenario_service::BatchApplyMode::Add,
            )
            .is_err(),
            "s2's row must not vouch for a batch deploy of s1 either"
        );
        assert_eq!(
            fs::read_to_string(target.join("unique.txt")).unwrap(),
            "other skill"
        );
        assert!(recorded_tools(&store, "s1").is_empty());
        assert_eq!(recorded_tools(&store, "s2"), ["agent_a"]);

        // The same two skills in one preset sync: whichever deploys first owns
        // the path for the rest of the run, the other is refused.
        let (tmp, store, target) = shared_dir_with_one_skill();
        let other = write_skill_dir(&tmp.path().join("central-2"), "demo", "other skill");
        store
            .insert_skill(&sample_skill("s2", "demo", &other))
            .unwrap();
        add_active_preset(&store, &["s1", "s2"]);
        let refusals = scenario_service::sync_scenario_skills(&store, "p").unwrap();
        assert!(
            !refusals.is_empty(),
            "one of the two skills must be refused"
        );
        let s1_tools = recorded_tools(&store, "s1");
        let s2_tools = recorded_tools(&store, "s2");
        let (winner, loser) = if s1_tools.is_empty() {
            (s2_tools, s1_tools)
        } else {
            (s1_tools, s2_tools)
        };
        assert_eq!(winner, ["agent_a", "agent_b"]);
        assert!(loser.is_empty(), "the refused skill must have no rows");
        let on_disk = fs::read_to_string(target.join("unique.txt")).unwrap();
        let expected = if recorded_tools(&store, "s1").is_empty() {
            "other skill"
        } else {
            "library"
        };
        assert_eq!(
            on_disk, expected,
            "the directory must hold the recorded skill"
        );
    }

    type Remove = fn(&SkillStore, &str, &str) -> Result<(), AppError>;

    /// Every way the user takes one skill away from one agent: the
    /// workspace/list and detail-sheet toggles, and the batch remove behind
    /// the tray and CLI.
    const REMOVALS: [(&str, Remove); 2] = [
        ("unsync_skill_from_tool", |store, skill_id, tool| {
            unsync_skill_from_tool_internal(store, skill_id, tool, false)
        }),
        ("batch remove", |store, skill_id, tool| {
            scenario_service::apply_skills_to_tools(
                store,
                &[skill_id.to_string()],
                &[tool.to_string()],
                scenario_service::BatchApplyMode::Remove,
            )
        }),
    ];

    /// A shared directory's copy holds the user's edits. Removing one of its
    /// agents deletes nothing, so it is not refused; removing the last one
    /// would delete the copy, so that is.
    #[test]
    fn an_edited_shared_copy_is_refused_only_when_its_last_agent_goes() {
        for (name, remove) in REMOVALS {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            store.set_setting("sync_mode", "copy").unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_b").unwrap();
            fs::write(target.join("notes.md"), "mine").unwrap();

            remove(&store, "s1", "agent_a").unwrap();
            assert_eq!(recorded_tools(&store, "s1"), ["agent_b"], "{name}");
            let err = remove(&store, "s1", "agent_b").unwrap_err();
            assert_eq!(
                err.kind,
                crate::core::error::ErrorKind::TargetConflict,
                "{name}"
            );
            assert_eq!(recorded_tools(&store, "s1"), ["agent_b"], "{name}");
            assert_eq!(
                fs::read_to_string(target.join("notes.md")).unwrap(),
                "mine",
                "{name}"
            );
        }
    }

    /// Removing one agent of a shared directory keeps the directory and the
    /// other agent's record; removing the last one deletes the directory.
    #[test]
    fn shared_skills_dir_removal_keeps_the_other_agents_deployment() {
        for (name, remove) in REMOVALS {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_b").unwrap();

            remove(&store, "s1", "agent_a").unwrap();
            assert_eq!(recorded_tools(&store, "s1"), ["agent_b"], "{name}");
            assert_eq!(
                fs::read_to_string(target.join("unique.txt")).unwrap(),
                "library",
                "{name}: agent_b's deployment must survive"
            );

            remove(&store, "s1", "agent_b").unwrap();
            assert!(recorded_tools(&store, "s1").is_empty(), "{name}");
            assert!(
                fs::symlink_metadata(&target).is_err(),
                "{name}: the last agent's removal must delete the directory"
            );
        }
    }

    /// `.DS_Store` is left out of the content hash, so it does not stop an
    /// adoption, and a rewrite of the directory would drop it.
    fn plant_sentinel(target: &std::path::Path) {
        fs::write(target.join(".DS_Store"), "sentinel").unwrap();
    }

    fn sentinel_survived(target: &std::path::Path) -> bool {
        target.join(".DS_Store").exists()
    }

    /// H review item 1. Agent A's copy is current, so A's own skip check
    /// keeps the edits the user made in it. Agent B shares the directory and
    /// has no row. Borrowing A's row must not let the unattended startup sync
    /// (or a single-agent deploy) delete those edits; on `main` B refused.
    #[test]
    fn borrowed_row_never_overwrites_an_edited_shared_copy() {
        for per_pair in [false, true] {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            let mut skill = store.get_skill_by_id("s1").unwrap().unwrap();
            skill.content_hash = Some("h1".to_string());
            store.upsert_skill(&skill).unwrap();
            add_active_preset(&store, &["s1"]);
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            fs::write(target.join("unique.txt"), "USER EDIT").unwrap();

            if per_pair {
                assert!(sync_skill_to_tool_internal(&store, "s1", "agent_b").is_err());
            } else {
                let refusals = scenario_service::sync_scenario_skills(&store, "p").unwrap();
                assert_eq!(refusals.len(), 1, "B must be refused: {refusals:?}");
            }

            assert_eq!(
                fs::read_to_string(target.join("unique.txt")).unwrap(),
                "USER EDIT",
                "per_pair={per_pair}"
            );
            assert_eq!(
                recorded_tools(&store, "s1"),
                ["agent_a"],
                "per_pair={per_pair}"
            );
        }
    }

    /// When the shared copy is exactly the library's content, the agent
    /// without a row adopts it: a row is added, the directory is not rebuilt.
    #[test]
    fn borrowed_row_adopts_an_identical_shared_copy_without_rewriting_it() {
        type Deploy = fn(&SkillStore) -> Result<(), AppError>;
        let deploys: [(&str, Deploy); 3] = [
            ("single agent", |store| {
                sync_skill_to_tool_internal(store, "s1", "agent_b")
            }),
            ("preset sync", |store| {
                let refusals = scenario_service::sync_scenario_skills(store, "p")?;
                assert!(refusals.is_empty(), "{refusals:?}");
                Ok(())
            }),
            ("install --sync deploy", |store| {
                let outcome = scenario_service::deploy_skill_to_enabled_agents(store, "s1")?;
                assert!(outcome.failed.is_empty(), "{outcome:?}");
                Ok(())
            }),
        ];
        for (name, deploy) in deploys {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            // Recorded hash = library hash, so A's own copy is current and the
            // preset sync skips it: only B's step can touch the directory.
            let mut skill = store.get_skill_by_id("s1").unwrap().unwrap();
            skill.content_hash = Some("h1".to_string());
            store.upsert_skill(&skill).unwrap();
            add_active_preset(&store, &["s1"]);
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            plant_sentinel(&target);

            deploy(&store).unwrap();

            assert_eq!(
                recorded_tools(&store, "s1"),
                ["agent_a", "agent_b"],
                "{name}"
            );
            let b = store
                .get_targets_for_skill("s1")
                .unwrap()
                .into_iter()
                .find(|row| row.tool == "agent_b")
                .unwrap();
            assert_eq!(b.mode, "copy", "{name}");
            assert_eq!(PathBuf::from(&b.target_path), target, "{name}");
            assert!(
                sentinel_survived(&target),
                "{name}: the directory was rewritten"
            );
        }
    }

    /// A copy that fell behind the library (not edited by the user) is
    /// refreshed by its own agent and then adopted by the other, whichever
    /// comes first in the startup sync. Order A→B settles in one run; B→A
    /// refuses B once and adopts on the next run.
    #[test]
    fn a_stale_shared_copy_converges_in_either_order() {
        for b_first in [false, true] {
            let (_tmp, store, target) = shared_dir_with_one_skill();
            let mut skill = store.get_skill_by_id("s1").unwrap().unwrap();
            let library = PathBuf::from(&skill.central_path);
            let hash = || crate::core::content_hash::hash_directory(&library).ok();
            skill.content_hash = hash();
            store.upsert_skill(&skill).unwrap();
            add_active_preset(&store, &["s1"]);
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            // The library moves on; A's copy is now stale but unedited.
            fs::write(library.join("unique.txt"), "v2").unwrap();
            skill.content_hash = hash();
            store.upsert_skill(&skill).unwrap();

            let run = || {
                let mut desired =
                    scenario_service::collect_scenario_sync_targets(&store, "p").unwrap();
                desired.sort_by(|x, y| x.tool.cmp(&y.tool));
                if b_first {
                    desired.reverse();
                }
                scenario_service::sync_desired_targets(&store, &desired).unwrap()
            };
            let first = run();
            if b_first {
                assert_eq!(first.len(), 1, "B refuses the stale copy once");
                assert_eq!(recorded_tools(&store, "s1"), ["agent_a"]);
                assert!(run().is_empty(), "the next run adopts");
            } else {
                assert!(first.is_empty(), "{first:?}");
            }
            assert_eq!(
                recorded_tools(&store, "s1"),
                ["agent_a", "agent_b"],
                "b_first={b_first}"
            );
            assert_eq!(fs::read_to_string(target.join("unique.txt")).unwrap(), "v2");
        }
    }

    /// Contradictory rows for this skill (one agent recorded copy, another
    /// symlink) vouch for nothing. A third agent sharing the directory must
    /// not replace the real directory there — neither in the batch, where
    /// any agreeing row would authorize it, nor by adopting it.
    #[test]
    fn contradictory_rows_refuse_a_third_agent_on_a_shared_dir() {
        for content in ["library", "USER"] {
            let tmp = tempdir().unwrap();
            let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
            let shared = tmp.path().join("shared");
            fs::create_dir_all(&shared).unwrap();
            configure_custom_tools(
                &store,
                &[
                    ("agent_a", &shared),
                    ("agent_b", &shared),
                    ("agent_c", &shared),
                ],
            );
            let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
            store
                .insert_skill(&sample_skill("s1", "demo", &dir))
                .unwrap();
            let target = write_skill_dir(&shared, "demo", content);
            plant_sentinel(&target);
            for (tool, mode) in [("agent_a", "copy"), ("agent_b", "symlink")] {
                store
                    .insert_target(&SkillTargetRecord {
                        id: format!("t-{tool}"),
                        skill_id: "s1".to_string(),
                        tool: tool.to_string(),
                        target_path: target.to_string_lossy().to_string(),
                        mode: mode.to_string(),
                        status: "ok".to_string(),
                        synced_at: Some(1),
                        last_error: None,
                        source_hash: None,
                    })
                    .unwrap();
            }

            assert!(
                sync_skill_to_tool_internal(&store, "s1", "agent_c").is_err(),
                "content={content}: single agent"
            );
            assert!(
                scenario_service::apply_skills_to_tools(
                    &store,
                    &["s1".to_string()],
                    &["agent_c".to_string()],
                    scenario_service::BatchApplyMode::Add,
                )
                .is_err(),
                "content={content}: batch"
            );
            assert!(sentinel_survived(&target), "content={content}");
            assert_eq!(
                fs::read_to_string(target.join("unique.txt")).unwrap(),
                content
            );
            assert_eq!(recorded_tools(&store, "s1"), ["agent_a", "agent_b"]);
        }
    }

    /// The dry run must refuse what the real run refuses: two skills whose
    /// directories share a name, aimed at one path that does not exist yet.
    /// The disk shows nothing in the way; the real run writes the first one
    /// and then refuses the second.
    #[test]
    fn preset_preflight_refuses_what_the_run_will_refuse() {
        let (tmp, store, _target) = shared_dir_with_one_skill();
        let other = write_skill_dir(&tmp.path().join("central-2"), "demo", "other skill");
        store
            .insert_skill(&sample_skill("s2", "demo", &other))
            .unwrap();
        add_active_preset(&store, &["s1", "s2"]);
        let desired = scenario_service::collect_scenario_sync_targets(&store, "p").unwrap();

        let preflight = scenario_service::preflight_scenario_sync_targets(&store, &desired);
        let refusals = scenario_service::sync_desired_targets(&store, &desired).unwrap();

        assert!(!refusals.is_empty());
        assert!(
            preflight.is_err(),
            "the dry run passed a sync that refused {refusals:?}"
        );
    }

    /// H review item 2. Deployment treats `/alias/skills/demo` and
    /// `/real/skills/demo` as one directory when `/alias` links to `/real`, so
    /// removal must too: removing A must not delete what B still uses.
    #[cfg(unix)]
    #[test]
    fn removal_through_a_symlinked_parent_keeps_the_other_agents_directory() {
        for (name, remove) in REMOVALS {
            let tmp = tempdir().unwrap();
            let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
            let real = tmp.path().join("real").join("skills");
            fs::create_dir_all(&real).unwrap();
            std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("alias")).unwrap();
            let alias = tmp.path().join("alias").join("skills");
            configure_custom_tools(&store, &[("agent_a", &real), ("agent_b", &alias)]);
            let dir = write_skill_dir(&tmp.path().join("central"), "demo", "library");
            store
                .insert_skill(&sample_skill("s1", "demo", &dir))
                .unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_a").unwrap();
            sync_skill_to_tool_internal(&store, "s1", "agent_b").unwrap();
            assert_eq!(
                recorded_tools(&store, "s1"),
                ["agent_a", "agent_b"],
                "{name}"
            );

            remove(&store, "s1", "agent_a").unwrap();
            assert!(
                real.join("demo/unique.txt").exists(),
                "{name}: agent_b's directory was deleted"
            );
            assert_eq!(recorded_tools(&store, "s1"), ["agent_b"], "{name}");

            remove(&store, "s1", "agent_b").unwrap();
            assert!(fs::symlink_metadata(real.join("demo")).is_err(), "{name}");
        }
    }
}
