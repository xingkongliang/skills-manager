use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;

use crate::commands::skills::{
    ensure_unique_batch_target_names, overwrite_skill_dir_in_place_unlocked,
    skill_target_name_exists, InstallBatchOutcome, InstallConflictMode, InstallSourceMetadata,
};
use crate::core::{
    central_repo, error::AppError, installer, repo_lock::RepoLock, scanner, skill_store::SkillStore,
    sync_metadata, tool_adapters,
};

fn canonicalize_lossy(path: &str) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path))
}

fn match_imported_skill_id(
    rec: &crate::core::skill_store::DiscoveredSkillRecord,
    managed_skills: &[crate::core::skill_store::SkillRecord],
) -> Option<String> {
    let found_path = canonicalize_lossy(&rec.found_path);
    if let Some(existing) = managed_skills.iter().find(|skill| {
        skill.source_ref.as_deref().map(canonicalize_lossy).as_ref() == Some(&found_path)
            || skill
                .source_ref_resolved
                .as_deref()
                .map(canonicalize_lossy)
                .as_ref()
                == Some(&found_path)
    }) {
        return Some(existing.id.clone());
    }

    if let Some(fingerprint) = rec.fingerprint.as_deref() {
        if let Some(existing) = managed_skills
            .iter()
            .find(|skill| skill.content_hash.as_deref() == Some(fingerprint))
        {
            return Some(existing.id.clone());
        }
    }

    None
}

#[derive(Debug, Serialize)]
pub struct ScanResultDto {
    pub tools_scanned: usize,
    pub skills_found: usize,
    pub groups: Vec<scanner::DiscoveredGroup>,
}

#[tauri::command]
pub async fn scan_local_skills(
    store: State<'_, Arc<SkillStore>>,
) -> Result<ScanResultDto, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let all_targets = store.get_all_targets().map_err(AppError::db)?;
        let managed_paths: Vec<String> =
            all_targets.iter().map(|t| t.target_path.clone()).collect();
        let managed_skills = store.get_all_skills().map_err(AppError::db)?;

        let adapters = tool_adapters::all_tool_adapters(&store);
        let mut plan = scanner::scan_local_skills_with_adapters(&managed_paths, &adapters)
            .map_err(AppError::io)?;

        for rec in &mut plan.discovered {
            rec.imported_skill_id = match_imported_skill_id(rec, &managed_skills);
        }

        // Clear and repopulate discovered
        store.clear_discovered().map_err(AppError::db)?;
        for rec in &plan.discovered {
            store.insert_discovered(rec).map_err(AppError::db)?;
        }

        let all_discovered = store.get_all_discovered().map_err(AppError::db)?;
        let groups = scanner::group_discovered(&all_discovered);

        Ok(ScanResultDto {
            tools_scanned: plan.tools_scanned,
            skills_found: plan.skills_found,
            groups,
        })
    })
    .await?
}

pub fn check_import_existing_conflicts_internal(
    store: &SkillStore,
    source_path: &str,
    name: Option<&str>,
) -> Result<Vec<String>, AppError> {
    let path = PathBuf::from(source_path);
    let resolved_name = installer::resolve_local_skill_name(&path, name).map_err(AppError::io)?;
    if skill_target_name_exists(store, &resolved_name)? {
        Ok(vec![resolved_name])
    } else {
        Ok(Vec::new())
    }
}

#[tauri::command]
pub async fn check_import_existing_conflicts(
    source_path: String,
    name: Option<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        check_import_existing_conflicts_internal(&store, &source_path, name.as_deref())
    })
    .await?
}

