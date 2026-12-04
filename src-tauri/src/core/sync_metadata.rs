use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;
use walkdir::WalkDir;

use super::central_repo;
use super::content_hash;
use super::file_watcher;
use super::repo_lock::RepoLock;
use super::skill_metadata;
use super::skill_store::{ScenarioRecord, SkillRecord, SkillStore};
use super::sync_engine;

const SCHEMA_VERSION: u32 = 1;
const APP_MIN_VERSION: &str = "2.0.0";
const MAX_SKILL_DEPTH: usize = 6;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct DiskReconcileSummary {
    pub adopted: usize,
    pub removed: usize,
    pub renamed: usize,
    pub updated: usize,
}

impl DiskReconcileSummary {
    pub fn changed(&self) -> bool {
        self.adopted > 0 || self.removed > 0 || self.renamed > 0 || self.updated > 0
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SchemaFile {
    pub schema_version: u32,
    pub app_min_version: String,
    pub created_by: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceMeta {
    #[serde(rename = "type")]
    pub source_type: String,
    #[serde(rename = "ref")]
    pub ref_: Option<String>,
    pub subpath: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillMetaFile {
    pub schema_version: u32,
    pub skill_id: String,
    /// Installed name, independent of the upstream SKILL.md. Optional for
    /// snapshots written before names were persisted in sync metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub path: String,
    pub path_key: String,
    pub enabled: bool,
    pub tags: Vec<String>,
    pub source: SourceMeta,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ScenarioMetaFile {
    pub schema_version: u32,
    pub scenario_id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ScenarioSkillMetaFile {
    pub schema_version: u32,
    pub scenario_id: String,
    pub skill_id: String,
    pub sort_order: i32,
    pub tools: BTreeMap<String, bool>,
}

/// Reindex refused: the metadata lists no skills while the central repo has
/// skill directories (applying it would empty the library). Typed so startup
/// can tell it apart from other failures.
#[derive(Debug)]
pub struct EmptySkillMetadata;

impl std::fmt::Display for EmptySkillMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "sync metadata contains no skills, but the central repository contains skill directories",
        )
    }
}

impl std::error::Error for EmptySkillMetadata {}

pub fn metadata_dir() -> PathBuf {
    central_repo::skills_dir().join(".skills-manager")
}

pub fn metadata_exists() -> bool {
    metadata_dir().join("schema.json").exists()
        || metadata_dir().join("skills").is_dir()
        || metadata_dir().join("scenarios").is_dir()
}

pub fn has_complete_skill_snapshot() -> bool {
    metadata_dir().join("schema.json").is_file() && metadata_dir().join("skills").is_dir()
}

#[allow(dead_code)]
pub fn write_all_from_db(store: &SkillStore) -> Result<()> {
    // Foreground wait: this runs at startup and from CLI preset/enable
    // commands, which must succeed (startup aborts on error), not skip.
    let _lock = RepoLock::acquire_foreground("write sync metadata")?;
    write_all_from_db_unlocked(store)
}

/// Runs `f` while holding the central-repo lock. Callers are user-initiated
/// operations (set tags, delete, preset edits, imports), so we wait out
/// transient contention with background work instead of failing fast.
pub(crate) fn with_repo_lock<T, F>(operation: &str, f: F) -> Result<T>
where
    F: FnOnce() -> Result<T>,
{
    let _lock = RepoLock::acquire_foreground(operation)?;
    f()
}

pub(crate) fn write_all_from_db_unlocked(store: &SkillStore) -> Result<()> {
    file_watcher::mute_self_writes(&metadata_dir());
    ensure_metadata_dirs()?;
    write_schema()?;
    write_skill_records_from_db(store)?;
    write_scenario_records_from_db(store)?;
    remove_stale_metadata_files(store)?;
    Ok(())
}

/// Rewrite one preset member's file, which holds its per-agent toggles, for
/// callers that change only that member. `write_all_from_db_unlocked` fsyncs
/// every metadata file, too slow for commands that run once per (skill, agent)
/// pair. Without a complete scenario snapshot the reindex leaves memberships
/// to the database, so there is nothing to keep in step.
pub(crate) fn write_scenario_skill_unlocked(
    store: &SkillStore,
    scenario_id: &str,
    skill_id: &str,
) -> Result<()> {
    if !metadata_has_complete_scenario_snapshot() {
        return Ok(());
    }
    file_watcher::mute_self_writes(&metadata_dir());
    let skill_ids = store.get_skill_ids_for_scenario(scenario_id)?;
    let Some(index) = skill_ids.iter().position(|id| id == skill_id) else {
        return Ok(());
    };
    let tools = store
        .get_scenario_skill_tool_toggles(scenario_id, skill_id)?
        .into_iter()
        .map(|toggle| (toggle.tool, toggle.enabled))
        .collect::<BTreeMap<_, _>>();
    write_membership_file(&ScenarioSkillMetaFile {
        schema_version: SCHEMA_VERSION,
        scenario_id: scenario_id.to_string(),
        skill_id: skill_id.to_string(),
        sort_order: index as i32,
        tools,
    })
}

/// Discover every valid skill directory under `skills_root` up to
/// [`MAX_SKILL_DEPTH`]. Mirrors the merge validator's walk rules: dot-prefixed
/// directories (`.git`, `.skills-manager`, `.name.staged-*`) and symlinks are
/// skipped, and once a directory contains a skill marker (`SKILL.md`/`skill.md`)
/// its subtree is not descended further.
pub(crate) fn discover_disk_skill_dirs(skills_root: &Path) -> Result<Vec<(String, PathBuf)>> {
    if !skills_root.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let mut walk = WalkDir::new(skills_root)
        .min_depth(1)
        .max_depth(MAX_SKILL_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        });
    while let Some(entry) = walk.next() {
        let entry = entry?;
        if entry.file_type().is_dir() && skill_metadata::is_valid_skill_dir(entry.path()) {
            let relative = entry
                .path()
                .strip_prefix(skills_root)
                .with_context(|| {
                    format!(
                        "discovered skill is outside skills root: {}",
                        entry.path().display()
                    )
                })?
                .components()
                .map(|component| component.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            if !relative.is_empty() {
                found.push((relative, entry.path().to_path_buf()));
            }
            walk.skip_current_dir();
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Reconcile the central `skills/` directory on disk with `.skills-manager/`
/// metadata and SQLite:
/// - Adopts manually copied skill directories into SQLite and `.skills-manager/`
/// - Detects 1-to-1 renames by `content_hash` to preserve `skill_id`, tags, and presets
/// - Cleans up SQLite rows, metadata files, and recorded agent targets for manually deleted dirs
/// - Refreshes metadata and hashes for skills edited directly on disk
pub fn reconcile_disk_skills(store: &SkillStore) -> Result<DiskReconcileSummary> {
    let _lock = RepoLock::acquire_foreground("reconcile disk skills")?;
    reconcile_disk_skills_unlocked(store)
}

pub(crate) fn reconcile_disk_skills_unlocked(store: &SkillStore) -> Result<DiskReconcileSummary> {
    let skills_root = central_repo::skills_dir();
    if !skills_root.is_dir() {
        return Ok(DiskReconcileSummary::default());
    }
    // Verify the library root is readable before treating any child as missing
    // (guards against unmounted external/network volumes wiping the DB).
    fs::read_dir(&skills_root)
        .with_context(|| format!("cannot read skills directory {}", skills_root.display()))?;

    cleanup_temporary_files()?;
    let disk_dirs = discover_disk_skill_dirs(&skills_root)?;
    let db_before: HashMap<String, SkillRecord> = store
        .get_all_skills()?
        .into_iter()
        .map(|skill| (skill.id.clone(), skill))
        .collect();

    if has_complete_skill_snapshot() {
        return reconcile_with_metadata_unlocked(store, &skills_root, &disk_dirs, &db_before);
    }

    if metadata_exists() {
        bail!("incomplete sync metadata snapshot: missing schema.json or skills directory");
    }

    reconcile_without_metadata_unlocked(store, &skills_root, &disk_dirs, &db_before)
}

fn reconcile_with_metadata_unlocked(
    store: &SkillStore,
    skills_root: &Path,
    disk_dirs: &[(String, PathBuf)],
    db_before: &HashMap<String, SkillRecord>,
) -> Result<DiskReconcileSummary> {
    let mut summary = DiskReconcileSummary::default();
    let mut meta_skills = read_skill_files()?;

    if meta_skills.is_empty() && !disk_dirs.is_empty() {
        // Distinguish a wiped-metadata incident (#421) from a brand-new empty
        // library/backup repo where the user dropped their first skills on disk.
        if !db_before.is_empty() || git_head_has_skill_metadata(skills_root) {
            return Err(EmptySkillMetadata.into());
        }
        let mut claimed_keys = HashSet::new();
        let now = chrono::Utc::now().timestamp_millis();
        for (rel, abs) in disk_dirs {
            let key = path_key(rel);
            if !claimed_keys.insert(key) {
                log::warn!(
                    "reconcile: skipping case-colliding skill directory '{}'",
                    rel
                );
                continue;
            }
            let hashed = content_hash::hash_directory_reusing(abs, None);
            adopt_disk_skill_dir(store, abs, &hashed, now)?;
            summary.adopted += 1;
        }
        if summary.adopted > 0 {
            write_all_from_db_unlocked(store)?;
        }
        return Ok(summary);
    }

    ensure_unique_path_keys(&meta_skills)?;

    let mut claimed_keys = HashSet::new();
    let mut missing_indices = Vec::new();
    for (idx, meta) in meta_skills.iter().enumerate() {
        if skills_root.join(&meta.path).is_dir() {
            claimed_keys.insert(meta.path_key.clone());
        } else {
            missing_indices.push(idx);
        }
    }

    let untracked: Vec<(&str, &PathBuf, content_hash::StampedHash)> = disk_dirs
        .iter()
        .filter(|(rel, _)| !claimed_keys.contains(&path_key(rel)))
        .map(|(rel, abs)| {
            let hashed = content_hash::hash_directory_reusing(abs, None);
            (rel.as_str(), abs, hashed)
        })
        .collect();

    let mut consumed_untracked = HashSet::new();
    let mut renamed_meta_indices = HashSet::new();
    if !missing_indices.is_empty() && !untracked.is_empty() {
        let missing_hashes: Vec<(usize, Option<&str>)> = missing_indices
            .iter()
            .map(|&idx| {
                let skill_id = &meta_skills[idx].skill_id;
                let hash = db_before
                    .get(skill_id)
                    .and_then(|record| record.content_hash.as_deref());
                (idx, hash)
            })
            .collect();
        let untracked_hashes: Vec<&str> = untracked
            .iter()
            .map(|(_, _, hashed)| hashed.hash.as_str())
            .collect();
        let matches = match_renames_by_hash(&missing_hashes, &untracked_hashes);

        if !matches.is_empty() {
            file_watcher::mute_self_writes(&metadata_dir());
        }
        for (meta_idx, untracked_idx) in matches {
            let (new_rel, new_abs, _) = &untracked[untracked_idx];
            let new_key = path_key(new_rel);
            if claimed_keys.contains(&new_key) {
                continue;
            }
            let meta = &mut meta_skills[meta_idx];
            let old_abs = skills_root.join(&meta.path);
            meta.path = (*new_rel).to_string();
            meta.path_key = new_key.clone();
            atomic_write_json(
                &metadata_dir()
                    .join("skills")
                    .join(format!("{}.json", meta.skill_id)),
                meta,
            )?;
            repoint_renamed_symlink_targets(store, &meta.skill_id, &old_abs, new_abs);
            claimed_keys.insert(new_key);
            consumed_untracked.insert(untracked_idx);
            renamed_meta_indices.insert(meta_idx);
            summary.renamed += 1;
        }
    }

    for &idx in &missing_indices {
        if renamed_meta_indices.contains(&idx) {
            continue;
        }
        cleanup_removed_skill_targets(store, &meta_skills[idx].skill_id);
        summary.removed += 1;
    }

    reindex_from_metadata_unlocked(store)?;

    for skill in store.get_all_skills()? {
        if let Some(prev) = db_before.get(&skill.id) {
            if prev.content_hash != skill.content_hash
                || prev.name != skill.name
                || prev.description != skill.description
            {
                summary.updated += 1;
            }
        }
    }

    let now = chrono::Utc::now().timestamp_millis();
    for (idx, (rel, abs, hashed)) in untracked.iter().enumerate() {
        if consumed_untracked.contains(&idx) {
            continue;
        }
        let key = path_key(rel);
        if !claimed_keys.insert(key) {
            log::warn!(
                "reconcile: skipping case-colliding skill directory '{}'",
                rel
            );
            continue;
        }
        adopt_disk_skill_dir(store, abs, hashed, now)?;
        summary.adopted += 1;
    }

    if summary.adopted > 0 || summary.removed > 0 || summary.renamed > 0 {
        write_all_from_db_unlocked(store)?;
    }

    Ok(summary)
}

fn reconcile_without_metadata_unlocked(
    store: &SkillStore,
    skills_root: &Path,
    disk_dirs: &[(String, PathBuf)],
    db_before: &HashMap<String, SkillRecord>,
) -> Result<DiskReconcileSummary> {
    let mut summary = DiskReconcileSummary::default();
    let now = chrono::Utc::now().timestamp_millis();
    let stamps = store.get_content_stamps().unwrap_or_else(|err| {
        log::warn!("reconcile: content stamps unreadable, hashing every skill: {err:#}");
        HashMap::new()
    });

    let mut claimed_keys = HashSet::new();
    let mut surviving_ids = Vec::new();
    let mut missing_records: Vec<&SkillRecord> = Vec::new();

    for skill in db_before.values() {
        let dir = Path::new(&skill.central_path);
        if dir.is_dir() && skill_metadata::is_valid_skill_dir(dir) {
            if let Ok(rel) = relative_skill_path(&skill.central_path) {
                claimed_keys.insert(path_key(&rel));
            }
            surviving_ids.push(skill.id.clone());
        } else {
            missing_records.push(skill);
        }
    }

    let untracked: Vec<(&str, &PathBuf, content_hash::StampedHash)> = disk_dirs
        .iter()
        .filter(|(rel, _)| !claimed_keys.contains(&path_key(rel)))
        .map(|(rel, abs)| {
            let hashed = content_hash::hash_directory_reusing(abs, None);
            (rel.as_str(), abs, hashed)
        })
        .collect();

    let mut consumed_untracked = HashSet::new();
    let mut renamed_missing_indices = HashSet::new();
    if !missing_records.is_empty() && !untracked.is_empty() {
        let missing_hashes: Vec<(usize, Option<&str>)> = missing_records
            .iter()
            .enumerate()
            .map(|(idx, skill)| (idx, skill.content_hash.as_deref()))
            .collect();
        let untracked_hashes: Vec<&str> = untracked
            .iter()
            .map(|(_, _, hashed)| hashed.hash.as_str())
            .collect();
        let matches = match_renames_by_hash(&missing_hashes, &untracked_hashes);

        for (missing_idx, untracked_idx) in matches {
            let (new_rel, new_abs, hashed) = &untracked[untracked_idx];
            let new_key = path_key(new_rel);
            if claimed_keys.contains(&new_key) {
                continue;
            }
            let old = missing_records[missing_idx];
            let parsed = skill_metadata::parse_skill_md(new_abs);
            let name = resolved_skill_name(new_abs, parsed.name);
            let updated = SkillRecord {
                name,
                description: parsed.description,
                central_path: new_abs.to_string_lossy().to_string(),
                content_hash: Some(hashed.hash.clone()),
                updated_at: now,
                ..old.clone()
            };
            store.upsert_skill(&updated)?;
            if let Some(stamp) = &hashed.stamp {
                let _ = store.set_content_stamp(&updated.id, stamp, &hashed.hash);
            }
            repoint_renamed_symlink_targets(store, &old.id, Path::new(&old.central_path), new_abs);
            claimed_keys.insert(new_key);
            consumed_untracked.insert(untracked_idx);
            renamed_missing_indices.insert(missing_idx);
            summary.renamed += 1;
        }
    }

    for (idx, skill) in missing_records.iter().enumerate() {
        if renamed_missing_indices.contains(&idx) {
            continue;
        }
        cleanup_removed_skill_targets(store, &skill.id);
        store.delete_skill(&skill.id)?;
        summary.removed += 1;
    }

    for skill_id in surviving_ids {
        let Some(prev) = db_before.get(&skill_id) else {
            continue;
        };
        let skill_dir = Path::new(&prev.central_path);
        let parsed = skill_metadata::parse_skill_md(skill_dir);
        let name = resolved_skill_name(skill_dir, parsed.name);
        let cached = prev
            .content_hash
            .as_deref()
            .and_then(|hash| stamps.get(&skill_id).filter(|(_, stamped)| stamped == hash))
            .map(|(stamp, hash)| (stamp.as_str(), hash.as_str()));
        let hashed = content_hash::hash_directory_reusing(skill_dir, cached);
        let new_hash = Some(hashed.hash.clone());
        if prev.content_hash != new_hash
            || prev.name != name
            || prev.description != parsed.description
        {
            let updated = SkillRecord {
                name,
                description: parsed.description,
                content_hash: new_hash,
                updated_at: now,
                ..prev.clone()
            };
            store.upsert_skill(&updated)?;
            summary.updated += 1;
        }
        if let Some(stamp) = &hashed.stamp {
            let _ = store.set_content_stamp(&skill_id, stamp, &hashed.hash);
        }
    }

    for (idx, (rel, abs, hashed)) in untracked.iter().enumerate() {
        if consumed_untracked.contains(&idx) {
            continue;
        }
        let key = path_key(rel);
        if !claimed_keys.insert(key) {
            log::warn!(
                "reconcile: skipping case-colliding skill directory '{}'",
                rel
            );
            continue;
        }
        adopt_disk_skill_dir(store, abs, hashed, now)?;
        summary.adopted += 1;
    }

    let _ = skills_root;
    if summary.adopted > 0 || summary.removed > 0 || summary.renamed > 0 {
        write_all_from_db_unlocked(store)?;
    }

    Ok(summary)
}

pub(crate) fn resolved_skill_name(skill_dir: &Path, parsed_name: Option<String>) -> String {
    let inferred = skill_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown-skill".to_string());
    parsed_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(inferred)
}

fn adopt_disk_skill_dir(
    store: &SkillStore,
    skill_dir: &Path,
    hashed: &content_hash::StampedHash,
    now: i64,
) -> Result<String> {
    let parsed = skill_metadata::parse_skill_md(skill_dir);
    let name = resolved_skill_name(skill_dir, parsed.name);
    let id = uuid::Uuid::new_v4().to_string();
    let record = SkillRecord {
        id: id.clone(),
        name,
        description: parsed.description,
        source_type: "local".to_string(),
        source_ref: None,
        source_ref_resolved: None,
        source_subpath: None,
        source_branch: None,
        source_revision: None,
        remote_revision: None,
        central_path: skill_dir.to_string_lossy().to_string(),
        content_hash: Some(hashed.hash.clone()),
        enabled: true,
        created_at: now,
        updated_at: now,
        status: "ok".to_string(),
        update_status: "local_only".to_string(),
        last_checked_at: Some(now),
        last_check_error: None,
    };
    store.insert_skill(&record)?;
    if let Some(stamp) = &hashed.stamp {
        if let Err(err) = store.set_content_stamp(&id, stamp, &hashed.hash) {
            log::warn!("reconcile: cannot record content stamp for {id}: {err:#}");
        }
    }
    log::info!(
        "reconcile: adopted skill '{}' ({id}) from {}",
        record.name,
        skill_dir.display()
    );
    Ok(id)
}

/// Pair missing tracked skills with newly discovered untracked directories when
/// a `content_hash` appears exactly once on each side (unambiguous rename/move).
fn match_renames_by_hash(
    missing: &[(usize, Option<&str>)],
    untracked_hashes: &[&str],
) -> Vec<(usize, usize)> {
    let mut missing_counts: HashMap<&str, usize> = HashMap::new();
    for (_, hash) in missing {
        if let Some(h) = hash {
            *missing_counts.entry(*h).or_insert(0) += 1;
        }
    }
    let mut untracked_counts: HashMap<&str, usize> = HashMap::new();
    let mut untracked_index: HashMap<&str, usize> = HashMap::new();
    for (idx, &hash) in untracked_hashes.iter().enumerate() {
        *untracked_counts.entry(hash).or_insert(0) += 1;
        untracked_index.insert(hash, idx);
    }

    let mut matched = Vec::new();
    for &(missing_idx, hash) in missing {
        let Some(h) = hash else {
            continue;
        };
        if missing_counts.get(h) == Some(&1) && untracked_counts.get(h) == Some(&1) {
            if let Some(&untracked_idx) = untracked_index.get(h) {
                matched.push((missing_idx, untracked_idx));
            }
        }
    }
    matched
}

fn cleanup_removed_skill_targets(store: &SkillStore, skill_id: &str) {
    let Ok(targets) = store.get_targets_for_skill(skill_id) else {
        return;
    };
    for target in targets {
        sync_engine::remove_recorded_target_or_warn(
            &PathBuf::from(&target.target_path),
            &target.mode,
        );
    }
}

fn repoint_renamed_symlink_targets(
    store: &SkillStore,
    skill_id: &str,
    old_central: &Path,
    new_central: &Path,
) {
    let Ok(targets) = store.get_targets_for_skill(skill_id) else {
        return;
    };
    for target in targets {
        if target.mode != "symlink" {
            continue;
        }
        let link = PathBuf::from(&target.target_path);
        let Ok(meta) = fs::symlink_metadata(&link) else {
            continue;
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        if fs::read_link(&link).ok().as_deref() != Some(old_central) {
            continue;
        }
        if let Err(err) = sync_engine::sync_skill(
            new_central,
            &link,
            sync_engine::SyncMode::Symlink,
            sync_engine::ReplacePolicy::Recorded { mode: "symlink" },
        ) {
            log::warn!(
                "reconcile: failed to repoint renamed symlink {} -> {}: {err:#}",
                link.display(),
                new_central.display()
            );
        }
    }
}

/// Whether `HEAD` of the backup git repo already tracks any `.skills-manager/skills/*.json`
/// file. Used to distinguish an empty newly-initialized repo (safe to adopt dropped
/// skill folders into) from a repo whose tracked metadata was wiped on disk (#421).
fn git_head_has_skill_metadata(skills_root: &Path) -> bool {
    let Ok(repo) = git2::Repository::open(skills_root) else {
        return false;
    };
    let Ok(head) = repo.head() else {
        return false;
    };
    let Ok(tree) = head.peel_to_tree() else {
        return false;
    };
    let Ok(entry) = tree.get_path(Path::new(".skills-manager/skills")) else {
        return false;
    };
    let Ok(skills_tree) = repo.find_tree(entry.id()) else {
        return false;
    };
    skills_tree
        .iter()
        .any(|e| e.name().is_some_and(|n| n.ends_with(".json")))
}

#[allow(dead_code)]
pub fn reindex_from_metadata(store: &SkillStore) -> Result<()> {
    // Foreground wait: runs at process startup (GUI and every CLI invocation),
    // which aborts on error — better to wait out transient contention than fail.
    let _lock = RepoLock::acquire_foreground("reindex sync metadata")?;
    reindex_from_metadata_unlocked(store)
}

pub(crate) fn reindex_from_metadata_unlocked(store: &SkillStore) -> Result<()> {
    if !metadata_exists() {
        return Ok(());
    }
    if !has_complete_skill_snapshot() {
        bail!("incomplete sync metadata snapshot: missing schema.json or skills directory");
    }

    let skills = read_skill_files()?;
    if skills.is_empty() && central_repo_has_valid_skill_dirs()? {
        return Err(EmptySkillMetadata.into());
    }
    ensure_unique_path_keys(&skills)?;

    let has_complete_scenario_snapshot = metadata_has_complete_scenario_snapshot();
    let scenarios = if has_complete_scenario_snapshot {
        read_scenario_files()?
    } else {
        Vec::new()
    };
    let memberships = if has_complete_scenario_snapshot {
        read_membership_files()?
    } else {
        Vec::new()
    };
    let now = chrono::Utc::now().timestamp_millis();
    let skills_root = central_repo::skills_dir();

    let metadata_ids: HashSet<String> = skills.iter().map(|m| m.skill_id.clone()).collect();
    for existing in store.get_all_skills()? {
        if !metadata_ids.contains(&existing.id) {
            store.delete_skill(&existing.id)?;
        }
    }

    let existing_by_id: HashMap<String, SkillRecord> = store
        .get_all_skills()?
        .into_iter()
        .map(|skill| (skill.id.clone(), skill))
        .collect();

    // Every surviving row gets its central_path rewritten below; park them
    // on placeholders first so path reassignments between skills (renames or
    // merge collision reshuffles) cannot trip the UNIQUE constraint mid-loop.
    store.park_central_paths_for_reindex()?;

    // Hashing reads every file of every skill, and this runs at each launch and
    // each CLI command: a library holding one 13k-file skill took 90 s on
    // Windows (#623). Reuse the hash a skill's unchanged stamp was recorded with.
    // A stamp only counts while its hash is still the record's, so a hash some
    // other path wrote since (install, update) is never paired with a stale one.
    let stamps = store.get_content_stamps().unwrap_or_else(|err| {
        log::warn!("reindex: content stamps unreadable, hashing every skill: {err:#}");
        HashMap::new()
    });

    for meta in skills {
        let skill_dir = skills_root.join(&meta.path);
        if !skill_dir.is_dir() {
            store.delete_skill(&meta.skill_id)?;
            continue;
        }

        let parsed = skill_metadata::parse_skill_md(&skill_dir);
        let inferred_name = skill_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown-skill".to_string());
        let previous = existing_by_id.get(&meta.skill_id);
        let name = meta
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                // A legacy DB name is a local migration hint, not authority
                // over a path moved by a remote snapshot. New snapshots carry
                // custom names explicitly and do not need this fallback.
                previous
                    .filter(|s| Path::new(&s.central_path) == skill_dir)
                    .map(|s| s.name.clone())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| parsed.name.filter(|s| !s.trim().is_empty()))
            .unwrap_or(inferred_name);
        let source_ref = if matches!(meta.source.source_type.as_str(), "import" | "local") {
            previous.and_then(|s| s.source_ref.clone())
        } else {
            meta.source.ref_.clone()
        };
        let central_path = skill_dir.to_string_lossy().to_string();

        let cached = previous
            .and_then(|prev| prev.content_hash.as_deref())
            .and_then(|hash| {
                stamps
                    .get(&meta.skill_id)
                    .filter(|(_, stamped)| stamped == hash)
            })
            .map(|(stamp, hash)| (stamp.as_str(), hash.as_str()));
        let hashed = super::content_hash::hash_directory_reusing(&skill_dir, cached);
        let new_hash = Some(hashed.hash.clone());
        let updated_at = match previous {
            Some(prev) if prev.content_hash == new_hash => prev.updated_at,
            _ => now,
        };

        let record = SkillRecord {
            id: meta.skill_id.clone(),
            name,
            description: parsed.description,
            source_type: meta.source.source_type.clone(),
            source_ref,
            source_ref_resolved: previous.and_then(|s| s.source_ref_resolved.clone()),
            source_subpath: meta.source.subpath.clone(),
            source_branch: meta.source.branch.clone(),
            source_revision: previous.and_then(|s| s.source_revision.clone()),
            remote_revision: previous.and_then(|s| s.remote_revision.clone()),
            central_path,
            content_hash: new_hash,
            enabled: meta.enabled,
            created_at: previous.map(|s| s.created_at).unwrap_or(now),
            updated_at,
            status: "ok".to_string(),
            update_status: previous
                .map(|s| s.update_status.clone())
                .unwrap_or_else(|| "unknown".to_string()),
            last_checked_at: previous.and_then(|s| s.last_checked_at),
            last_check_error: previous.and_then(|s| s.last_check_error.clone()),
        };
        store.upsert_skill(&record)?;
        store.set_tags_for_skill(&meta.skill_id, &meta.tags)?;
        // After the row, so a stamp is never stored ahead of the hash it vouches
        // for. A cache that could not be written costs a re-read next launch.
        if let Some(stamp) = &hashed.stamp {
            if let Err(err) = store.set_content_stamp(&meta.skill_id, stamp, &hashed.hash) {
                log::warn!(
                    "reindex: cannot record content stamp for {}: {err:#}",
                    meta.skill_id
                );
            }
        }
    }

    if has_complete_scenario_snapshot {
        store.replace_scenarios_from_metadata(&scenarios)?;
        store.replace_scenario_memberships_from_metadata(&memberships)?;
    }
    Ok(())
}

#[allow(dead_code)]
pub fn ensure_skill_metadata(store: &SkillStore, skill_id: &str) -> Result<()> {
    // Foreground wait: the CLI `tag` commands flush metadata here after a DB
    // write; they should ride out contention rather than fail fast.
    let _lock = RepoLock::acquire_foreground("write skill metadata")?;
    ensure_skill_metadata_unlocked(store, skill_id)
}

pub(crate) fn ensure_skill_metadata_unlocked(store: &SkillStore, skill_id: &str) -> Result<()> {
    file_watcher::mute_self_writes(&metadata_dir());
    write_schema()?;
    let skill = store
        .get_skill_by_id(skill_id)?
        .ok_or_else(|| anyhow!("skill not found: {skill_id}"))?;
    let tags = store.get_tags_map()?.remove(skill_id).unwrap_or_default();
    write_skill_file(&skill, &tags)
}

pub fn cleanup_temporary_files() -> Result<()> {
    let root = metadata_dir();
    if !root.exists() {
        return Ok(());
    }
    for entry in WalkDir::new(root).into_iter().flatten() {
        if entry.file_type().is_file() {
            let name = entry.file_name().to_string_lossy();
            if name.contains(".tmp.") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

fn write_schema() -> Result<()> {
    let schema = SchemaFile {
        schema_version: SCHEMA_VERSION,
        app_min_version: APP_MIN_VERSION.to_string(),
        created_by: "skills-manager".to_string(),
    };
    atomic_write_json(&metadata_dir().join("schema.json"), &schema)
}

fn ensure_metadata_dirs() -> Result<()> {
    fs::create_dir_all(metadata_dir().join("skills"))?;
    fs::create_dir_all(metadata_dir().join("scenarios"))?;
    fs::create_dir_all(metadata_dir().join("scenario-skills"))?;
    Ok(())
}

// Scenario files are only ever written together with all of their
// memberships (write_scenario_records_from_db), so scenarios/ alone marks a
// complete snapshot. scenario-skills/ cannot be required: Git drops it once
// the last membership in the library is removed (#553).
fn metadata_has_complete_scenario_snapshot() -> bool {
    metadata_dir().join("schema.json").is_file() && metadata_dir().join("scenarios").is_dir()
}

fn write_skill_records_from_db(store: &SkillStore) -> Result<()> {
    let mut tags = store.get_tags_map()?;
    for skill in store.get_all_skills()? {
        write_skill_file(&skill, &tags.remove(&skill.id).unwrap_or_default())?;
    }
    Ok(())
}

fn write_scenario_records_from_db(store: &SkillStore) -> Result<()> {
    for scenario in store.get_all_scenarios()? {
        write_scenario_file(&scenario)?;
        let skill_ids = store.get_skill_ids_for_scenario(&scenario.id)?;
        for (index, skill_id) in skill_ids.iter().enumerate() {
            let tools = store
                .get_scenario_skill_tool_toggles(&scenario.id, skill_id)?
                .into_iter()
                .map(|toggle| (toggle.tool, toggle.enabled))
                .collect::<BTreeMap<_, _>>();
            let member = ScenarioSkillMetaFile {
                schema_version: SCHEMA_VERSION,
                scenario_id: scenario.id.clone(),
                skill_id: skill_id.clone(),
                sort_order: index as i32,
                tools,
            };
            write_membership_file(&member)?;
        }
    }
    Ok(())
}

fn remove_stale_metadata_files(store: &SkillStore) -> Result<()> {
    let skill_ids: HashSet<String> = store
        .get_all_skills()?
        .into_iter()
        .map(|skill| skill.id)
        .collect();
    remove_stale_json_files(&metadata_dir().join("skills"), &skill_ids)?;

    let scenario_ids: HashSet<String> = store
        .get_all_scenarios()?
        .into_iter()
        .map(|scenario| scenario.id)
        .collect();
    remove_stale_json_files(&metadata_dir().join("scenarios"), &scenario_ids)?;

    let membership_root = metadata_dir().join("scenario-skills");
    if membership_root.exists() {
        let mut expected_memberships = HashSet::new();
        for scenario_id in &scenario_ids {
            for skill_id in store.get_skill_ids_for_scenario(scenario_id)? {
                expected_memberships.insert((scenario_id.clone(), skill_id));
            }
        }

        for entry in fs::read_dir(&membership_root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let scenario_id = entry.file_name().to_string_lossy().to_string();
            if !scenario_ids.contains(&scenario_id) {
                fs::remove_dir_all(entry.path())?;
                continue;
            }

            let mut has_files = false;
            for member in fs::read_dir(entry.path())? {
                let member = member?;
                if !member.file_type()?.is_file() {
                    continue;
                }
                let path = member.path();
                if path.extension().map(|ext| ext == "json").unwrap_or(false) {
                    let skill_id = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if !expected_memberships.contains(&(scenario_id.clone(), skill_id)) {
                        fs::remove_file(&path)?;
                    } else {
                        has_files = true;
                    }
                }
            }
            if !has_files && fs::read_dir(entry.path())?.next().is_none() {
                fs::remove_dir(entry.path())?;
            }
        }
    }

    Ok(())
}

fn remove_stale_json_files(dir: &Path, expected_stems: &HashSet<String>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().map(|ext| ext == "json").unwrap_or(false) {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default();
            if !expected_stems.contains(&stem) {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}

fn write_skill_file(skill: &SkillRecord, tags: &[String]) -> Result<()> {
    let path = relative_skill_path(&skill.central_path)?;
    let tags = sorted_tags(tags);
    // Leave ordinary legacy metadata byte-for-byte unchanged: adding a
    // redundant name would look like an edit in a three-way backup merge
    // (and turn a remote deletion into a delete-vs-edit conflict).
    let skill_dir = Path::new(&skill.central_path);
    let inferred_name = skill_metadata::parse_skill_md(skill_dir)
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            skill_dir.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown-skill".to_string())
        });
    let source_ref = match skill.source_type.as_str() {
        "import" | "local" => None,
        _ => skill.source_ref.clone(),
    };
    let meta = SkillMetaFile {
        schema_version: SCHEMA_VERSION,
        skill_id: skill.id.clone(),
        name: (skill.name != inferred_name).then(|| skill.name.clone()),
        path_key: path_key(&path),
        path,
        enabled: skill.enabled,
        tags,
        source: SourceMeta {
            source_type: skill.source_type.clone(),
            ref_: source_ref,
            subpath: skill.source_subpath.clone(),
            branch: skill.source_branch.clone(),
        },
    };
    atomic_write_json(
        &metadata_dir()
            .join("skills")
            .join(format!("{}.json", skill.id)),
        &meta,
    )
}

fn write_scenario_file(scenario: &ScenarioRecord) -> Result<()> {
    let meta = ScenarioMetaFile {
        schema_version: SCHEMA_VERSION,
        scenario_id: scenario.id.clone(),
        name: scenario.name.clone(),
        description: scenario.description.clone(),
        icon: scenario.icon.clone(),
        sort_order: scenario.sort_order,
    };
    atomic_write_json(
        &metadata_dir()
            .join("scenarios")
            .join(format!("{}.json", scenario.id)),
        &meta,
    )
}

fn write_membership_file(member: &ScenarioSkillMetaFile) -> Result<()> {
    atomic_write_json(
        &metadata_dir()
            .join("scenario-skills")
            .join(&member.scenario_id)
            .join(format!("{}.json", member.skill_id)),
        member,
    )
}

fn read_skill_files() -> Result<Vec<SkillMetaFile>> {
    read_json_files(metadata_dir().join("skills"))
}

fn central_repo_has_valid_skill_dirs() -> Result<bool> {
    let skills_dir = central_repo::skills_dir();
    Ok(!discover_disk_skill_dirs(&skills_dir)?.is_empty())
}

fn read_scenario_files() -> Result<Vec<ScenarioMetaFile>> {
    read_json_files(metadata_dir().join("scenarios"))
}

fn read_membership_files() -> Result<Vec<ScenarioSkillMetaFile>> {
    let root = metadata_dir().join("scenario-skills");
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    for entry in WalkDir::new(root)
        .min_depth(2)
        .max_depth(2)
        .into_iter()
        .flatten()
    {
        if entry.file_type().is_file() && entry.path().extension().is_some_and(|ext| ext == "json")
        {
            let raw = fs::read_to_string(entry.path())?;
            records.push(serde_json::from_str(&raw).with_context(|| {
                format!(
                    "invalid scenario membership metadata {}",
                    entry.path().display()
                )
            })?);
        }
    }
    Ok(records)
}

fn read_json_files<T: for<'de> Deserialize<'de>>(dir: PathBuf) -> Result<Vec<T>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let is_json = entry
            .path()
            .extension()
            .map(|ext| ext == "json")
            .unwrap_or(false);
        if !entry.file_type()?.is_file() || !is_json {
            continue;
        }
        let raw = fs::read_to_string(entry.path())?;
        records.push(
            serde_json::from_str(&raw)
                .with_context(|| format!("invalid metadata file {}", entry.path().display()))?,
        );
    }
    Ok(records)
}

fn ensure_unique_path_keys(skills: &[SkillMetaFile]) -> Result<()> {
    let mut seen = HashMap::new();
    for skill in skills {
        let computed = path_key(&skill.path);
        if computed != skill.path_key {
            bail!("path_key mismatch for skill {}", skill.skill_id);
        }
        if let Some(previous) = seen.insert(skill.path_key.clone(), skill.skill_id.clone()) {
            bail!(
                "case-insensitive path collision between {} and {}",
                previous,
                skill.skill_id
            );
        }
    }
    Ok(())
}

fn relative_skill_path(central_path: &str) -> Result<String> {
    let root = central_repo::skills_dir();
    let path = PathBuf::from(central_path);
    let relative = path
        .strip_prefix(&root)
        .with_context(|| format!("skill path is outside skills root: {}", path.display()))?;
    let value = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/");
    if value.is_empty() || value.starts_with("../") {
        bail!("invalid relative skill path: {value}");
    }
    Ok(value)
}

/// Case/Unicode-folded key of a relative skill path. Shared with the merge
/// engine (§2.1): metadata rebuilt during a merge must use the exact same
/// folding as metadata written from the DB.
pub(crate) fn path_key(path: &str) -> String {
    path.split('/')
        .map(|part| caseless::default_case_fold_str(&part.nfc().collect::<String>()))
        .collect::<Vec<_>>()
        .join("/")
}

fn sorted_tags(tags: &[String]) -> Vec<String> {
    tags.iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .map(ToOwned::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Canonical on-disk JSON encoding for metadata files. The merge engine
/// reuses this to rebuild merged metadata blobs so that two devices merging
/// the same pair of commits produce byte-identical blobs → identical tree
/// OIDs (§2.1 / §10).
pub(crate) fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = canonical_json_bytes(value)?;
    let tmp = path.with_extension(format!("json.tmp.{}", uuid::Uuid::now_v7()));
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    sync_parent_dir(path)?;
    Ok(())
}

fn sync_parent_dir(path: &Path) -> Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Windows requires FILE_FLAG_BACKUP_SEMANTICS to open a directory
        // handle. std::fs::File::open uses ordinary file semantics and fails
        // with Access is denied (os error 5) for directories.
        // FlushFileBuffers also requires a handle opened with write access.
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;

        let dir = fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(parent)?;
        dir.sync_all()?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let dir = fs::File::open(parent)?;
        dir.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{central_repo, skill_store::SkillStore};
    use std::sync::MutexGuard;
    use tempfile::{TempDir, tempdir};

    struct TestRepo {
        _lock: MutexGuard<'static, ()>,
        _tmp: TempDir,
        store: SkillStore,
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(None);
        }
    }

    fn test_repo() -> TestRepo {
        let lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("repo");
        central_repo::set_test_base_dir_override(Some(base.clone()));
        fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = SkillStore::new(&base.join("test.db")).unwrap();
        TestRepo {
            _lock: lock,
            _tmp: tmp,
            store,
        }
    }

    fn write_skill_dir(name: &str) -> PathBuf {
        let dir = central_repo::skills_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
        dir
    }

    fn sample_skill(id: &str, central_path: &Path) -> SkillRecord {
        SkillRecord {
            id: id.to_string(),
            name: id.to_string(),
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

    #[test]
    fn installed_name_survives_reindex_update_and_restore() {
        let repo = test_repo();
        let source = repo._tmp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        let original = "---\nname: upstream-name\ndescription: original\n---\n";
        fs::write(source.join("SKILL.md"), original).unwrap();
        let installed =
            super::super::installer::install_from_local(&source, Some("my-custom-name")).unwrap();
        let mut record = sample_skill("skill-1", &installed.central_path);
        record.name = installed.name;
        record.source_ref = Some(source.to_string_lossy().to_string());
        repo.store.insert_skill(&record).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        assert_eq!(
            repo.store.get_skill_by_id("skill-1").unwrap().unwrap().name,
            "my-custom-name",
            "restart must preserve the installed name"
        );
        assert_eq!(
            fs::read_to_string(installed.central_path.join("SKILL.md")).unwrap(),
            original
        );

        crate::commands::git_backup::init_backup_repo(&repo.store).unwrap();
        let snapshot = super::super::git_backup::create_snapshot_tag(&central_repo::skills_dir())
            .unwrap();

        // Updates replace content while retaining the installed name.
        fs::write(
            source.join("SKILL.md"),
            "---\nname: new-upstream-name\ndescription: updated\n---\n",
        )
        .unwrap();
        let result =
            crate::commands::skills::reimport_local_skill_internal(&repo.store, "skill-1", None)
                .unwrap();
        assert!(result.pending_removals.is_empty());
        assert_eq!(result.skill.name, "my-custom-name");
        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let updated = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(updated.name, "my-custom-name");
        assert_eq!(updated.description.as_deref(), Some("updated"));

        let restored = SkillStore::new(&central_repo::base_dir().join("restored.db")).unwrap();
        reindex_from_metadata_unlocked(&restored).unwrap();
        assert_eq!(
            restored.get_skill_by_id("skill-1").unwrap().unwrap().name,
            "my-custom-name"
        );

        crate::commands::git_backup::restore_backup_version(&repo.store, &snapshot).unwrap();
        let after_restore = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(after_restore.name, "my-custom-name");
        assert_eq!(after_restore.description.as_deref(), Some("original"));
        assert_eq!(
            fs::read_to_string(installed.central_path.join("SKILL.md")).unwrap(),
            original
        );
    }

    #[test]
    fn legacy_metadata_preserves_existing_name_and_infers_for_fresh_restore() {
        let repo = test_repo();
        let dir = write_skill_dir("upstream-name");
        let mut record = sample_skill("skill-1", &dir);
        record.name = "my-custom-name".to_string();
        repo.store.insert_skill(&record).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let path = metadata_dir().join("skills/skill-1.json");
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("name");
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        assert_eq!(
            repo.store.get_skill_by_id("skill-1").unwrap().unwrap().name,
            "my-custom-name"
        );
        let restored = SkillStore::new(&central_repo::base_dir().join("restored.db")).unwrap();
        reindex_from_metadata_unlocked(&restored).unwrap();
        assert_eq!(
            restored.get_skill_by_id("skill-1").unwrap().unwrap().name,
            "upstream-name"
        );

        // The next metadata write upgrades legacy snapshots for future restores.
        write_all_from_db_unlocked(&repo.store).unwrap();
        reindex_from_metadata_unlocked(&restored).unwrap();
        assert_eq!(
            restored.get_skill_by_id("skill-1").unwrap().unwrap().name,
            "my-custom-name"
        );
    }

    /// The single-member write must produce the file a full write would.
    #[test]
    fn member_write_matches_full_write() {
        let repo = test_repo();
        for skill_id in ["skill-1", "skill-2"] {
            let dir = write_skill_dir(skill_id);
            repo.store
                .insert_skill(&sample_skill(skill_id, &dir))
                .unwrap();
        }
        insert_preset_with_member(&repo.store, "p1", "skill-1");
        repo.store.add_skill_to_scenario("p1", "skill-2").unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        // The member at index 1, so a wrong sort_order shows in the file.
        let skill_id = repo.store.get_skill_ids_for_scenario("p1").unwrap()[1].clone();
        repo.store
            .set_scenario_skill_tool_enabled("p1", &skill_id, "claude_code", false)
            .unwrap();
        let path = metadata_dir().join(format!("scenario-skills/p1/{skill_id}.json"));

        write_scenario_skill_unlocked(&repo.store, "p1", &skill_id).unwrap();
        let member_write = fs::read_to_string(&path).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        assert!(member_write.contains("claude_code"));
        assert_eq!(member_write, fs::read_to_string(&path).unwrap());
    }

    /// Without scenarios/ the reindex leaves presets to the database, so a
    /// member write has nothing to keep in step and writes nothing.
    #[test]
    fn member_write_skips_a_snapshot_without_scenario_metadata() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("skill-1");
        repo.store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();
        insert_preset_with_member(&repo.store, "p1", "skill-1");
        // Writes schema.json and skills/ only.
        ensure_skill_metadata_unlocked(&repo.store, "skill-1").unwrap();

        write_scenario_skill_unlocked(&repo.store, "p1", "skill-1").unwrap();

        assert!(!metadata_dir().join("scenario-skills").exists());
    }

    #[test]
    fn incomplete_metadata_snapshot_does_not_delete_existing_skills() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("example-skill");
        repo.store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();

        fs::create_dir_all(metadata_dir()).unwrap();
        fs::write(metadata_dir().join("schema.json"), "{}").unwrap();

        let err = reindex_from_metadata_unlocked(&repo.store).unwrap_err();
        assert!(err.to_string().contains("incomplete sync metadata"));
        assert!(repo.store.get_skill_by_id("skill-1").unwrap().is_some());
    }

    #[test]
    fn empty_skill_metadata_does_not_delete_central_skills() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("example-skill");
        repo.store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();

        fs::create_dir_all(metadata_dir().join("skills")).unwrap();
        fs::write(metadata_dir().join("schema.json"), "{}").unwrap();

        let err = reindex_from_metadata_unlocked(&repo.store).unwrap_err();
        assert!(err.to_string().contains("contains no skills"));
        assert!(repo.store.get_skill_by_id("skill-1").unwrap().is_some());
    }

    #[test]
    fn metadata_reindex_preserves_skill_id_and_tags() {
        let source = test_repo();
        let skill_dir = write_skill_dir("example-skill");
        source
            .store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();
        source
            .store
            .set_tags_for_skill("skill-1", &["tag-b".to_string(), "tag-a".to_string()])
            .unwrap();
        write_all_from_db_unlocked(&source.store).unwrap();

        let restored_store =
            SkillStore::new(&central_repo::base_dir().join("restored.db")).unwrap();
        reindex_from_metadata_unlocked(&restored_store).unwrap();

        let restored = restored_store
            .get_skill_by_id("skill-1")
            .unwrap()
            .expect("skill should be restored from metadata");
        assert_eq!(restored.central_path, skill_dir.to_string_lossy());
        assert_eq!(
            restored_store
                .get_tags_map()
                .unwrap()
                .remove("skill-1")
                .unwrap(),
            vec!["tag-a".to_string(), "tag-b".to_string()]
        );
    }

    #[test]
    fn reindex_preserves_updated_at_when_content_unchanged() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("stable-skill");

        let mut record = sample_skill("skill-stable", &skill_dir);
        record.updated_at = 1_000_000;
        record.content_hash =
            Some(super::super::content_hash::hash_directory(&skill_dir).unwrap());
        repo.store.insert_skill(&record).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        let after = repo
            .store
            .get_skill_by_id("skill-stable")
            .unwrap()
            .expect("skill must still exist");
        assert_eq!(
            after.updated_at, 1_000_000,
            "updated_at must not change when skill content is unchanged"
        );
    }

    fn insert_preset_with_member(store: &SkillStore, scenario_id: &str, skill_id: &str) {
        store
            .insert_scenario(&ScenarioRecord {
                id: scenario_id.to_string(),
                name: scenario_id.to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario(scenario_id, skill_id).unwrap();
    }

    #[test]
    fn reindex_clears_memberships_when_last_membership_file_is_gone() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("member-skill");
        repo.store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();
        insert_preset_with_member(&repo.store, "preset-1", "skill-1");
        write_all_from_db_unlocked(&repo.store).unwrap();

        // Another device removed the last membership in the library. Git
        // does not track empty directories, so the pulled tree has no
        // scenario-skills/ at all while scenarios/ is still there (#553).
        fs::remove_dir_all(metadata_dir().join("scenario-skills")).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        let members = repo.store.get_skill_ids_for_scenario("preset-1").unwrap();
        assert!(members.is_empty(), "stale membership survived: {members:?}");
        assert_eq!(repo.store.get_all_scenarios().unwrap().len(), 1);
    }

    #[test]
    fn reindex_keeps_presets_when_snapshot_has_no_scenario_metadata() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("member-skill");
        repo.store
            .insert_skill(&sample_skill("skill-1", &skill_dir))
            .unwrap();
        insert_preset_with_member(&repo.store, "preset-1", "skill-1");
        // Writes schema.json and skills/ only: the snapshot says nothing
        // about presets, so it must not wipe them.
        ensure_skill_metadata_unlocked(&repo.store, "skill-1").unwrap();
        assert!(!metadata_dir().join("scenarios").exists());

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(repo.store.get_all_scenarios().unwrap().len(), 1);
        assert_eq!(
            repo.store.get_skill_ids_for_scenario("preset-1").unwrap(),
            vec!["skill-1".to_string()]
        );
    }

    /// A skill reindexed once, with its stamp on record.
    fn stamped_skill(repo: &TestRepo, id: &str) -> PathBuf {
        let skill_dir = write_skill_dir(id);
        fs::write(skill_dir.join("notes.md"), "before").unwrap();
        repo.store
            .insert_skill(&sample_skill(id, &skill_dir))
            .unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let before = files_read();
        reindex_from_metadata_unlocked(&repo.store).unwrap();
        assert!(files_read() > before, "a first reindex reads the skill");
        assert!(repo.store.get_content_stamps().unwrap().contains_key(id));
        skill_dir
    }

    fn files_read() -> usize {
        super::super::content_hash::FILES_READ.with(|count| count.get())
    }

    fn content_hash_of(store: &SkillStore, id: &str) -> Option<String> {
        store.get_skill_by_id(id).unwrap().unwrap().content_hash
    }

    /// Point the record and its stamp at a hash no file can produce, so a
    /// reindex that keeps it took the cached value rather than reading.
    fn plant_hash(store: &SkillStore, id: &str, hash: &str) {
        let mut record = store.get_skill_by_id(id).unwrap().unwrap();
        record.content_hash = Some(hash.to_string());
        store.upsert_skill(&record).unwrap();
        let (stamp, _) = store.get_content_stamps().unwrap().remove(id).unwrap();
        store.set_content_stamp(id, &stamp, hash).unwrap();
    }

    fn set_mtime(path: &Path, at: std::time::SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    /// #623: an unchanged skill is not read again on the next launch.
    #[test]
    fn reindex_reuses_the_hash_of_an_unchanged_stamp() {
        let repo = test_repo();
        stamped_skill(&repo, "big");
        plant_hash(&repo.store, "big", "planted");
        let before = files_read();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(files_read(), before, "a reused hash must not cost a read");
        assert_eq!(
            content_hash_of(&repo.store, "big").as_deref(),
            Some("planted")
        );
    }

    #[test]
    fn reindex_rehashes_a_same_length_edit() {
        let repo = test_repo();
        let dir = stamped_skill(&repo, "edited");
        plant_hash(&repo.store, "edited", "planted");

        fs::write(dir.join("notes.md"), "AFTER!").unwrap();
        set_mtime(
            &dir.join("notes.md"),
            std::time::SystemTime::now() + std::time::Duration::from_secs(5),
        );
        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(
            content_hash_of(&repo.store, "edited"),
            Some(super::super::content_hash::hash_directory(&dir).unwrap())
        );
    }

    /// A tool that restores the modification time still moves the change time.
    #[cfg(unix)]
    #[test]
    fn reindex_rehashes_a_rewrite_that_restores_the_mtime() {
        let repo = test_repo();
        let dir = stamped_skill(&repo, "restored");
        let file = dir.join("notes.md");
        let mtime = fs::metadata(&file).unwrap().modified().unwrap();
        plant_hash(&repo.store, "restored", "planted");

        // ctime has the filesystem's granularity; make sure it can move.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, "AFTER!").unwrap();
        set_mtime(&file, mtime);
        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(
            content_hash_of(&repo.store, "restored"),
            Some(super::super::content_hash::hash_directory(&dir).unwrap())
        );
    }

    /// Install and update write the record's hash without touching stamps; a
    /// stamp recorded with another hash must not override theirs.
    #[test]
    fn reindex_ignores_a_stamp_recorded_with_another_hash() {
        let repo = test_repo();
        let dir = stamped_skill(&repo, "rewritten");
        plant_hash(&repo.store, "rewritten", "planted");
        let mut record = repo.store.get_skill_by_id("rewritten").unwrap().unwrap();
        record.content_hash = Some("written-by-an-update".to_string());
        repo.store.upsert_skill(&record).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(
            content_hash_of(&repo.store, "rewritten"),
            Some(super::super::content_hash::hash_directory(&dir).unwrap())
        );
    }

    /// A file that could not be read hashes as empty; caching that would keep
    /// the wrong hash after the file became readable again.
    #[cfg(unix)]
    #[test]
    fn reindex_does_not_stamp_a_skill_it_could_not_read() {
        use std::os::unix::fs::PermissionsExt;
        let repo = test_repo();
        let dir = write_skill_dir("locked");
        let file = dir.join("secret.md");
        fs::write(&file, "x").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_ok() {
            return; // running as root: nothing is unreadable
        }
        repo.store
            .insert_skill(&sample_skill("locked", &dir))
            .unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();

        assert!(content_hash_of(&repo.store, "locked").is_some());
        let stamps = repo.store.get_content_stamps().unwrap();
        assert!(!stamps.contains_key("locked"));
    }

    #[test]
    fn a_deleted_skill_takes_its_stamp_with_it() {
        let repo = test_repo();
        stamped_skill(&repo, "gone");

        repo.store.delete_skill("gone").unwrap();

        let stamps = repo.store.get_content_stamps().unwrap();
        assert!(!stamps.contains_key("gone"));
    }

    #[test]
    fn reindex_updates_updated_at_when_content_changes() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("changing-skill");

        let mut record = sample_skill("skill-changing", &skill_dir);
        record.updated_at = 1_000_000;
        record.content_hash = Some("old-hash-before-change".to_string());
        repo.store.insert_skill(&record).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        // Modify the skill content so the hash changes
        fs::write(skill_dir.join("extra.md"), "new content").unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        let after = repo
            .store
            .get_skill_by_id("skill-changing")
            .unwrap()
            .expect("skill must still exist");
        assert_ne!(
            after.updated_at, 1_000_000,
            "updated_at must be refreshed when skill content changes"
        );
    }

    #[test]
    fn reconcile_adopts_manually_copied_top_level_and_nested_skills() {
        let repo = test_repo();
        let existing_dir = write_skill_dir("existing");
        repo.store
            .insert_skill(&sample_skill("skill-existing", &existing_dir))
            .unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        // User copies two new skill folders straight into skills/ (top-level + nested).
        let top = write_skill_dir("manual-top");
        fs::write(
            top.join("SKILL.md"),
            "---\nname: Manual Top\ndescription: Dropped on disk\n---\n",
        )
        .unwrap();
        let nested = central_repo::skills_dir().join("category/manual-nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("skill.md"), "---\nname: Nested Skill\n---\n").unwrap();

        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.adopted, 2);
        assert_eq!(summary.removed, 0);
        assert_eq!(summary.renamed, 0);

        let all = repo.store.get_all_skills().unwrap();
        assert_eq!(all.len(), 3);
        let adopted_top = all.iter().find(|s| s.name == "Manual Top").unwrap();
        assert_eq!(adopted_top.source_type, "local");
        assert_eq!(adopted_top.source_ref, None);
        assert_eq!(adopted_top.description.as_deref(), Some("Dropped on disk"));
        assert!(
            metadata_dir()
                .join("skills")
                .join(format!("{}.json", adopted_top.id))
                .is_file(),
            "adopted skill must receive a .skills-manager metadata file"
        );
        assert!(all.iter().any(|s| s.name == "Nested Skill"));

        // Second pass is an idempotent no-op.
        let second = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert!(!second.changed(), "second reconcile should be a no-op: {second:?}");
    }

    #[test]
    fn reconcile_ignores_dot_dirs_staging_non_skill_dirs_and_nested_skill_md() {
        let repo = test_repo();
        let tracked = write_skill_dir("tracked");
        // Nested SKILL.md inside an already-valid skill must NOT be adopted as a second skill.
        let nested_inside = tracked.join("examples/sub-skill");
        fs::create_dir_all(&nested_inside).unwrap();
        fs::write(nested_inside.join("SKILL.md"), "---\nname: inner\n---\n").unwrap();

        repo.store
            .insert_skill(&sample_skill("skill-tracked", &tracked))
            .unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        // Noise that must be ignored: staging dir, hidden dir, plain folder without SKILL.md.
        write_skill_dir(".tracked.staged-1234");
        write_skill_dir(".hidden-skill");
        let plain = central_repo::skills_dir().join("just-notes");
        fs::create_dir_all(&plain).unwrap();
        fs::write(plain.join("README.md"), "not a skill").unwrap();

        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.adopted, 0);
        assert_eq!(repo.store.get_all_skills().unwrap().len(), 1);
    }

    #[test]
    fn reconcile_preserves_id_tags_and_preset_on_disk_rename() {
        let repo = test_repo();
        let old_dir = write_skill_dir("alpha");
        fs::write(old_dir.join("body.md"), "unique body for rename").unwrap();
        let mut record = sample_skill("skill-alpha", &old_dir);
        record.content_hash = Some(content_hash::hash_directory(&old_dir).unwrap());
        repo.store.insert_skill(&record).unwrap();
        repo.store
            .set_tags_for_skill("skill-alpha", &["favorite".to_string()])
            .unwrap();
        insert_preset_with_member(&repo.store, "preset-work", "skill-alpha");
        write_all_from_db_unlocked(&repo.store).unwrap();

        let new_dir = central_repo::skills_dir().join("alpha-renamed");
        fs::rename(&old_dir, &new_dir).unwrap();

        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.renamed, 1);
        assert_eq!(summary.adopted, 0);
        assert_eq!(summary.removed, 0);

        let survived = repo
            .store
            .get_skill_by_id("skill-alpha")
            .unwrap()
            .expect("skill_id must be preserved across disk rename");
        assert_eq!(survived.central_path, new_dir.to_string_lossy());
        assert_eq!(
            repo.store
                .get_tags_map()
                .unwrap()
                .remove("skill-alpha")
                .unwrap(),
            vec!["favorite".to_string()]
        );
        assert_eq!(
            repo.store.get_skill_ids_for_scenario("preset-work").unwrap(),
            vec!["skill-alpha".to_string()]
        );
        let meta_files = read_skill_files().unwrap();
        assert_eq!(meta_files.len(), 1);
        assert_eq!(meta_files[0].path, "alpha-renamed");
    }

    #[test]
    fn reconcile_cleans_up_db_metadata_and_targets_on_manual_delete() {
        let repo = test_repo();
        let skill_dir = write_skill_dir("doomed");
        repo.store
            .insert_skill(&sample_skill("skill-doomed", &skill_dir))
            .unwrap();
        let deployed_copy = repo._tmp.path().join("agent/skills/doomed");
        fs::create_dir_all(&deployed_copy).unwrap();
        fs::write(deployed_copy.join("SKILL.md"), "deployed copy").unwrap();
        repo.store
            .insert_target(&crate::core::skill_store::SkillTargetRecord {
                id: "target-1".to_string(),
                skill_id: "skill-doomed".to_string(),
                tool: "claude_code".to_string(),
                target_path: deployed_copy.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        // User deletes the skill directory manually from the backup folder.
        fs::remove_dir_all(&skill_dir).unwrap();

        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.removed, 1);
        assert!(repo.store.get_skill_by_id("skill-doomed").unwrap().is_none());
        assert!(
            !metadata_dir().join("skills/skill-doomed.json").exists(),
            "stale metadata file must be pruned"
        );
        assert!(
            !deployed_copy.exists(),
            "recorded deployment target must be cleaned up on manual delete"
        );
    }

    #[test]
    fn reconcile_adopts_into_fresh_empty_git_repo_but_refuses_wiped_head_metadata() {
        let repo = test_repo();
        let skills_dir = central_repo::skills_dir();
        write_all_from_db_unlocked(&repo.store).unwrap();
        crate::core::git_backup::init_repo_unlocked(&skills_dir, "Test Device").unwrap();

        // Fresh empty git repo (HEAD has no skills/*.json): dropping a folder adopts it cleanly.
        write_skill_dir("first-manual");
        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.adopted, 1);
        assert_eq!(repo.store.get_all_skills().unwrap().len(), 1);

        // Commit that tracked skill so HEAD now contains .skills-manager/skills/<id>.json.
        crate::core::git_backup::commit_all_unlocked(&skills_dir, "track first-manual").unwrap();

        // Simulate wiped metadata on disk + empty DB (#421): must refuse with EmptySkillMetadata.
        for entry in fs::read_dir(metadata_dir().join("skills")).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let fresh_store =
            SkillStore::new(&central_repo::base_dir().join("fresh-empty.db")).unwrap();
        let err = reconcile_disk_skills_unlocked(&fresh_store).unwrap_err();
        assert!(err.is::<EmptySkillMetadata>(), "expected EmptySkillMetadata, got {err:#}");
    }

    #[test]
    fn reconcile_without_metadata_is_noop_when_empty_and_adopts_when_populated() {
        let repo = test_repo();
        let empty = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert!(!empty.changed());
        assert!(
            !metadata_dir().exists(),
            "must not create .skills-manager/ when skills/ has no skills"
        );

        write_skill_dir("dropped-early");
        let summary = reconcile_disk_skills_unlocked(&repo.store).unwrap();
        assert_eq!(summary.adopted, 1);
        assert!(has_complete_skill_snapshot());
        assert_eq!(repo.store.get_all_skills().unwrap().len(), 1);
    }
}
