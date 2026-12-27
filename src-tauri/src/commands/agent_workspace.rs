use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::State;

use crate::commands::projects::{
    classify_sync_status, ensure_dir_within_root, ensure_safe_skill_relative_path,
    source_ref_matches_skill_path, ProjectSkillDocumentDto,
};
use crate::core::repo_lock::RepoLock;
use crate::core::skill_store::{SkillRecord, SkillStore, SkillTargetRecord};
use crate::core::{
    content_hash, error::AppError, installer, project_scanner, scenario_service, sync_engine,
    sync_metadata, tool_adapters, tool_service,
};

fn target_path_equals_skill(target_path: &str, skill_path: &str) -> bool {
    if target_path == skill_path {
        return true;
    }
    match (
        std::fs::canonicalize(target_path),
        std::fs::canonicalize(skill_path),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn adapter_for_agent(
    store: &SkillStore,
    agent: &str,
) -> Result<tool_adapters::ToolAdapter, AppError> {
    tool_adapters::all_tool_adapters(store)
        .into_iter()
        .find(|adapter| adapter.key == agent)
        .ok_or_else(|| AppError::not_found(format!("Unknown agent: {}", agent)))
}

fn read_agent_local_skills(
    adapter: &tool_adapters::ToolAdapter,
) -> Vec<project_scanner::ProjectSkillInfo> {
    project_scanner::read_linked_workspace_skills(
        &adapter.skills_dir(),
        None,
        &adapter.key,
        &adapter.display_name,
        adapter.recursive_scan,
    )
}

/// The skills `adapter` also reads from folders other than its own (#696).
/// `shared_from` names the folder; the page shows them read-only.
fn read_shared_skills(
    adapter: &tool_adapters::ToolAdapter,
) -> Vec<project_scanner::ProjectSkillInfo> {
    let mut shared = Vec::new();
    for dir in adapter.also_reads() {
        let folder = dir.to_string_lossy().to_string();
        for mut skill in project_scanner::read_linked_workspace_skills(
            &dir,
            None,
            &adapter.key,
            &adapter.display_name,
            adapter.recursive_scan,
        ) {
            skill.shared_from = Some(folder.clone());
            shared.push(skill);
        }
    }
    shared
}

fn enrich_center_status(
    mut skills: Vec<project_scanner::ProjectSkillInfo>,
    all_managed: &[SkillRecord],
    all_targets: &[SkillTargetRecord],
    tags_map: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<project_scanner::ProjectSkillInfo> {
    for skill in &mut skills {
        let matched = find_verified_center_match(skill, all_managed, all_targets);
        skill.in_center = matched.is_some();
        skill.center_skill_id = matched.map(|record| record.id.clone());
        skill.tags = skill
            .center_skill_id
            .as_ref()
            .and_then(|skill_id| tags_map.get(skill_id).cloned())
            .unwrap_or_default();
        skill.sync_status = classify_sync_status(skill, matched);
    }
    skills
}

fn find_agent_skill(
    adapter: &tool_adapters::ToolAdapter,
    skill_relative_path: &str,
) -> Result<project_scanner::ProjectSkillInfo, AppError> {
    ensure_safe_skill_relative_path(skill_relative_path)?;
    read_agent_local_skills(adapter)
        .into_iter()
        .find(|skill| skill.relative_path == skill_relative_path)
        .ok_or_else(|| AppError::not_found("Skill not found in agent local directory"))
}

fn ensure_agent_skill_path(path: &Path, skills_root: &Path) -> Result<(), AppError> {
    ensure_dir_within_root(path, skills_root)?;
    Ok(())
}

fn path_matches_skill_path(
    skill_path: &str,
    skill_canonical: Option<&PathBuf>,
    other: &str,
) -> bool {
    if other == skill_path {
        return true;
    }
    let Some(skill_canonical) = skill_canonical else {
        return false;
    };
    let Ok(other_canonical) = std::fs::canonicalize(other) else {
        return false;
    };
    other_canonical == *skill_canonical
}

fn target_matches_skill_path(
    target: &SkillTargetRecord,
    skill_path: &str,
    skill_canonical: Option<&PathBuf>,
) -> bool {
    path_matches_skill_path(skill_path, skill_canonical, &target.target_path)
}

fn find_verified_center_match<'a>(
    skill: &project_scanner::ProjectSkillInfo,
    all_managed: &'a [SkillRecord],
    all_targets: &[SkillTargetRecord],
) -> Option<&'a SkillRecord> {
    let skill_hash = skill.content_hash.as_deref();
    let canonical_skill_path = std::fs::canonicalize(&skill.path).ok();

    all_managed
        .iter()
        .filter_map(|managed| {
            if source_ref_matches_skill_path(&skill.path, canonical_skill_path.as_ref(), managed) {
                return Some((managed, 3));
            }
            if all_targets.iter().any(|target| {
                target.skill_id == managed.id
                    && target_matches_skill_path(target, &skill.path, canonical_skill_path.as_ref())
            }) {
                return Some((managed, 3));
            }
            if skill_hash.is_some() && managed.content_hash.as_deref() == skill_hash {
                return Some((managed, 2));
            }
            None
        })
        .max_by_key(|(_, score)| *score)
        .map(|(managed, _)| managed)
}

/// `own_only` leaves out the folders the agent also reads. The overview asks
/// for every agent at once, and most of them read the same shared folder.
#[tauri::command]
pub async fn get_global_local_skills(
    store: State<'_, Arc<SkillStore>>,
    agent: String,
    own_only: Option<bool>,
) -> Result<Vec<project_scanner::ProjectSkillInfo>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let adapter = adapter_for_agent(&store, &agent)?;
        let mut skills = read_agent_local_skills(&adapter);
        if !own_only.unwrap_or(false) {
            skills.extend(read_shared_skills(&adapter));
        }
        let all_managed = store.get_all_skills().map_err(AppError::db)?;
        let all_targets = store.get_all_targets().map_err(AppError::db)?;
        let tags_map = store.get_tags_map().unwrap_or_default();
        Ok(enrich_center_status(
            skills,
            &all_managed,
            &all_targets,
            &tags_map,
        ))
    })
    .await?
}