pub fn import_existing_skill_internal(
    store: &SkillStore,
    source_path: &str,
    name: Option<&str>,
    conflict_mode: InstallConflictMode,
) -> Result<InstallBatchOutcome, AppError> {
    let _lock = RepoLock::acquire_foreground("import existing skill").map_err(AppError::db)?;
    let path = PathBuf::from(source_path);
    let resolved_name = installer::resolve_local_skill_name(&path, name).map_err(AppError::io)?;

    if conflict_mode == InstallConflictMode::Overwrite {
        let metadata = InstallSourceMetadata {
            source_type: "import".to_string(),
            source_ref: Some(source_path.to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            update_status: "local_only".to_string(),
        };
        let destination = central_repo::skills_dir().join(&resolved_name);
        let (_, _, overwritten) = overwrite_skill_dir_in_place_unlocked(
            store,
            &path,
            &resolved_name,
            &destination,
            &metadata,
            None,
        )?;
        return Ok(InstallBatchOutcome {
            installed: usize::from(!overwritten),
            overwritten: usize::from(overwritten),
            skipped: 0,
        });
    }

    let result =
        installer::install_from_local(&path, Some(&resolved_name)).map_err(AppError::io)?;

    if store
        .get_skill_by_central_path(&result.central_path.to_string_lossy())
        .map_err(AppError::db)?
        .is_some()
    {
        return Ok(InstallBatchOutcome {
            installed: 0,
            overwritten: 0,
            skipped: 1,
        });
    }

    let now = chrono::Utc::now().timestamp_millis();
    let id = uuid::Uuid::new_v4().to_string();

    let record = crate::core::skill_store::SkillRecord {
        id,
        name: result.name,
        description: result.description,
        source_type: "import".to_string(),
        source_ref: Some(source_path.to_string()),
        source_ref_resolved: None,
        source_subpath: None,
        source_branch: None,
        source_revision: None,
        remote_revision: None,
        central_path: result.central_path.to_string_lossy().to_string(),
        content_hash: Some(result.content_hash),
        enabled: true,
        created_at: now,
        updated_at: now,
        status: "ok".to_string(),
        update_status: "local_only".to_string(),
        last_checked_at: Some(now),
        last_check_error: None,
    };

    store.insert_skill(&record).map_err(AppError::db)?;
    sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::io)?;

    Ok(InstallBatchOutcome {
        installed: 1,
        overwritten: 0,
        skipped: 0,
    })
}

#[tauri::command]
pub async fn import_existing_skill(
    source_path: String,
    name: Option<String>,
    conflict_mode: Option<InstallConflictMode>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<InstallBatchOutcome, AppError> {
    let store = store.inner().clone();
    let mode = conflict_mode.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        import_existing_skill_internal(&store, &source_path, name.as_deref(), mode)
    })
    .await?
}

fn pending_discovered_candidates(
    store: &SkillStore,
) -> Result<Vec<(PathBuf, String, String)>, AppError> {
    let discovered = store.get_all_discovered().map_err(AppError::db)?;
    let groups = scanner::group_discovered(&discovered);
    let mut candidates = Vec::new();
    for group in groups {
        if group.imported {
            continue;
        }
        if let Some(first) = group.locations.first() {
            let path = PathBuf::from(&first.found_path);
            let target_name =
                installer::resolve_local_skill_name(&path, Some(&group.name)).map_err(AppError::io)?;
            candidates.push((path, first.found_path.clone(), target_name));
        }
    }
    let names: Vec<String> = candidates.iter().map(|(_, _, n)| n.clone()).collect();
    ensure_unique_batch_target_names(&names)?;
    Ok(candidates)
}

pub fn check_import_all_discovered_conflicts_internal(
    store: &SkillStore,
) -> Result<Vec<String>, AppError> {
    let candidates = pending_discovered_candidates(store)?;
    let mut conflicts = Vec::new();
    for (_, _, target_name) in candidates {
        if skill_target_name_exists(store, &target_name)? && !conflicts.contains(&target_name) {
            conflicts.push(target_name);
        }
    }
    Ok(conflicts)
}

#[tauri::command]
pub async fn check_import_all_discovered_conflicts(
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        check_import_all_discovered_conflicts_internal(&store)
    })
    .await?
}

pub fn import_all_discovered_internal(
    store: &SkillStore,
    conflict_mode: InstallConflictMode,
) -> Result<InstallBatchOutcome, AppError> {
    let _lock = RepoLock::acquire_foreground("import all discovered skills").map_err(AppError::db)?;
    let candidates = pending_discovered_candidates(store)?;

    let mut outcome = InstallBatchOutcome::default();
    let mut need_metadata_write = false;

    for (path, found_path, target_name) in candidates {
        if conflict_mode == InstallConflictMode::Overwrite {
            let metadata = InstallSourceMetadata {
                source_type: "import".to_string(),
                source_ref: Some(found_path),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                update_status: "local_only".to_string(),
            };
            let destination = central_repo::skills_dir().join(&target_name);
            let (_, _, overwritten) = overwrite_skill_dir_in_place_unlocked(
                store,
                &path,
                &target_name,
                &destination,
                &metadata,
                None,
            )?;
            if overwritten {
                outcome.overwritten += 1;
            } else {
                outcome.installed += 1;
            }
            continue;
        }

        if let Ok(result) = installer::install_from_local(&path, Some(&target_name)) {
            if store
                .get_skill_by_central_path(&result.central_path.to_string_lossy())
                .map_err(AppError::db)?
                .is_some()
            {
                outcome.skipped += 1;
                continue;
            }

            let now = chrono::Utc::now().timestamp_millis();
            let id = uuid::Uuid::new_v4().to_string();
            let record = crate::core::skill_store::SkillRecord {
                id,
                name: result.name,
                description: result.description,
                source_type: "import".to_string(),
                source_ref: Some(found_path),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: result.central_path.to_string_lossy().to_string(),
                content_hash: Some(result.content_hash),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            };
            store.insert_skill(&record).map_err(AppError::db)?;
            outcome.installed += 1;
            need_metadata_write = true;
        }
    }

    if need_metadata_write {
        sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::io)?;
    }

    Ok(outcome)
}

