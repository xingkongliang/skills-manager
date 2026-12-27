use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;
use walkdir::WalkDir;

use super::central_repo;
use super::repo_lock::RepoLock;
use super::skill_metadata;
use super::skill_store::{ReindexWrite, ScenarioRecord, SkillRecord, SkillStore};

const SCHEMA_VERSION: u32 = 1;
const APP_MIN_VERSION: &str = "2.0.0";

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
    /// The upstream commit the library copy was installed from (git sources).
    /// It travels with the files so that every device can tell the user's edits
    /// from upstream's changes: a local record of it would not survive a
    /// re-index or a sync from another device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl SourceMeta {
    /// Whether both name the same upstream place, whatever revision each has.
    pub fn same_origin(&self, other: &Self) -> bool {
        self.source_type == other.source_type
            && self.ref_ == other.ref_
            && self.subpath == other.subpath
            && self.branch == other.branch
    }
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
    ensure_metadata_dirs()?;
    write_schema()?;
    write_skill_records_from_db(store)?;
    write_scenario_records_from_db(store)?;
    remove_stale_metadata_files(store)?;
    Ok(())
}

#[allow(dead_code)]
pub fn reindex_from_metadata(store: &SkillStore) -> Result<()> {
    // Foreground wait: runs at process startup (GUI and every CLI invocation),
    // which aborts on error — better to wait out transient contention than fail.
    let _lock = RepoLock::acquire_foreground("reindex sync metadata")?;
    reindex_from_metadata_unlocked(store)?;
    if let Err(err) = write_missing_revisions_unlocked(store) {
        log::warn!("reindex: cannot record installed revisions: {err:#}");
    }
    Ok(())
}

/// Add the installed revision to metadata written before it was carried. Until
/// it is there, the first edit makes a re-index forget it, and with it the
/// means to notice that an update overwrites the edit.
fn write_missing_revisions_unlocked(store: &SkillStore) -> Result<()> {
    if !has_complete_skill_snapshot() {
        return Ok(());
    }
    let mut tags = store.get_tags_map()?;
    for meta in read_skill_files()? {
        if meta.source.revision.is_some() || !carries_revision(&meta.source.source_type) {
            continue;
        }
        if let Some(skill) = store.get_skill_by_id(&meta.skill_id)? {
            if skill.source_revision.is_some() {
                let tags = tags.remove(&skill.id).unwrap_or_default();
                write_skill_file(&skill, &tags)?;
            }
        }
    }
    Ok(())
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
    let existing_by_id: HashMap<String, SkillRecord> = store
        .get_all_skills()?
        .into_iter()
        .map(|skill| (skill.id.clone(), skill))
        .collect();

    // Collected here and applied together at the end: the hashing below can take
    // longer than another process waits for the database's write lock.
    let mut writes: Vec<ReindexWrite> = existing_by_id
        .keys()
        .filter(|id| !metadata_ids.contains(*id))
        .cloned()
        .map(ReindexWrite::Delete)
        .collect();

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
            writes.push(ReindexWrite::Delete(meta.skill_id));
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

        let same_source = previous.filter(|prev| {
            prev.source_type == meta.source.source_type
                && prev.source_ref == source_ref
                && prev.source_subpath == meta.source.subpath
                && prev.source_branch == meta.source.branch
        });
        // Unchanged content is still at the revision on record here, which an
        // update check may have moved past the one in the metadata (#561).
        // Changed content may have come from another device: what the metadata
        // says it was installed at holds then, for a local edit as well.
        let source_revision = same_source
            .filter(|prev| prev.content_hash.is_some() && prev.content_hash == new_hash)
            .and_then(|prev| prev.source_revision.clone())
            .or_else(|| meta.source.revision.clone());
        // An update check compares revisions, so its result holds as long as
        // the installed revision does.
        let same_check = same_source.filter(|prev| prev.source_revision == source_revision);

        let skill = SkillRecord {
            id: meta.skill_id.clone(),
            name,
            description: parsed.description,
            source_type: meta.source.source_type.clone(),
            source_ref,
            source_ref_resolved: same_check.and_then(|s| s.source_ref_resolved.clone()),
            source_subpath: meta.source.subpath.clone(),
            source_branch: meta.source.branch.clone(),
            source_revision,
            remote_revision: same_check.and_then(|s| s.remote_revision.clone()),
            central_path,
            content_hash: new_hash,
            enabled: meta.enabled,
            created_at: previous.map(|s| s.created_at).unwrap_or(now),
            updated_at,
            status: "ok".to_string(),
            update_status: same_check
                .map(|s| s.update_status.clone())
                .unwrap_or_else(|| "unknown".to_string()),
            last_checked_at: same_check.and_then(|s| s.last_checked_at),
            last_check_error: same_check.and_then(|s| s.last_check_error.clone()),
        };
        writes.push(ReindexWrite::Upsert {
            skill,
            tags: meta.tags,
            stamp: hashed.stamp,
        });
    }
    store.apply_reindex(&writes)?;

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