#[tauri::command]
pub async fn get_global_local_skill_document(
    store: State<'_, Arc<SkillStore>>,
    agent: String,
    skill_relative_path: String,
) -> Result<ProjectSkillDocumentDto, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let adapter = adapter_for_agent(&store, &agent)?;
        ensure_safe_skill_relative_path(&skill_relative_path)?;

        let skills_root = adapter.skills_dir();
        let skill_dir = skills_root.join(&skill_relative_path);
        ensure_agent_skill_path(&skill_dir, &skills_root)?;

        let allowed_roots = vec![skills_root];
        let candidates = ["SKILL.md", "skill.md", "CLAUDE.md", "README.md"];
        for candidate in &candidates {
            let file_path = skill_dir.join(candidate);
            if !file_path.exists() {
                continue;
            }
            if let Ok(meta) = std::fs::symlink_metadata(&file_path) {
                if meta.file_type().is_symlink() {
                    let resolved = match std::fs::canonicalize(&file_path) {
                        Ok(path) => path,
                        Err(_) => continue,
                    };
                    let in_allowed_root = allowed_roots.iter().any(|root| {
                        std::fs::canonicalize(root)
                            .map(|canon| resolved.starts_with(&canon))
                            .unwrap_or(false)
                    });
                    if !in_allowed_root {
                        continue;
                    }
                }
            }
            if file_path.is_file() {
                let content = std::fs::read_to_string(&file_path)?;
                return Ok(ProjectSkillDocumentDto {
                    skill_name: skill_relative_path,
                    filename: candidate.to_string(),
                    content,
                });
            }
        }

        Err(AppError::not_found(
            "No document file found in skill directory",
        ))
    })
    .await?
}

#[tauri::command]
pub async fn import_global_local_skill_to_center(
    store: State<'_, Arc<SkillStore>>,
    agent: String,
    skill_relative_path: String,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        import_agent_local_skill_to_center(&store, &agent, &skill_relative_path)
    })
    .await?
}

fn import_agent_local_skill_to_center(
    store: &SkillStore,
    agent: &str,
    skill_relative_path: &str,
) -> Result<(), AppError> {
    let _lock = RepoLock::acquire_foreground("import agent local skill").map_err(AppError::io)?;
    let adapter = adapter_for_agent(store, agent)?;
    let skill = find_agent_skill(&adapter, skill_relative_path)?;

    let skills_root = adapter.skills_dir();
    let source_path = PathBuf::from(&skill.path);
    ensure_agent_skill_path(&source_path, &skills_root)?;

    let all_managed = store.get_all_skills().unwrap_or_default();
    let all_targets = store.get_all_targets().unwrap_or_default();
    if let Some(existing) = find_verified_center_match(&skill, &all_managed, &all_targets) {
        let central_path = crate::commands::skills::library_dir(&existing.central_path)?;
        let result = installer::install_from_local_to_destination(
            &source_path,
            Some(&existing.name),
            &central_path,
        )
        .map_err(AppError::io)?;
        store
            .update_skill_after_install(
                &existing.id,
                &existing.name,
                result.description.as_deref(),
                existing.source_revision.as_deref(),
                existing.remote_revision.as_deref(),
                Some(&result.content_hash),
                "local_only",
            )
            .map_err(AppError::db)?;

        let already_matched_by_ref = source_ref_matches_skill_path(
            &skill.path,
            std::fs::canonicalize(&skill.path).ok().as_ref(),
            existing,
        );
        if existing.source_type == "local" && already_matched_by_ref {
            store
                .update_skill_source_ref(&existing.id, &skill.path)
                .map_err(AppError::db)?;
        }

        // Register this agent as a managed sync target so the adopted skill is
        // recognized as managed (gives it a delete button). Reusing the regular
        // sync path keeps the target consistent with every other managed skill:
        // sync_engine owns the on-disk artifact, so later unsync/scenario-sync
        // touch only that managed artifact, never the user's source.
        // AdoptExisting: the directory being replaced is the very one the user
        // asked us to take over, and it has no target row yet (#363).
        scenario_service::sync_single_skill_to_tool(
            store,
            &existing.id,
            agent,
            scenario_service::DeployIntent::AdoptExisting(&source_path),
        )?;
        sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::io)?;
        return Ok(());
    }

    let result =
        installer::install_from_local(&source_path, Some(&skill.name)).map_err(AppError::io)?;
    let now = chrono::Utc::now().timestamp_millis();
    let id = uuid::Uuid::new_v4().to_string();
    let skill_record = SkillRecord {
        id,
        name: result.name.clone(),
        description: result.description.clone(),
        source_type: "local".to_string(),
        source_ref: Some(skill.path.clone()),
        source_ref_resolved: None,
        source_subpath: None,
        source_branch: None,
        source_revision: None,
        remote_revision: None,
        central_path: result.central_path.to_string_lossy().to_string(),
        content_hash: Some(result.content_hash.clone()),
        enabled: true,
        created_at: now,
        updated_at: now,
        status: "ok".to_string(),
        update_status: "local_only".to_string(),
        last_checked_at: Some(now),
        last_check_error: None,
    };

    store.insert_skill(&skill_record).map_err(AppError::db)?;
    // Register the managed sync target (see note above). On failure, drop the
    // just-inserted skill row (which cascades to any target) so we never leave
    // an orphaned, button-less skill behind. We deliberately do NOT delete the
    // central directory: `install_from_local` may have de-duplicated onto a
    // directory shared with another skill, and removing it could corrupt that
    // skill — an orphaned dir is harmless by comparison.
    if let Err(err) = scenario_service::sync_single_skill_to_tool(
        store,
        &skill_record.id,
        agent,
        scenario_service::DeployIntent::AdoptExisting(&source_path),
    ) {
        let _ = store.delete_skill(&skill_record.id);
        return Err(err);
    }
    sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::io)
}

/// Repair "stranded" center skills left behind by uploads that predate the
/// sync-target registration fix. Such a skill has a center record whose
/// `source_ref` still points at a skill living in an agent's skills directory,
/// but no `skill_targets` row for that agent — so the global workspace treats
/// it as in-sync-but-unmanaged and renders no actions (the missing delete
/// button). Runs once at startup; idempotent (after repair the target exists,
/// so later runs find nothing and exit on the cheap pre-check).
///
/// We match strictly by `source_ref` — the strong "this skill was uploaded
/// FROM here" signal — never by content hash, which could silently adopt a
/// look-alike skill the user never uploaded. We also only repair skills whose
/// on-disk content still equals the center copy (hash match): completing the
/// registration runs `sync_single_skill_to_tool`, which rewrites the agent
/// artifact from the central copy, so acting on a diverged skill could clobber
/// newer local edits. Diverged stranded skills are left for an explicit user
/// action. Best-effort: per-skill failures are logged and skipped.
/// Settings key holding the signature of the stranded-candidate set we last
/// attempted to backfill. See [`backfill_stranded_agent_targets`] for why.
const BACKFILL_SIG_KEY: &str = "backfill_stranded_candidates_sig";