#[tauri::command]
pub async fn import_all_discovered(
    conflict_mode: Option<InstallConflictMode>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<InstallBatchOutcome, AppError> {
    let store = store.inner().clone();
    let mode = conflict_mode.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || import_all_discovered_internal(&store, mode))
        .await?
}

#[cfg(test)]
mod tests {
    use super::match_imported_skill_id;
    use crate::core::skill_store::{DiscoveredSkillRecord, SkillRecord};

    fn managed_skill(
        id: &str,
        name: &str,
        source_ref: Option<&str>,
        source_ref_resolved: Option<&str>,
        content_hash: Option<&str>,
    ) -> SkillRecord {
        SkillRecord {
            id: id.to_string(),
            name: name.to_string(),
            description: None,
            source_type: "import".to_string(),
            source_ref: source_ref.map(str::to_string),
            source_ref_resolved: source_ref_resolved.map(str::to_string),
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: format!("/central/{name}"),
            content_hash: content_hash.map(str::to_string),
            enabled: true,
            created_at: 0,
            updated_at: 0,
            status: "ok".to_string(),
            update_status: "local_only".to_string(),
            last_checked_at: None,
            last_check_error: None,
        }
    }

    fn discovered(path: &str, name: &str, fingerprint: Option<&str>) -> DiscoveredSkillRecord {
        DiscoveredSkillRecord {
            id: "discovered-1".to_string(),
            tool: "cursor".to_string(),
            found_path: path.to_string(),
            name_guess: Some(name.to_string()),
            fingerprint: fingerprint.map(str::to_string),
            found_at: 0,
            imported_skill_id: None,
        }
    }

    #[test]
    fn does_not_mark_same_name_as_imported_without_path_or_hash_match() {
        let rec = discovered("/tmp/local/foo", "same-name", None);
        let managed = vec![managed_skill(
            "skill-1",
            "same-name",
            Some("/tmp/other/foo"),
            None,
            None,
        )];

        assert_eq!(match_imported_skill_id(&rec, &managed), None);
    }

    #[test]
    fn marks_same_fingerprint_as_imported() {
        let rec = discovered("/tmp/local/foo", "same-name", Some("abc123"));
        let managed = vec![managed_skill(
            "skill-1",
            "different-name",
            Some("/tmp/other/foo"),
            None,
            Some("abc123"),
        )];

        assert_eq!(
            match_imported_skill_id(&rec, &managed),
            Some("skill-1".to_string())
        );
    }

    #[test]
    fn marks_same_source_path_as_imported() {
        let rec = discovered("/tmp/local/foo", "same-name", None);
        let managed = vec![managed_skill(
            "skill-1",
            "different-name",
            Some("/tmp/local/foo"),
            None,
            None,
        )];

        assert_eq!(
            match_imported_skill_id(&rec, &managed),
            Some("skill-1".to_string())
        );
    }