/// Whether the metadata of such a skill has the commit it was installed at.
fn carries_revision(source_type: &str) -> bool {
    matches!(source_type, "git" | "skillssh")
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
            revision: carries_revision(&skill.source_type)
                .then(|| skill.source_revision.clone())
                .flatten(),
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
    if !skills_dir.exists() {
        return Ok(false);
    }

    for entry in WalkDir::new(&skills_dir)
        .min_depth(1)
        .max_depth(6)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            name != ".git" && name != ".skills-manager"
        })
    {
        let entry = entry?;
        if entry.file_type().is_dir() && skill_metadata::is_valid_skill_dir(entry.path()) {
            return Ok(true);
        }
    }

    Ok(false)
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
    // Every change to one skill passes all of them through here. Writing the
    // unchanged ones too costs two syncs each, and the watcher reports every
    // write as a change to the library (#765). A link is replaced even so:
    // reading the metadata back passes over links.
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
        && fs::read(path).is_ok_and(|current| current == bytes)
    {
        return Ok(());
    }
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

    /// Notes live only in the database, keyed by skill id: a reindex (every
    /// launch and CLI command) and a local update keep them, and they are
    /// never written into the skill's files.
    #[test]
    fn skill_note_survives_reindex_and_update() {
        let repo = test_repo();
        let source = repo._tmp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), "---\nname: s\ndescription: d\n---\n").unwrap();
        let installed = super::super::installer::install_from_local(&source, None).unwrap();
        let mut record = sample_skill("skill-1", &installed.central_path);
        record.source_ref = Some(source.to_string_lossy().to_string());
        repo.store.insert_skill(&record).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        repo.store.set_note_for_skill("skill-1", "  for PDFs  ").unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        fs::write(source.join("SKILL.md"), "---\nname: s\ndescription: new\n---\n").unwrap();
        let result =
            crate::commands::skills::reimport_local_skill_internal(&repo.store, "skill-1", None)
                .unwrap();
        assert!(result.pending_removals.is_empty());
        assert_eq!(result.skill.description.as_deref(), Some("new"), "the update ran");
        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(
            repo.store.get_note_for_skill("skill-1").unwrap().as_deref(),
            Some("for PDFs")
        );
        let skill_md = fs::read_to_string(installed.central_path.join("SKILL.md")).unwrap();
        assert!(!skill_md.contains("for PDFs"));
        for entry in walkdir::WalkDir::new(central_repo::base_dir()) {
            let path = entry.unwrap().into_path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let text = fs::read_to_string(&path).unwrap_or_default();
                assert!(!text.contains("for PDFs"), "note leaked into {}", path.display());
            }
        }

        // A restore to a snapshot without the skill drops its row; restoring
        // back brings the same id, and the note with it.
        let record = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        repo.store.delete_skill("skill-1").unwrap();
        repo.store.insert_skill(&record).unwrap();
        assert_eq!(
            repo.store.get_note_for_skill("skill-1").unwrap().as_deref(),
            Some("for PDFs")
        );

        // Removing the skill removes its note.
        crate::commands::skills::delete_managed_skills_by_ids(&repo.store, &["skill-1".to_string()])
            .unwrap();
        assert_eq!(repo.store.get_note_for_skill("skill-1").unwrap(), None);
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
        // Git for Windows checks out with `core.autocrlf=true`, so the restored
        // file may be CRLF there; only the content matters.
        assert_eq!(
            fs::read_to_string(installed.central_path.join("SKILL.md"))
                .unwrap()
                .replace("\r\n", "\n"),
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

    /// Install, edit, restart: the edit changes the library copy, and the
    /// installed revision it is measured against must survive the re-index.
    #[test]
    fn reindex_keeps_the_installed_revision_when_the_library_copy_is_edited() {
        let repo = test_repo();
        let dir = write_skill_dir("demo");
        let mut skill = sample_skill("skill-1", &dir);
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_subpath = Some("skills/demo".into());
        skill.source_revision = Some("1".repeat(40));
        skill.remote_revision = Some("2".repeat(40));
        skill.content_hash = Some(super::super::content_hash::hash_directory(&dir).unwrap());
        skill.update_status = "update_available".into();
        repo.store.insert_skill(&skill).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let unchanged = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(unchanged.source_revision, skill.source_revision);

        fs::write(dir.join("extra.txt"), "edited after install").unwrap();
        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let edited = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(edited.source_revision, skill.source_revision);
        // The check compared revisions, and neither moved.
        assert_eq!(edited.remote_revision, skill.remote_revision);
        assert_eq!(edited.update_status, "update_available");
    }

    /// Another device installed a different revision: the synchronized
    /// metadata wins over the stale local record.
    #[test]
    fn reindex_takes_the_installed_revision_from_the_synchronized_metadata() {
        let repo = test_repo();
        let dir = write_skill_dir("demo");
        let mut skill = sample_skill("skill-1", &dir);
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_revision = Some("1".repeat(40));
        skill.content_hash = Some(super::super::content_hash::hash_directory(&dir).unwrap());
        repo.store.insert_skill(&skill).unwrap();
        skill.source_revision = Some("3".repeat(40));
        repo.store.update_skill_source_metadata(
            &skill.id,
            skill.source_ref.as_deref(),
            None,
            None,
            skill.source_revision.as_deref(),
        ).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        repo.store.update_skill_source_metadata(
            &skill.id,
            skill.source_ref.as_deref(),
            None,
            None,
            Some(&"1".repeat(40)),
        ).unwrap();
        repo.store.update_skill_check_state(&skill.id, None, "source_gone", None).unwrap();
        fs::write(dir.join("new.md"), "from the other device").unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let after = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(after.source_revision, Some("3".repeat(40)));
        // Updated elsewhere, so the source is back; checks skip `source_gone`.
        assert_eq!(after.update_status, "unknown");
    }

    /// A check that finds the skill unchanged at a newer commit records that
    /// commit (#561) without writing the metadata. A restart must keep it.
    #[test]
    fn reindex_keeps_the_revision_an_update_check_moved_to() {
        let repo = test_repo();
        let dir = write_skill_dir("demo");
        let mut skill = sample_skill("skill-1", &dir);
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_revision = Some("1".repeat(40));
        skill.content_hash = Some(super::super::content_hash::hash_directory(&dir).unwrap());
        repo.store.insert_skill(&skill).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let head = "2".repeat(40);
        repo.store.update_skill_source_revision(&skill.id, &head).unwrap();
        repo.store.update_skill_check_state(&skill.id, Some(&head), "up_to_date", None).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let after = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(after.source_revision.as_ref(), Some(&head));
        assert_eq!(after.remote_revision.as_ref(), Some(&head));
        assert_eq!(after.update_status, "up_to_date");
        assert!(after.last_checked_at.is_some());
    }

    /// Metadata from before the revision was carried has none; the record's own
    /// is kept for unchanged content only.
    #[test]
    fn reindex_without_a_synchronized_revision_keeps_the_local_one_for_unchanged_content_only() {
        let repo = test_repo();
        let dir = write_skill_dir("demo");
        let mut skill = sample_skill("skill-1", &dir);
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_revision = Some("1".repeat(40));
        skill.content_hash = Some(super::super::content_hash::hash_directory(&dir).unwrap());
        repo.store.insert_skill(&skill).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let file = metadata_dir().join("skills").join("skill-1.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        json["source"].as_object_mut().unwrap().remove("revision");
        fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();

        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let unchanged = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(unchanged.source_revision, skill.source_revision);

        fs::write(dir.join("extra.txt"), "edited").unwrap();
        reindex_from_metadata_unlocked(&repo.store).unwrap();
        let edited = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert!(edited.source_revision.is_none());
    }

    /// Installed before metadata carried the revision: the first launch adds it,
    /// so an edit made after that no longer makes a re-index forget it.
    #[test]
    fn a_launch_adds_the_revision_to_older_metadata() {
        let repo = test_repo();
        let dir = write_skill_dir("demo");
        let mut skill = sample_skill("skill-1", &dir);
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_revision = Some("1".repeat(40));
        skill.content_hash = Some(super::super::content_hash::hash_directory(&dir).unwrap());
        repo.store.insert_skill(&skill).unwrap();
        repo.store.set_tags_for_skill(&skill.id, &["kept".to_string()]).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let file = metadata_dir().join("skills").join("skill-1.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        json["source"].as_object_mut().unwrap().remove("revision");
        fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();

        reindex_from_metadata(&repo.store).unwrap();
        fs::write(dir.join("extra.txt"), "edited").unwrap();
        reindex_from_metadata(&repo.store).unwrap();

        let edited = repo.store.get_skill_by_id(&skill.id).unwrap().unwrap();
        assert_eq!(edited.source_revision, skill.source_revision);
        let tags = repo.store.get_tags_map().unwrap();
        assert_eq!(tags[&skill.id], ["kept"]);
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

    /// #765: one changed skill used to rewrite the file of every skill, and the
    /// watcher reported each of them as a change to the library.
    #[test]
    fn only_a_changed_record_is_written_again() {
        let repo = test_repo();
        stamped_skill(&repo, "s1");
        stamped_skill(&repo, "s2");
        write_all_from_db(&repo.store).unwrap();
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let files: Vec<PathBuf> = WalkDir::new(metadata_dir())
            .into_iter()
            .flatten()
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.into_path())
            .collect();
        for file in &files {
            set_mtime(file, long_ago);
        }

        repo.store
            .set_tags_for_skill("s1", &["new".to_string()])
            .unwrap();
        write_all_from_db(&repo.store).unwrap();

        let written: Vec<_> = files
            .iter()
            .filter(|file| fs::metadata(file).unwrap().modified().unwrap() != long_ago)
            .map(|file| file.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(written, ["s1.json"]);
        assert!(files.len() > 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_record_is_replaced_by_a_file() {
        let repo = test_repo();
        stamped_skill(&repo, "s1");
        write_all_from_db(&repo.store).unwrap();
        let record = metadata_dir().join("skills").join("s1.json");
        let elsewhere = repo._tmp.path().join("elsewhere.json");
        fs::rename(&record, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &record).unwrap();

        write_all_from_db(&repo.store).unwrap();
        assert!(fs::symlink_metadata(&record).unwrap().is_file());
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

    /// #623 again, for a skill with an installed revision: most of a library.
    #[test]
    fn reindex_reuses_the_hash_of_an_unchanged_git_skill() {
        let repo = test_repo();
        let dir = stamped_skill(&repo, "big");
        let mut skill = repo.store.get_skill_by_id("big").unwrap().unwrap();
        skill.source_type = "git".into();
        skill.source_ref = Some("https://example.com/original.git".into());
        skill.source_revision = Some("1".repeat(40));
        repo.store.upsert_skill(&skill).unwrap();
        write_all_from_db_unlocked(&repo.store).unwrap();
        let before = files_read();

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(files_read(), before, "{dir:?} was read again");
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

    /// Runs SQL on the test database from a connection of its own.
    fn execute_sql(repo: &TestRepo, sql: &str) {
        rusqlite::Connection::open(repo._tmp.path().join("repo").join("test.db"))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }

    fn central_paths(store: &SkillStore) -> BTreeMap<String, String> {
        let skills = store.get_all_skills().unwrap();
        skills.into_iter().map(|s| (s.id, s.central_path)).collect()
    }

    #[test]
    fn a_reindex_that_fails_on_the_last_skill_changes_no_row() {
        let repo = test_repo();
        for id in ["s1", "s2", "s3"] {
            stamped_skill(&repo, id);
        }
        // Gone from the metadata, so the reindex also has a row to delete.
        fs::remove_file(metadata_dir().join("skills").join("s2.json")).unwrap();
        let before = central_paths(&repo.store);
        execute_sql(
            &repo,
            "CREATE TABLE written (id TEXT);
             CREATE TRIGGER fail_last BEFORE UPDATE ON skills
             WHEN NEW.central_path NOT LIKE 'sm-reindex-parked:%' BEGIN
                 SELECT RAISE(ABORT, 'last skill') WHERE EXISTS (SELECT 1 FROM written);
                 INSERT INTO written VALUES (NEW.id);
             END;",
        );

        assert!(reindex_from_metadata_unlocked(&repo.store).is_err());

        assert_eq!(central_paths(&repo.store), before);
    }

    #[test]
    fn a_stamp_that_cannot_be_written_does_not_fail_the_reindex() {
        let repo = test_repo();
        let dir = stamped_skill(&repo, "s1");
        fs::write(dir.join("notes.md"), "changed content").unwrap();
        execute_sql(
            &repo,
            "CREATE TRIGGER no_stamps BEFORE INSERT ON skill_content_stamps
             BEGIN SELECT RAISE(ABORT, 'no stamps'); END;",
        );

        reindex_from_metadata_unlocked(&repo.store).unwrap();

        assert_eq!(
            content_hash_of(&repo.store, "s1"),
            Some(super::super::content_hash::hash_directory(&dir).unwrap())
        );
    }

    /// SQLite rolls the whole transaction back on errors such as a full disk.
    #[test]
    fn a_stamp_error_that_ends_the_transaction_fails_the_reindex() {
        let repo = test_repo();
        // Both stamped before either changes: stamping one reindexes the other.
        for dir in ["s1", "s2"].map(|id| stamped_skill(&repo, id)) {
            fs::write(dir.join("notes.md"), "changed content").unwrap();
        }
        let hashes = || ["s1", "s2"].map(|id| content_hash_of(&repo.store, id));
        let before = hashes();
        execute_sql(
            &repo,
            "CREATE TRIGGER disk_full BEFORE INSERT ON skill_content_stamps
             BEGIN SELECT RAISE(ROLLBACK, 'disk full'); END;",
        );

        assert!(reindex_from_metadata_unlocked(&repo.store).is_err());

        assert_eq!(hashes(), before);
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
}