/// Change detector for one candidate's on-disk state: the same content hash
/// the repair itself compares (which ignores junk like `.DS_Store`, so noise
/// can't churn the gate), plus an existence marker since `hash_directory`
/// hashes a missing dir like an empty one. Candidates are few, so hashing
/// just their dirs costs ~ms — nothing like the full scan-and-hash of every
/// agent the gate exists to avoid. The gate then re-arms exactly when a
/// candidate's repair inputs changed.
fn dir_content_fingerprint(path: &str) -> String {
    if !Path::new(path).exists() {
        return "missing".to_string();
    }
    content_hash::hash_directory(Path::new(path)).unwrap_or_else(|_| "unreadable".to_string())
}

/// Signature of the current stranded set: skills carrying a non-empty
/// `source_ref` but no target row. Returns `None` when the set is empty (there
/// is nothing to repair). The signature is order-independent (ids are sorted)
/// so it reflects the *set*, not the DB row order.
///
/// Beyond the candidate identities it folds in everything cheap that changes
/// whether a candidate is repairable, so the gate re-arms when repair might
/// newly succeed — not only when the set itself changes: the available
/// (installed + enabled) adapter keys, each candidate's DB content hash, and
/// content fingerprints of its local and central dirs (a diverged local
/// restored to match center, or center edited to match the local, must
/// re-arm).
fn stranded_candidate_signature(
    all_managed: &[SkillRecord],
    all_targets: &[SkillTargetRecord],
    available_tools: &[String],
) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::collections::HashSet;

    let targeted_skill_ids: HashSet<&str> =
        all_targets.iter().map(|t| t.skill_id.as_str()).collect();
    let mut candidates: Vec<(&str, &str, &str, &str)> = all_managed
        .iter()
        .filter_map(|managed| {
            let source_ref = managed.source_ref.as_deref().filter(|s| !s.is_empty())?;
            if targeted_skill_ids.contains(managed.id.as_str()) {
                return None;
            }
            Some((
                managed.id.as_str(),
                source_ref,
                managed.content_hash.as_deref().unwrap_or(""),
                managed.central_path.as_str(),
            ))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_unstable();

    let mut tools: Vec<&str> = available_tools.iter().map(String::as_str).collect();
    tools.sort_unstable();

    let mut hasher = Sha256::new();
    for tool in tools {
        hasher.update(tool.as_bytes());
        hasher.update([0]);
    }
    hasher.update([0xfe]);
    for (id, source_ref, db_hash, central_path) in candidates {
        hasher.update(id.as_bytes());
        hasher.update([0]);
        hasher.update(source_ref.as_bytes());
        hasher.update([0]);
        hasher.update(db_hash.as_bytes());
        for path in [source_ref, central_path] {
            hasher.update([0]);
            hasher.update(dir_content_fingerprint(path).as_bytes());
        }
        hasher.update([0xff]);
    }
    Some(hex::encode(hasher.finalize()))
}

pub fn backfill_stranded_agent_targets(store: &SkillStore) -> usize {
    let all_managed = store.get_all_skills().unwrap_or_default();
    let all_targets = store.get_all_targets().unwrap_or_default();

    let disabled = tool_service::get_disabled_tools(store);
    let adapters = tool_adapters::all_tool_adapters(store);
    let available_tools: Vec<String> = adapters
        .iter()
        .filter(|adapter| adapter.is_installed() && !disabled.contains(&adapter.key))
        .map(|adapter| adapter.key.clone())
        .collect();

    // Cheap in-memory pre-check: a stranded skill carries a `source_ref` but has
    // no target row. When nothing is stranded there is nothing to repair, so we
    // skip the filesystem scan entirely.
    let Some(signature) =
        stranded_candidate_signature(&all_managed, &all_targets, &available_tools)
    else {
        return 0;
    };

    // Second gate (#248): the scan below reads and hashes every agent's local
    // skills - ~8s on real libraries. Some candidates can never be repaired
    // (diverged locals we intentionally skip, or skills with no matching local
    // file), so `has_candidate` alone stayed true forever and re-ran the full
    // scan on EVERY launch. Skip when the stranded set is byte-identical to the
    // one we already attempted; a newly-stranded skill, a newly available
    // adapter, or an on-disk change to a candidate (see the signature docs)
    // re-arms the scan.
    if store
        .get_setting(BACKFILL_SIG_KEY)
        .ok()
        .flatten()
        .as_deref()
        == Some(signature.as_str())
    {
        return 0;
    }

    let mut repaired = 0usize;

    for adapter in &adapters {
        if !adapter.is_installed() || disabled.contains(&adapter.key) {
            continue;
        }
        let targets = store.get_all_targets().unwrap_or_default();

        for skill in read_agent_local_skills(adapter) {
            let canonical = std::fs::canonicalize(&skill.path).ok();
            let Some(matched) = all_managed
                .iter()
                .find(|managed| source_ref_matches_skill_path(&skill.path, canonical.as_ref(), managed))
            else {
                continue;
            };

            if targets
                .iter()
                .any(|t| t.skill_id == matched.id && t.tool == adapter.key)
            {
                continue;
            }

            // Only safe when the local copy still equals center: the sync below
            // rewrites the agent artifact from central, so a diverged local would
            // lose its newer edits. Reuse the workspace's own classifier (which
            // also recomputes the live center hash when the DB hash is stale) so
            // we repair exactly the skills the UI shows as in-sync, no more.
            if classify_sync_status(&skill, Some(matched)) != "in_sync" {
                log::info!(
                    "backfill: skipping diverged stranded skill '{}' on agent '{}' (needs manual action)",
                    matched.name,
                    adapter.key
                );
                continue;
            }

            // The scan snapshot above can be seconds old on a large library, and
            // we now run concurrently with the user (post-#248 the backfill is
            // off the setup path). Re-hash both sides of THIS skill immediately
            // before writing so an edit made since the scan is never clobbered
            // by the central copy. One dir each — cheap. Not by hash, which does
            // not see an edited `.gitignore`. Fail closed: if either side can't
            // be read, don't write.
            let local_path = Path::new(&skill.path);
            let center_path = Path::new(&matched.central_path);
            let fresh_match = local_path.exists()
                && sync_engine::copy_is_unedited(local_path, center_path, &[]).unwrap_or(false);
            if !fresh_match {
                log::info!(
                    "backfill: skipping stranded skill '{}' on agent '{}': content changed since scan",
                    matched.name,
                    adapter.key
                );
                continue;
            }

            // AdoptExisting: this repairs a target row that was never written,
            // so no record vouches for the directory. The comparison
            // above is what makes overwriting it safe.
            match scenario_service::sync_single_skill_to_tool(
                store,
                &matched.id,
                &adapter.key,
                scenario_service::DeployIntent::AdoptExisting(local_path),
            ) {
                Ok(()) => {
                    repaired += 1;
                    log::info!(
                        "backfill: registered missing sync target for stranded skill '{}' on agent '{}'",
                        matched.name,
                        adapter.key
                    );
                }
                Err(err) => log::warn!(
                    "backfill: failed to repair stranded skill '{}' on agent '{}': {}",
                    matched.name,
                    adapter.key,
                    err
                ),
            }
        }
    }

    if repaired > 0 {
        log::info!("backfill: repaired {repaired} stranded agent skill target(s)");
    }

    // Record the stranded set that remains AFTER repairing so an unchanged set
    // won't trigger the expensive scan again next launch. Recomputed from fresh
    // targets (repairs above added rows) so it converges in a single launch:
    // repaired skills drop out, and only the genuinely un-repairable ones seed
    // the gate. Best-effort: a failed write just means we re-scan next time.
    let post_targets = store.get_all_targets().unwrap_or_default();
    match stranded_candidate_signature(&all_managed, &post_targets, &available_tools) {
        Some(remaining_sig) => {
            let _ = store.set_setting(BACKFILL_SIG_KEY, &remaining_sig);
        }
        // Everything got repaired: clear the gate so a future stranded skill is
        // never masked by a stale signature.
        None => {
            let _ = store.set_setting(BACKFILL_SIG_KEY, "");
        }
    }

    repaired
}

#[tauri::command]
pub async fn update_global_local_skill_from_center(
    store: State<'_, Arc<SkillStore>>,
    agent: String,
    skill_relative_path: String,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        update_agent_local_skill_from_center(&store, &agent, &skill_relative_path)
    })
    .await?
}