    #[test]
    fn import_existing_and_all_discovered_support_overwrite_keep_existing_and_copy_resync() {
        use super::*;
        use crate::core::skill_store::{ScenarioRecord, SkillStore, SkillTargetRecord};
        use std::fs;
        use tempfile::tempdir;

        let _lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = SkillStore::new(&base.join("test.db")).unwrap();

        // Existing central skill with preset, tag, and copy target.
        let central_dir = central_repo::skills_dir().join("alpha");
        fs::create_dir_all(&central_dir).unwrap();
        fs::write(central_dir.join("SKILL.md"), "---\nname: alpha\ndescription: v1\n---\nold\n")
            .unwrap();
        let old_hash = crate::core::content_hash::hash_directory(&central_dir).unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "skill-alpha-orig".to_string(),
                name: "alpha".to_string(),
                description: Some("v1".to_string()),
                source_type: "local".to_string(),
                source_ref: Some("/old/alpha".to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: central_dir.to_string_lossy().to_string(),
                content_hash: Some(old_hash),
                enabled: true,
                created_at: 1,
                updated_at: 1,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: None,
                last_check_error: None,
            })
            .unwrap();
        store
            .insert_scenario(&ScenarioRecord {
                id: "p1".to_string(),
                name: "Preset 1".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario("p1", "skill-alpha-orig").unwrap();
        store
            .set_tags_for_skill("skill-alpha-orig", &["core".to_string()])
            .unwrap();
        let copy_target = tmp.path().join("cursor-copy").join("alpha");
        fs::create_dir_all(&copy_target).unwrap();
        fs::write(copy_target.join("SKILL.md"), "old\n").unwrap();
        store
            .insert_target(&SkillTargetRecord {
                id: "t-copy".to_string(),
                skill_id: "skill-alpha-orig".to_string(),
                tool: "cursor".to_string(),
                target_path: copy_target.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        // Discovered skill with same name but new content.
        let discovered_alpha = tmp.path().join("discovered").join("alpha");
        fs::create_dir_all(&discovered_alpha).unwrap();
        fs::write(
            discovered_alpha.join("SKILL.md"),
            "---\nname: alpha\ndescription: v2\n---\nnew body\n",
        )
        .unwrap();

        let conflicts = check_import_existing_conflicts_internal(
            &store,
            &discovered_alpha.to_string_lossy(),
            Some("alpha"),
        )
        .unwrap();
        assert_eq!(conflicts, vec!["alpha".to_string()]);

        // Overwrite keeps skill.id, preset, tag, target, and resyncs copy target.
        let outcome = import_existing_skill_internal(
            &store,
            &discovered_alpha.to_string_lossy(),
            Some("alpha"),
            InstallConflictMode::Overwrite,
        )
        .unwrap();
        assert_eq!(outcome.overwritten, 1);
        assert_eq!(outcome.installed, 0);
        let updated = store.get_skill_by_id("skill-alpha-orig").unwrap().unwrap();
        assert_eq!(updated.description.as_deref(), Some("v2"));
        assert!(fs::read_to_string(central_dir.join("SKILL.md"))
            .unwrap()
            .contains("new body"));
        assert!(fs::read_to_string(copy_target.join("SKILL.md"))
            .unwrap()
            .contains("new body"));
        assert_eq!(
            store.get_scenarios_for_skill("skill-alpha-orig").unwrap(),
            vec!["p1".to_string()]
        );
        assert_eq!(
            store
                .get_tags_map()
                .unwrap()
                .get("skill-alpha-orig")
                .cloned()
                .unwrap_or_default(),
            vec!["core".to_string()]
        );
        assert_eq!(store.get_targets_for_skill("skill-alpha-orig").unwrap().len(), 1);

        // Now insert another discovered skill colliding with "alpha" + a fresh "beta", test import_all_discovered KeepExisting.
        let discovered_alpha_v3 = tmp.path().join("discovered2").join("alpha");
        let discovered_beta = tmp.path().join("discovered2").join("beta");
        fs::create_dir_all(&discovered_alpha_v3).unwrap();
        fs::create_dir_all(&discovered_beta).unwrap();
        fs::write(
            discovered_alpha_v3.join("SKILL.md"),
            "---\nname: alpha\n---\nv3 body\n",
        )
        .unwrap();
        fs::write(
            discovered_beta.join("SKILL.md"),
            "---\nname: beta\n---\nbeta body\n",
        )
        .unwrap();
        store
            .insert_discovered(&DiscoveredSkillRecord {
                id: "d-alpha".to_string(),
                tool: "codex".to_string(),
                found_path: discovered_alpha_v3.to_string_lossy().to_string(),
                name_guess: Some("alpha".to_string()),
                fingerprint: Some("fp-v3".to_string()),
                found_at: 1,
                imported_skill_id: None,
            })
            .unwrap();
        store
            .insert_discovered(&DiscoveredSkillRecord {
                id: "d-beta".to_string(),
                tool: "codex".to_string(),
                found_path: discovered_beta.to_string_lossy().to_string(),
                name_guess: Some("beta".to_string()),
                fingerprint: Some("fp-beta".to_string()),
                found_at: 1,
                imported_skill_id: None,
            })
            .unwrap();

        let all_conflicts = check_import_all_discovered_conflicts_internal(&store).unwrap();
        assert_eq!(all_conflicts, vec!["alpha".to_string()]);

        let keep_outcome =
            import_all_discovered_internal(&store, InstallConflictMode::KeepExisting).unwrap();
        assert_eq!(keep_outcome.overwritten, 0);
        assert_eq!(keep_outcome.installed, 2);
        // Original alpha preserved untouched, new copy placed at alpha-2, beta at beta.
        assert!(fs::read_to_string(central_dir.join("SKILL.md"))
            .unwrap()
            .contains("new body"));
        assert!(central_repo::skills_dir().join("alpha-2").join("SKILL.md").exists());
        assert!(central_repo::skills_dir().join("beta").join("SKILL.md").exists());

        central_repo::set_test_base_dir_override(None);
    }
}