fn update_agent_local_skill_from_center(
    store: &SkillStore,
    agent: &str,
    skill_relative_path: &str,
) -> Result<(), AppError> {
    let _lock =
        RepoLock::acquire_foreground("update agent skill from center").map_err(AppError::io)?;
    let adapter = adapter_for_agent(store, agent)?;
    let skill = find_agent_skill(&adapter, skill_relative_path)?;
    let all_managed = store.get_all_skills().unwrap_or_default();
    let all_targets = store.get_all_targets().unwrap_or_default();
    let managed = find_verified_center_match(&skill, &all_managed, &all_targets)
        .ok_or_else(|| AppError::not_found("No matching managed skill in center"))?;

    if classify_sync_status(&skill, Some(managed)) == "project_newer" {
        return Err(AppError::invalid_input(
            "Local skill is newer than the Skills Center version",
        ));
    }

    let skills_root = adapter.skills_dir();
    let target_path = PathBuf::from(&skill.path);
    ensure_agent_skill_path(&target_path, &skills_root)?;

    let source = PathBuf::from(&managed.central_path);
    let configured_mode = store.get_setting("sync_mode").map_err(AppError::db)?;
    let mode = sync_engine::sync_mode_for_tool(agent, configured_mode.as_deref());
    // The replacement below turns the agent's real directory into a deployment
    // of central; any source_ref naming it must be re-pointed first, exactly
    // like an adoption (#425).
    scenario_service::detach_source_refs_from_adoption_target(store, Path::new(&target_path))?;
    // UserConfirmed: an explicit "update this agent copy from center" on a
    // skill the user picked, already guarded by the project_newer check above.
    // The target is a discovered agent skill dir, which carries no target row.
    sync_engine::sync_skill(
        &source,
        &target_path,
        mode,
        sync_engine::ReplacePolicy::UserConfirmed,
    )
    .map_err(AppError::io)?;
    Ok(())
}

#[tauri::command]
pub async fn delete_global_local_skill(
    store: State<'_, Arc<SkillStore>>,
    agent: String,
    skill_relative_path: String,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        delete_agent_local_skill(&store, &agent, &skill_relative_path)
    })
    .await?
}

fn delete_agent_local_skill(
    store: &SkillStore,
    agent: &str,
    skill_relative_path: &str,
) -> Result<(), AppError> {
    let adapter = adapter_for_agent(store, agent)?;
    let skill = find_agent_skill(&adapter, skill_relative_path)?;

    let all_managed = store.get_all_skills().unwrap_or_default();
    let all_targets = store.get_all_targets().unwrap_or_default();
    if let Some(managed) = find_verified_center_match(&skill, &all_managed, &all_targets) {
        let still_linked = all_targets
            .iter()
            .any(|t| t.skill_id == managed.id && target_path_equals_skill(&t.target_path, &skill.path));
        if still_linked {
            return Err(AppError::invalid_input(
                "Skill is managed by Skills Center — remove from the agent first.",
            ));
        }
    }

    let skills_root = adapter.skills_dir();
    let target_path = PathBuf::from(&skill.path);
    ensure_agent_skill_path(&target_path, &skills_root)?;
    sync_engine::remove_target(&target_path).map_err(AppError::io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        backfill_stranded_agent_targets, enrich_center_status,
        import_agent_local_skill_to_center, read_shared_skills,
        update_agent_local_skill_from_center,
    };
    use crate::core::content_hash;
    use crate::core::project_scanner::ProjectSkillInfo;
    use crate::core::skill_store::{ScenarioRecord, SkillRecord, SkillStore};
    use crate::core::{
        central_repo, installer, scenario_service, sync_engine, sync_metadata, tool_adapters,
        tool_service,
    };
    use std::collections::HashMap;

    #[test]
    fn importing_nested_hermes_skill_preserves_same_named_category() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));
        let store = SkillStore::new(&temp.path().join("store.db")).unwrap();

        let skills_root = temp.path().join("hermes-skills");
        let nested_skill = skills_root.join("software-development").join("github");
        let other_skill = skills_root.join("github").join("github-auth");
        std::fs::create_dir_all(&nested_skill).unwrap();
        std::fs::create_dir_all(&other_skill).unwrap();
        std::fs::write(nested_skill.join("SKILL.md"), "# github\n").unwrap();
        std::fs::write(other_skill.join("SKILL.md"), "# github-auth\n").unwrap();
        std::fs::write(other_skill.join("mine.txt"), "keep this category").unwrap();
        store
            .set_setting(
                "custom_tool_paths",
                &serde_json::json!({ "hermes": skills_root.to_string_lossy() }).to_string(),
            )
            .unwrap();

        import_agent_local_skill_to_center(&store, "hermes", "software-development/github")
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(other_skill.join("mine.txt")).unwrap(),
            "keep this category"
        );
        let targets = store.get_all_targets().unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].target_path, nested_skill.to_string_lossy());
        assert!(nested_skill.join("SKILL.md").exists());

        let skill_id = targets[0].skill_id.clone();
        scenario_service::sync_single_skill_to_tool(
            &store,
            &skill_id,
            "hermes",
            scenario_service::DeployIntent::Managed,
        )
        .unwrap();
        scenario_service::apply_skills_to_tools(
            &store,
            &[skill_id.clone()],
            &["hermes".to_string()],
            scenario_service::BatchApplyMode::Add,
        )
        .unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_scenario(&ScenarioRecord {
                id: "active".to_string(),
                name: "Active".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: now,
                updated_at: now,
            })
            .unwrap();
        store.add_skill_to_scenario("active", &skill_id).unwrap();
        // Hermes is the only agent the deploy below may reach; the others
        // resolve under the real `$HOME`.
        let others: Vec<String> = tool_adapters::all_tool_adapters(&store)
            .into_iter()
            .map(|adapter| adapter.key)
            .filter(|key| key != "hermes")
            .collect();
        crate::core::tool_service::set_disabled_tools(&store, &others).unwrap();
        store.set_active_scenario("active").unwrap();
        let desired = scenario_service::collect_scenario_sync_targets(&store, "active").unwrap();
        assert_eq!(desired.len(), 1);
        assert_eq!(desired[0].target, nested_skill);
        scenario_service::deploy_skill_to_enabled_agents(&store, &skill_id).unwrap();
        assert!(!skills_root.join("github").join("SKILL.md").exists());
        assert_eq!(
            std::fs::read_to_string(other_skill.join("mine.txt")).unwrap(),
            "keep this category"
        );
        assert_eq!(
            store.get_all_targets().unwrap()[0].target_path,
            nested_skill.to_string_lossy()
        );

        // Hermes pointed at another spelling of the same folder: the nested
        // deployment is still where it reads, so a sync keeps it in place
        // instead of moving it out and redeploying at the top level.
        #[cfg(unix)]
        {
            let alias = temp.path().join("hermes-alias");
            std::os::unix::fs::symlink(&skills_root, &alias).unwrap();
            store
                .set_setting(
                    "custom_tool_paths",
                    &serde_json::json!({ "hermes": alias.to_string_lossy() }).to_string(),
                )
                .unwrap();
            let desired =
                scenario_service::collect_scenario_sync_targets(&store, "active").unwrap();
            let refused = scenario_service::sync_desired_targets(&store, &desired).unwrap();
            assert!(refused.is_empty(), "{refused:?}");
            let outcome =
                scenario_service::deploy_skill_to_enabled_agents(&store, &skill_id).unwrap();
            assert!(outcome.failed.is_empty(), "{outcome:?}");
            assert!(nested_skill.join("SKILL.md").exists());
            assert!(!skills_root.join("github").join("SKILL.md").exists());
            assert_eq!(
                std::fs::read_to_string(other_skill.join("mine.txt")).unwrap(),
                "keep this category"
            );
        }

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn importing_agent_local_skill_survives_reindex_without_joining_scenario() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Local test skill\n---\n",
        )
        .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_scenario(&ScenarioRecord {
                id: "active".to_string(),
                name: "Active".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: now,
                updated_at: now,
            })
            .unwrap();
        store.set_active_scenario("active").unwrap();

        // Start with a non-empty snapshot, as in an already-used library.
        // An entirely empty snapshot has a separate startup recovery path.
        let baseline_dir = skills_root.join("baseline");
        std::fs::create_dir_all(&baseline_dir).unwrap();
        std::fs::write(baseline_dir.join("SKILL.md"), "# baseline\n").unwrap();
        import_agent_local_skill_to_center(&store, "test_agent", "baseline").unwrap();
        sync_metadata::write_all_from_db(&store).unwrap();

        import_agent_local_skill_to_center(&store, "test_agent", "local-tool").unwrap();
        let imported_id = store
            .get_all_skills()
            .unwrap()
            .into_iter()
            .find(|skill| skill.name == "local-tool")
            .unwrap()
            .id;

        drop(store);
        let store = SkillStore::new(&db_path).unwrap();
        sync_metadata::reindex_from_metadata(&store).unwrap();

        let skills = store.get_all_skills().unwrap();
        assert_eq!(
            skills.len(),
            2,
            "workspace upload must survive startup reindex"
        );
        let imported = store.get_skill_by_id(&imported_id).unwrap().unwrap();
        // Importing must NOT silently enroll the skill into the active scenario.
        assert!(store
            .get_scenarios_for_skill(&imported_id)
            .unwrap()
            .is_empty());
        // But it MUST register a managed sync target for the importing agent,
        // pointed at the skill's actual on-disk location, so the workspace
        // recognizes it as managed and shows its delete button.
        let targets = store.get_targets_for_skill(&imported_id).unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].skill_id, imported_id);
        assert_eq!(targets[0].tool, "test_agent");
        assert_eq!(targets[0].target_path, skill_dir.to_string_lossy());

        // The on-disk artifact must be a sync_engine-owned symlink resolving to
        // the central copy — NOT the user's original real directory. This is
        // the property that makes a later unsync safe: removing the target only
        // drops the managed link, leaving the central skill intact.
        let meta = std::fs::symlink_metadata(&skill_dir).unwrap();
        assert!(meta.file_type().is_symlink());
        assert_eq!(
            std::fs::canonicalize(&skill_dir).unwrap(),
            std::fs::canonicalize(&imported.central_path).unwrap()
        );

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn skills_from_other_folders_name_their_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let own_dir = tmp.path().join("own");
        let shared_dir = tmp.path().join("shared");
        for (dir, name) in [(&own_dir, "alpha"), (&shared_dir, "beta")] {
            let skill = dir.join(name);
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(skill.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
        }
        let path = |dir: &std::path::Path| dir.to_string_lossy().to_string();
        let adapter = tool_adapters::ToolAdapter {
            key: "test_agent".into(),
            display_name: "Test Agent".into(),
            relative_skills_dir: String::new(),
            relative_detect_dir: String::new(),
            additional_detect_dirs: vec![],
            // Its own folder under another spelling and a missing one are left out.
            additional_scan_dirs: vec![
                path(&own_dir.join(".")),
                path(&tmp.path().join("missing")),
                path(&shared_dir),
            ],
            override_skills_dir: Some(path(&own_dir)),
            is_custom: true,
            recursive_scan: false,
            project_relative_skills_dir: None,
            category: Default::default(),
        };

        assert_eq!(adapter.also_reads(), [shared_dir.clone()]);
        let shared = read_shared_skills(&adapter);
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].name, "beta");
        assert_eq!(shared[0].shared_from, Some(path(&shared_dir)));
    }

    #[test]
    fn enriching_agent_local_skills_copies_center_tags() {
        let skill = ProjectSkillInfo {
            name: "local-tool".to_string(),
            dir_name: "local-tool".to_string(),
            relative_path: "local-tool".to_string(),
            description: Some("Agent copy".to_string()),
            path: "/tmp/agent-skills/local-tool".to_string(),
            files: vec![],
            enabled: true,
            agent: "test_agent".to_string(),
            agent_display_name: "Test Agent".to_string(),
            tags: Vec::new(),
            in_center: false,
            sync_status: "project_only".to_string(),
            center_skill_id: None,
            shared_from: None,
            last_modified_at: None,
            content_hash: Some("same-hash".to_string()),
        };

        let managed = SkillRecord {
            id: "center-id".to_string(),
            name: "local-tool".to_string(),
            description: Some("Center copy".to_string()),
            source_type: "local".to_string(),
            source_ref: None,
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: "/tmp/center/local-tool".to_string(),
            content_hash: Some("same-hash".to_string()),
            enabled: true,
            created_at: 0,
            updated_at: 0,
            status: "ok".to_string(),
            update_status: "local_only".to_string(),
            last_checked_at: Some(0),
            last_check_error: None,
        };

        let mut tags_map = HashMap::new();
        tags_map.insert(
            "center-id".to_string(),
            vec!["create".to_string(), "manage".to_string()],
        );

        let enriched = enrich_center_status(vec![skill], &[managed], &[], &tags_map);
        assert_eq!(enriched[0].center_skill_id.as_deref(), Some("center-id"));
        assert_eq!(
            enriched[0].tags,
            vec!["create".to_string(), "manage".to_string()]
        );
    }

    #[test]
    fn importing_agent_local_skill_does_not_overwrite_name_only_center_match() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let center_source = temp.path().join("center-source");
        std::fs::create_dir_all(&center_source).unwrap();
        std::fs::write(
            center_source.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Center copy\n---\ncenter\n",
        )
        .unwrap();
        let existing = installer::install_from_local(&center_source, Some("local-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "existing-center".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(center_source.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nagent\n",
        )
        .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        import_agent_local_skill_to_center(&store, "test_agent", "local-tool").unwrap();

        let skills = store.get_all_skills().unwrap();
        assert_eq!(skills.len(), 2);
        let original_content =
            std::fs::read_to_string(std::path::Path::new(&existing.central_path).join("SKILL.md"))
                .unwrap();
        assert!(original_content.contains("Center copy"));
        assert!(skills.iter().any(|skill| skill.name == "local-tool-2"));

        central_repo::set_test_base_dir_override(None);
    }

    /// The match's library directory is replaced in place, so a record that
    /// points outside the library is refused and that folder kept (#422).
    #[test]
    fn importing_over_a_match_recorded_outside_the_library_is_refused() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));
        let store = SkillStore::new(&temp.path().join("store.db")).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(skill_dir.join("SKILL.md"), "---\nname: local-tool\n---\nlocal\n").unwrap();

        let outside = central_repo::skills_dir().join("../outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), "mine").unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "existing-center".to_string(),
                name: "local-tool".to_string(),
                description: None,
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: outside.to_string_lossy().to_string(),
                content_hash: None,
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();
        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([{
                    "key": "test_agent",
                    "display_name": "Test Agent",
                    "skills_dir": skills_root.to_string_lossy(),
                    "project_relative_skills_dir": ".test-agent/skills"
                }])
                .to_string(),
            )
            .unwrap();

        let result = import_agent_local_skill_to_center(&store, "test_agent", "local-tool");
        central_repo::set_test_base_dir_override(None);
        assert!(result.is_err(), "got {result:?}");
        assert_eq!(std::fs::read_to_string(outside.join("keep.txt")).unwrap(), "mine");
        assert!(!outside.join("SKILL.md").exists());
    }

    #[test]
    fn importing_verified_center_match_reuses_skill_and_attaches_target() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nlocal\n",
        )
        .unwrap();

        // Pre-existing center skill whose source_ref points at the local skill,
        // so the import resolves to a *verified* match (the existing-match
        // branch) rather than creating a duplicate.
        let existing = installer::install_from_local(&skill_dir, Some("local-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "existing-center".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        import_agent_local_skill_to_center(&store, "test_agent", "local-tool").unwrap();

        // The existing center skill is reused, not duplicated.
        let skills = store.get_all_skills().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "existing-center");

        // And a managed target is attached for the importing agent at the
        // skill's actual on-disk path.
        let targets = store.get_all_targets().unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].skill_id, "existing-center");
        assert_eq!(targets[0].tool, "test_agent");
        assert_eq!(targets[0].target_path, skill_dir.to_string_lossy());

        let rebuilt = SkillStore::new(&temp.path().join("rebuilt.db")).unwrap();
        sync_metadata::reindex_from_metadata(&rebuilt).unwrap();
        assert!(
            rebuilt
                .get_skill_by_id("existing-center")
                .unwrap()
                .is_some(),
            "workspace upload of an existing match must persist sync metadata"
        );

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn backfill_registers_target_for_stranded_in_sync_skill() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nlocal\n",
        )
        .unwrap();

        // A center skill that was uploaded before targets were registered:
        // source_ref points at the agent dir, content matches, but NO target.
        let existing = installer::install_from_local(&skill_dir, Some("local-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "stranded".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        // Stranded precondition: no targets at all.
        assert!(store.get_all_targets().unwrap().is_empty());

        // Equal by hash, which does not see `.gitignore`: not ours to replace.
        std::fs::write(skill_dir.join(".gitignore"), "mine\n").unwrap();
        assert_eq!(backfill_stranded_agent_targets(&store), 0);
        std::fs::remove_file(skill_dir.join(".gitignore")).unwrap();
        store.set_setting(super::BACKFILL_SIG_KEY, "").unwrap();

        let repaired = backfill_stranded_agent_targets(&store);
        assert_eq!(repaired, 1);

        let targets = store.get_all_targets().unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].skill_id, "stranded");
        assert_eq!(targets[0].tool, "test_agent");
        assert_eq!(targets[0].target_path, skill_dir.to_string_lossy());

        // Idempotent: a second run sees the target and repairs nothing.
        assert_eq!(backfill_stranded_agent_targets(&store), 0);
        assert_eq!(store.get_all_targets().unwrap().len(), 1);

        // After a full repair the gate is cleared (empty), not left pointing at
        // a stale set, so a future stranded skill is never masked.
        assert_eq!(
            store
                .get_setting(super::BACKFILL_SIG_KEY)
                .unwrap()
                .as_deref(),
            Some("")
        );

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn backfill_repoints_source_ref_when_adopting_the_import_source_dir() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("imported-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: imported-tool\ndescription: Agent copy\n---\nlocal\n",
        )
        .unwrap();

        // The #425 shape: an *imported* skill whose source_ref names the agent
        // directory it was imported from. The importer records no target row,
        // so the backfill below is about to adopt that very directory as a
        // deployment.
        let existing = installer::install_from_local(&skill_dir, Some("imported-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "imported".to_string(),
                name: "imported-tool".to_string(),
                description: existing.description.clone(),
                source_type: "import".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        // Stranded precondition: no targets at all.
        assert!(store.get_all_targets().unwrap().is_empty());

        let repaired = backfill_stranded_agent_targets(&store);
        assert_eq!(repaired, 1);

        // The adoption must have re-pointed source_ref at the central copy
        // before replacing the directory: the agent dir is now a deployment,
        // and a deployment can be removed at any time.
        let skill = store.get_skill_by_id("imported").unwrap().unwrap();
        assert_eq!(
            skill.source_ref.as_deref(),
            Some(existing.central_path.to_string_lossy().to_string().as_str())
        );

        // Simulate the agent cleaning up a deployment it does not recognize
        // (what WorkBuddy did in #425): the source_ref must keep resolving, so
        // the update check reports `up_to_date` instead of `source_missing`.
        sync_engine::remove_target(&skill_dir).unwrap();
        assert!(std::path::Path::new(skill.source_ref.as_deref().unwrap()).exists());

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn importing_an_agent_local_skill_leaves_source_ref_pointing_at_central() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Local test skill\n---\n",
        )
        .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        import_agent_local_skill_to_center(&store, "test_agent", "local-tool").unwrap();

        let skills = store.get_all_skills().unwrap();
        assert_eq!(skills.len(), 1);
        // Importing adopts the agent directory as a managed deployment, so the
        // recorded source must be the central copy — not the agent path that
        // just became a removable link (#425).
        assert_eq!(
            skills[0].source_ref.as_deref(),
            Some(skills[0].central_path.as_str())
        );

        // Removing that deployment later (agent cleanup, or an undeploy) must
        // not dangle the source.
        sync_engine::remove_target(&skill_dir).unwrap();
        assert!(std::path::Path::new(skills[0].source_ref.as_deref().unwrap()).exists());

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn stranded_signature_reflects_set_not_row_order() {
        let skill = |id: &str, source_ref: Option<&str>| SkillRecord {
            id: id.to_string(),
            name: id.to_string(),
            description: None,
            source_type: "local".to_string(),
            source_ref: source_ref.map(str::to_string),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: String::new(),
            content_hash: None,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            status: "ok".to_string(),
            update_status: "local_only".to_string(),
            last_checked_at: None,
            last_check_error: None,
        };

        // No source_ref, or already targeted → not stranded → no signature.
        assert_eq!(
            super::stranded_candidate_signature(&[skill("a", None)], &[], &[]),
            None
        );

        let a = skill("a", Some("/x"));
        let b = skill("b", Some("/y"));
        let sig_ab = super::stranded_candidate_signature(&[a.clone(), b.clone()], &[], &[]);
        let sig_ba = super::stranded_candidate_signature(&[b, a], &[], &[]);
        assert!(sig_ab.is_some());
        // Order-independent: same set → same signature.
        assert_eq!(sig_ab, sig_ba);
        // Different set → different signature.
        assert_ne!(
            sig_ab,
            super::stranded_candidate_signature(&[skill("a", Some("/x"))], &[], &[])
        );
        // Same skill id but a changed source path must re-arm the backfill scan;
        // otherwise a repaired/imported path change could remain hidden behind
        // an old startup gate.
        assert_ne!(
            super::stranded_candidate_signature(&[skill("a", Some("/x"))], &[], &[]),
            super::stranded_candidate_signature(&[skill("a", Some("/new-x"))], &[], &[])
        );
        // A tool becoming available (installed/enabled) must re-arm the scan:
        // the unchanged candidate might be repairable on the new tool.
        assert_ne!(
            super::stranded_candidate_signature(&[skill("a", Some("/x"))], &[], &[]),
            super::stranded_candidate_signature(
                &[skill("a", Some("/x"))],
                &[],
                &["claude".to_string()]
            )
        );
        // ...but the adapter ORDER must not matter.
        assert_eq!(
            super::stranded_candidate_signature(
                &[skill("a", Some("/x"))],
                &[],
                &["claude".to_string(), "codex".to_string()]
            ),
            super::stranded_candidate_signature(
                &[skill("a", Some("/x"))],
                &[],
                &["codex".to_string(), "claude".to_string()]
            )
        );
    }

    #[test]
    fn backfill_skips_scan_when_candidate_signature_unchanged() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nlocal\n",
        )
        .unwrap();

        let existing = installer::install_from_local(&skill_dir, Some("local-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "stranded".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        // Pre-seed the gate with the CURRENT stranded set's signature, as if a
        // previous launch already attempted (and could not finish repairing) it.
        // Computed exactly the way backfill computes it (same adapter set).
        let disabled = tool_service::get_disabled_tools(&store);
        let available: Vec<String> = tool_adapters::all_tool_adapters(&store)
            .iter()
            .filter(|a| a.is_installed() && !disabled.contains(&a.key))
            .map(|a| a.key.clone())
            .collect();
        let sig = super::stranded_candidate_signature(
            &store.get_all_skills().unwrap(),
            &store.get_all_targets().unwrap(),
            &available,
        )
        .unwrap();
        store.set_setting(super::BACKFILL_SIG_KEY, &sig).unwrap();

        // The skill IS repairable, but the matching gate short-circuits the
        // expensive filesystem scan (#248): nothing is scanned or repaired.
        assert_eq!(backfill_stranded_agent_targets(&store), 0);
        assert!(store.get_all_targets().unwrap().is_empty());

        // Divergence changes the candidate's content fingerprint → the gate
        // re-arms → the scan runs but correctly refuses to repair a diverged
        // local (that could clobber newer local edits); the attempt re-seeds
        // the gate with the diverged state.
        let skill_md = skill_dir.join("SKILL.md");
        let original = std::fs::read(&skill_md).unwrap();
        std::fs::write(
            &skill_md,
            "---\nname: local-tool\ndescription: Agent copy\n---\nedited locally\n",
        )
        .unwrap();
        assert_eq!(backfill_stranded_agent_targets(&store), 0);
        assert!(store.get_all_targets().unwrap().is_empty());

        // Restoring the local copy to match center must re-arm once more and
        // now complete the repair — "candidate set unchanged" is not
        // "repairability unchanged".
        std::fs::write(&skill_md, original).unwrap();
        assert_eq!(backfill_stranded_agent_targets(&store), 1);
        assert_eq!(store.get_all_targets().unwrap().len(), 1);

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn backfill_rearms_when_adapter_becomes_available() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nlocal\n",
        )
        .unwrap();

        let existing = installer::install_from_local(&skill_dir, Some("local-tool")).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_skill(&SkillRecord {
                id: "stranded".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(existing.content_hash.clone()),
                enabled: true,
                created_at: now,
                updated_at: now,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(now),
                last_check_error: None,
            })
            .unwrap();

        // Seed the gate exactly as the previous launch's backfill would have,
        // BEFORE the matching agent is configured (its key absent from the
        // available set).
        let disabled = tool_service::get_disabled_tools(&store);
        let available: Vec<String> = tool_adapters::all_tool_adapters(&store)
            .iter()
            .filter(|a| a.is_installed() && !disabled.contains(&a.key))
            .map(|a| a.key.clone())
            .collect();
        let sig = super::stranded_candidate_signature(
            &store.get_all_skills().unwrap(),
            &store.get_all_targets().unwrap(),
            &available,
        )
        .unwrap();
        store.set_setting(super::BACKFILL_SIG_KEY, &sig).unwrap();

        // Now the agent appears (installed + enabled): the availability change
        // alone must invalidate the gate and let the repair run.
        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        assert_eq!(backfill_stranded_agent_targets(&store), 1);
        assert_eq!(store.get_all_targets().unwrap().len(), 1);

        central_repo::set_test_base_dir_override(None);
    }

    #[test]
    fn pulling_from_center_rejects_newer_local_skill() {
        let _guard = central_repo::test_base_dir_lock();
        let temp = tempfile::tempdir().unwrap();
        central_repo::set_test_base_dir_override(Some(temp.path().join("center")));

        let db_path = temp.path().join("store.db");
        let store = SkillStore::new(&db_path).unwrap();

        let center_source = temp.path().join("center-source");
        std::fs::create_dir_all(&center_source).unwrap();
        std::fs::write(
            center_source.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Center copy\n---\ncenter\n",
        )
        .unwrap();
        let existing = installer::install_from_local(&center_source, Some("local-tool")).unwrap();

        let skills_root = temp.path().join("agent-skills");
        let skill_dir = skills_root.join("local-tool");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-tool\ndescription: Agent copy\n---\nagent newer\n",
        )
        .unwrap();
        // "Newer" has to be true on disk. Both copies are written in the same
        // instant here, and the guard compares real mtimes on both sides — a
        // stale `updated_at` on the center row no longer stands in for age.
        let local_file = std::fs::File::options()
            .write(true)
            .open(skill_dir.join("SKILL.md"))
            .unwrap();
        let newer = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        local_file
            .set_times(std::fs::FileTimes::new().set_modified(newer))
            .unwrap();

        store
            .set_setting(
                "custom_tools",
                &serde_json::json!([
                    {
                        "key": "test_agent",
                        "display_name": "Test Agent",
                        "skills_dir": skills_root.to_string_lossy(),
                        "project_relative_skills_dir": ".test-agent/skills"
                    }
                ])
                .to_string(),
            )
            .unwrap();

        store
            .insert_skill(&SkillRecord {
                id: "existing-center".to_string(),
                name: "local-tool".to_string(),
                description: existing.description.clone(),
                source_type: "local".to_string(),
                source_ref: Some(skill_dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: existing.central_path.to_string_lossy().to_string(),
                content_hash: Some(content_hash::hash_directory(&existing.central_path).unwrap()),
                enabled: true,
                created_at: 0,
                updated_at: 0,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: Some(0),
                last_check_error: None,
            })
            .unwrap();

        let result = update_agent_local_skill_from_center(&store, "test_agent", "local-tool");
        assert!(result.is_err());
        let local_content = std::fs::read_to_string(skill_dir.join("SKILL.md")).unwrap();
        assert!(local_content.contains("agent newer"));

        central_repo::set_test_base_dir_override(None);
    }
}
