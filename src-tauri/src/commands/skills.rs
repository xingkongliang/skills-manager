use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::State;
use walkdir::WalkDir;

use crate::core::{
    audit_log::AuditDraft,
    central_repo,
    error::AppError,
    file_manager, git_fetcher,
    install_cancel::InstallCancelRegistry,
    installer, path_guard,
    repo_lock::RepoLock,
    scanner, scenario_service,
    skill_metadata::{self, is_valid_skill_dir},
    skill_store::{SkillRecord, SkillStore, SkillTargetRecord},
    sync_engine, sync_metadata,
    timing::should_log_first_or_slow,
    well_known,
};

#[derive(Debug, Serialize)]
pub struct UpdateSkillResult {
    pub skill: ManagedSkillDto,
    /// Whether the skill's file content actually changed.
    /// False when a monorepo commit didn't touch this skill's subdirectory.
    pub content_changed: bool,
    /// What the update would remove, when it declined because of it (#256).
    /// Non-empty means **nothing was changed**: show these and call again with
    /// `approved_removals` set to `removal_approval` if the user accepts.
    ///
    /// Empty on every ordinary update, including approved ones.
    pub pending_removals: Vec<PendingRemoval>,
    /// Identifies exactly what `pending_removals` describes. Passing it back
    /// approves *that* list against *that* revision and nothing else — if the
    /// remote moves on, or the skill writes another file while the dialog is
    /// open, the approval no longer matches and the user is asked again.
    pub removal_approval: Option<String>,
}

/// Stands in for a revision when binding a re-import's approval: there is no
/// remote to move on, but the removal set still has to be bound.
const REIMPORT_APPROVAL_DOMAIN: &str = "reimport";

/// Result of re-importing a local skill from its source path.
#[derive(Debug, Serialize)]
pub struct ReimportSkillResult {
    pub skill: ManagedSkillDto,
    /// Non-empty means **nothing was changed** — see [`UpdateSkillResult`].
    pub pending_removals: Vec<PendingRemoval>,
    /// Approves exactly `pending_removals` — see [`UpdateSkillResult`].
    pub removal_approval: Option<String>,
}

/// Where a path about to be removed lives.
#[derive(Debug, Clone, Serialize)]
pub struct PendingRemoval {
    /// [`LIBRARY_LOCATION`], or the key of the agent whose deployed copy holds
    /// it. The user needs to know which directory to go and rescue.
    pub location: String,
    pub path: String,
}

/// `PendingRemoval::location` for the central library, as opposed to an agent's
/// deployed copy.
pub const LIBRARY_LOCATION: &str = "library";

enum UpdateOutcome {
    SourceGone,
    Applied {
        content_changed: bool,
    },
    /// Declined, having changed nothing.
    Held {
        pending: Vec<PendingRemoval>,
        approval: String,
    },
}

/// Everything a replacement would take away — from the library and from every
/// copy-mode deployment of this skill.
///
/// `staged` is the tree about to be installed, or `None` when the library keeps
/// what it already has. Even then the deployments are torn down and rebuilt from
/// it, which loses files just as effectively, so they are always checked.
///
/// Compared against the *staged* tree rather than the source it came from: the
/// installer drops `.git` and every symlink, so anything else would report a
/// path as surviving that the swap goes on to remove.
pub(crate) fn pending_removals_for(
    store: &SkillStore,
    skill: &SkillRecord,
    staged: Option<&Path>,
) -> Result<Vec<PendingRemoval>, AppError> {
    let library = Path::new(&skill.central_path);
    let mut pending = Vec::new();

    if let Some(staged) = staged {
        for path in crate::core::removals::removed_paths(library, staged).map_err(AppError::io)? {
            pending.push(PendingRemoval {
                location: LIBRARY_LOCATION.to_string(),
                path,
            });
        }
    }

    let effective_new = staged.unwrap_or(library);
    for target in store
        .get_targets_for_skill(&skill.id)
        .map_err(AppError::db)?
    {
        if target.mode != "copy" {
            continue;
        }
        for path in
            crate::core::removals::removed_paths(Path::new(&target.target_path), effective_new)
                .map_err(AppError::io)?
        {
            pending.push(PendingRemoval {
                location: target.tool.clone(),
                path,
            });
        }
    }
    Ok(pending)
}

/// A stable name for one exact set of removals at one exact revision.
fn removal_approval_token(revision: &str, pending: &[PendingRemoval]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(revision.as_bytes());
    let mut rows: Vec<String> = pending
        .iter()
        .map(|p| format!("{}\u{0}{}", p.location, p.path))
        .collect();
    rows.sort();
    for row in rows {
        hasher.update(row.as_bytes());
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// Removes a staged directory unless the swap claimed it.
struct StagedPathGuard<'a> {
    path: &'a Path,
    armed: std::cell::Cell<bool>,
}

impl<'a> StagedPathGuard<'a> {
    fn new(path: &'a Path, armed: bool) -> Self {
        Self {
            path,
            armed: std::cell::Cell::new(armed),
        }
    }

    /// The swap has taken ownership of it; there is nothing left to clean.
    fn release(&self) {
        self.armed.set(false);
    }
}

impl Drop for StagedPathGuard<'_> {
    fn drop(&mut self) {
        if self.armed.get() {
            // Declining an update must leave nothing behind — a stray
            // `.name.staged-<uuid>` inside the library is picked up by the
            // metadata rebuild scan as a skill of its own.
            let _ = remove_path_if_exists(self.path);
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BatchUpdateSkillsResult {
    pub source_gone: Vec<String>,
    pub refreshed: usize,
    pub unchanged: usize,
    pub failed: Vec<String>,
    /// Skills left alone because updating would have removed files the new
    /// version does not have. Named so the user can go and look, rather than
    /// wondering why the badge did not clear.
    pub held_back: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct BatchDeleteSkillsResult {
    pub deleted: usize,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstallConflictMode {
    #[default]
    KeepExisting,
    Overwrite,
}

#[derive(Debug, Serialize)]
pub struct InstallLocalResult {
    pub skill_id: String,
    pub name: String,
    pub overwritten: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct InstallBatchOutcome {
    pub installed: usize,
    pub overwritten: usize,
    pub skipped: usize,
}

#[derive(Debug, Serialize)]
pub struct LocalInstallPrepared {
    pub target_name: String,
    pub temp_dir: Option<String>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ManagedSkillDto {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub source_type: String,
    pub source_ref: Option<String>,
    pub source_ref_resolved: Option<String>,
    pub source_subpath: Option<String>,
    pub source_branch: Option<String>,
    pub source_revision: Option<String>,
    pub remote_revision: Option<String>,
    pub update_status: String,
    pub last_checked_at: Option<i64>,
    pub last_check_error: Option<String>,
    pub central_path: String,
    pub enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub status: String,
    pub targets: Vec<TargetDto>,
    pub preset_ids: Vec<String>,
    pub tags: Vec<String>,
    /// Local user-authored note, stored in skill_notes (never in SKILL.md).
    pub note: String,
}

#[derive(Debug, Serialize)]
pub struct TargetDto {
    pub id: String,
    pub skill_id: String,
    pub tool: String,
    pub target_path: String,
    pub mode: String,
    pub status: String,
    pub synced_at: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct SkillDocumentDto {
    pub skill_id: String,
    pub filename: String,
    pub content: String,
    pub central_path: String,
}

#[derive(Debug, Serialize)]
pub struct SourceSkillDocumentDto {
    pub skill_id: String,
    pub filename: String,
    pub content: String,
    pub source_label: String,
    pub revision: String,
}

/// One file in a skill's central copy, from the same enumeration as the
/// content hash and the source diff.
#[derive(Debug, Serialize, PartialEq)]
pub struct SkillFileDto {
    pub relative_path: String,
    pub size: u64,
    pub executable: bool,
}

#[derive(Debug, Serialize)]
pub struct SkillFileContentDto {
    pub relative_path: String,
    /// "text" | "binary" | "too_large"
    pub content_kind: String,
    /// Present only when `content_kind == "text"`.
    pub text: Option<String>,
}

/// Whole-directory diff between the central copy (`original`) and the source
/// (`updated`), covering the same file scope that drives the update badge so
/// the diff can never come back empty while the badge says "update available".
#[derive(Debug, Serialize)]
pub struct SkillSourceDiffDto {
    pub skill_id: String,
    pub source_label: String,
    pub revision: String,
    pub entries: Vec<SkillSourceDiffEntryDto>,
    /// More files differ than `entries` lists ([`MAX_DIFF_ENTRIES`]); the
    /// scan stopped there, so the total is unknown.
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct SkillSourceDiffEntryDto {
    pub relative_path: String,
    /// "added" | "removed" | "modified"
    pub status: String,
    /// "text" | "binary" | "too_large" | "permission_only" | "omitted"
    /// ("omitted": text past the preview's [`MAX_DIFF_TEXT_BYTES`] budget)
    pub content_kind: String,
    /// Present only when `content_kind == "text"`.
    pub original_text: Option<String>,
    pub updated_text: Option<String>,
    pub executable_before: bool,
    pub executable_after: bool,
}

#[derive(Debug, Clone)]
pub struct InstallSourceMetadata {
    pub source_type: String,
    pub source_ref: Option<String>,
    pub source_ref_resolved: Option<String>,
    pub source_subpath: Option<String>,
    pub source_branch: Option<String>,
    pub source_revision: Option<String>,
    pub remote_revision: Option<String>,
    pub update_status: String,
}

#[derive(Debug, Clone)]
pub struct GitSkillSource {
    pub clone_url: String,
    pub branch: Option<String>,
    pub subpath: Option<String>,
    pub locator_skill_id: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct GitSkillPreview {
    /// Path relative to the resolved scan root, using `/` separators. Stable key.
    pub rel_path: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct GitPreviewResult {
    pub temp_dir: String,
    pub skills: Vec<GitSkillPreview>,
}

#[derive(Debug, serde::Deserialize)]
pub struct SkillInstallItem {
    pub rel_path: String,
    pub name: String,
}

struct CancelRegistrationGuard {
    registry: Arc<InstallCancelRegistry>,
    key: String,
}

impl CancelRegistrationGuard {
    fn new(registry: Arc<InstallCancelRegistry>, key: String) -> Self {
        Self { registry, key }
    }
}

impl Drop for CancelRegistrationGuard {
    fn drop(&mut self) {
        self.registry.remove(&self.key);
    }
}

static GET_MANAGED_SKILLS_FIRST_CALL: AtomicBool = AtomicBool::new(true);

#[tauri::command]
pub async fn get_managed_skills(
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<ManagedSkillDto>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let start = Instant::now();
        let skills = store.get_all_skills().map_err(AppError::db)?;
        let all_targets = store.get_all_targets().map_err(AppError::db)?;
        let tags_map = store.get_tags_map().map_err(AppError::db)?;
        let notes_map = store.get_notes_map().map_err(AppError::db)?;
        let count = skills.len();
        let dtos: Vec<ManagedSkillDto> = skills
            .into_iter()
            .map(|skill| managed_skill_to_dto(&store, skill, &all_targets, &tags_map, &notes_map))
            .collect();
        let elapsed_ms = start.elapsed().as_millis();
        if should_log_first_or_slow(&GET_MANAGED_SKILLS_FIRST_CALL, elapsed_ms, 100) {
            log::info!("get_managed_skills: {count} skills in {elapsed_ms} ms");
        }
        Ok(dtos)
    })
    .await?
}

#[tauri::command]
pub async fn get_skills_for_preset(
    preset_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<ManagedSkillDto>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let skills = store
            .get_skills_for_scenario(&preset_id)
            .map_err(AppError::db)?;
        let all_targets = store.get_all_targets().map_err(AppError::db)?;
        let tags_map = store.get_tags_map().map_err(AppError::db)?;
        let notes_map = store.get_notes_map().map_err(AppError::db)?;

        Ok(skills
            .into_iter()
            .map(|skill| managed_skill_to_dto(&store, skill, &all_targets, &tags_map, &notes_map))
            .collect())
    })
    .await?
}

#[tauri::command]
pub async fn get_skill_document(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<SkillDocumentDto, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let skill = store
            .get_skill_by_id(&skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill not found"))?;

        let (filename, content) = read_skill_document_from_dir(Path::new(&skill.central_path))?;

        Ok(SkillDocumentDto {
            skill_id,
            filename,
            content,
            central_path: skill.central_path,
        })
    })
    .await?
}

#[tauri::command]
pub async fn get_source_skill_document(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<SourceSkillDocumentDto, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let skill = store
            .get_skill_by_id(&skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill not found"))?;

        if matches!(skill.source_type.as_str(), "local" | "import") {
            let source_path = skill.source_ref.as_ref().ok_or_else(|| {
                AppError::not_found("Local skill is missing its original source path")
            })?;
            let source_dir = PathBuf::from(source_path);
            if !source_dir.exists() {
                return Err(AppError::not_found("Original source path no longer exists"));
            }
            let (filename, content) = read_skill_document_from_dir(&source_dir)?;
            return Ok(SourceSkillDocumentDto {
                skill_id,
                filename,
                content,
                source_label: source_label_for_skill(&skill),
                revision: "workspace".to_string(),
            });
        }

        if !matches!(skill.source_type.as_str(), "git" | "skillssh") {
            return Err(AppError::invalid_input(
                "Skill does not support source diff preview",
            ));
        }

        let git_source = git_source_from_skill(&skill)?;
        git_fetcher::validate_git_url(&git_source.clone_url).map_err(AppError::git)?;
        let remote_revision = git_fetcher::resolve_remote_revision(
            &git_source.clone_url,
            git_source.branch.as_deref(),
            proxy_url.as_deref(),
        )
        .map_err(AppError::git)?;

        let temp_dir = git_fetcher::clone_repo_ref_scoped(
            &git_source.clone_url,
            git_source.branch.as_deref(),
            git_source.subpath.as_deref(),
            None,
            proxy_url.as_deref(),
            None,
        )
        .map_err(AppError::classify_git_error)?;

        let result = (|| -> Result<SourceSkillDocumentDto, AppError> {
            git_fetcher::checkout_revision(&temp_dir, &remote_revision).map_err(AppError::git)?;
            let skill_dir = resolve_skill_dir(
                &temp_dir,
                git_source.subpath.as_deref(),
                git_source.locator_skill_id.as_deref(),
            )?;
            let (filename, content) = read_skill_document_from_dir(&skill_dir)?;

            Ok(SourceSkillDocumentDto {
                skill_id,
                filename,
                content,
                source_label: source_label_for_skill(&skill),
                revision: remote_revision,
            })
        })();

        git_fetcher::cleanup_temp(&temp_dir);
        result
    })
    .await?
}

fn skill_central_dir(store: &SkillStore, skill_id: &str) -> Result<PathBuf, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;
    Ok(PathBuf::from(skill.central_path))
}

fn list_skill_files_in(dir: &Path) -> Vec<SkillFileDto> {
    crate::core::content_hash::list_content_files(dir)
        .into_iter()
        .map(|entry| SkillFileDto {
            size: std::fs::metadata(&entry.path).map(|m| m.len()).unwrap_or(0),
            executable: entry.is_executable(),
            relative_path: entry.relative_path,
        })
        .collect()
}

/// Reads only a file the content enumeration returned, looked up by exact
/// `relative_path`. The requested string is never joined onto the directory,
/// so `../`, absolute paths and symlinks out of the skill (the walk does not
/// follow them) cannot be reached.
fn read_skill_file_in(dir: &Path, relative_path: &str) -> Result<SkillFileContentDto, AppError> {
    let entry = crate::core::content_hash::list_content_files(dir)
        .into_iter()
        .find(|entry| entry.relative_path == relative_path)
        .ok_or_else(|| AppError::not_found(format!("File not found in skill: {relative_path}")))?;
    // Judge the size before reading, so a large model or archive in the skill
    // is not pulled into memory just to be reported as too large.
    let too_large = std::fs::metadata(&entry.path)
        .map(|m| m.len() > MAX_DIFF_FILE_BYTES as u64)
        .unwrap_or(false);
    let (kind, text) = if too_large {
        ("too_large", None)
    } else {
        // A read failure (permissions, a file removed since the walk) is an
        // error, not "binary": classify_diff_bytes treats None as binary for
        // the diff, where it means a side without the file.
        let bytes = std::fs::read(&entry.path)
            .map_err(|e| AppError::io(format!("Failed to read {relative_path}: {e}")))?;
        classify_diff_bytes(Some(bytes))
    };
    Ok(SkillFileContentDto {
        relative_path: entry.relative_path,
        content_kind: kind.into(),
        text,
    })
}

#[tauri::command]
pub async fn list_skill_files(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<SkillFileDto>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = skill_central_dir(&store, &skill_id)?;
        Ok(list_skill_files_in(&dir))
    })
    .await?
}

#[tauri::command]
pub async fn read_skill_file(
    skill_id: String,
    relative_path: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<SkillFileContentDto, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = skill_central_dir(&store, &skill_id)?;
        read_skill_file_in(&dir, &relative_path)
    })
    .await?
}

/// Shows the skill's central copy in the file manager. The path comes from
/// the id, never from the frontend (same reasoning as `reveal_project_folder`).
#[tauri::command]
pub async fn reveal_skill_folder(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = skill_central_dir(&store, &skill_id)?;
        if !path.is_dir() {
            return Err(AppError::invalid_input(format!(
                "Folder does not exist: {}",
                path.display()
            )));
        }
        // explorer.exe exits non-zero even when it succeeds, so the platform
        // branch is judged by `exit_is_failure` rather than checked here.
        let status = file_manager::reveal_item(&path).map_err(AppError::io)?;
        if file_manager::exit_is_failure(status.success()) {
            return Err(AppError::io(format!(
                "File manager exited with status: {status}"
            )));
        }
        Ok(())
    })
    .await?
}

/// Files larger than this are flagged but not sent to the frontend — the
/// line diff is O(n²), so previewing a huge file would hang the UI.
const MAX_DIFF_FILE_BYTES: usize = 256 * 1024;

/// Classify a file's bytes for diffing: oversized and binary files get a
/// summary row instead of a text body.
fn classify_diff_bytes(bytes: Option<Vec<u8>>) -> (&'static str, Option<String>) {
    match bytes {
        Some(b) if b.len() > MAX_DIFF_FILE_BYTES => ("too_large", None),
        Some(b) if b.contains(&0) => ("binary", None),
        Some(b) => match String::from_utf8(b) {
            Ok(text) => ("text", Some(text)),
            Err(_) => ("binary", None),
        },
        None => ("binary", None),
    }
}

/// The source diff is a preview, so it is bounded however many files differ
/// (#658: 5,000+ changed files took the window to 13 GB). At most this many
/// entries are listed; the scan stops at the next difference.
const MAX_DIFF_ENTRIES: usize = 200;

/// Text sent across all entries, both sides together. Entries past it are
/// listed without their text (`"omitted"`).
const MAX_DIFF_TEXT_BYTES: usize = 2 * 1024 * 1024;

/// One side of a file pair: read only when small enough to preview, so a
/// large model or archive in the skill is never pulled into memory.
enum DiffSide {
    Bytes(Vec<u8>),
    TooLarge(u64),
    Unreadable,
}

fn read_diff_side(path: &Path) -> DiffSide {
    use std::io::Read;
    let len = match std::fs::metadata(path) {
        Ok(m) if m.len() > MAX_DIFF_FILE_BYTES as u64 => return DiffSide::TooLarge(m.len()),
        Ok(m) => m.len(),
        Err(_) => return DiffSide::Unreadable,
    };
    // Read no more than the limit even if the file grew since the stat.
    let mut bytes = Vec::with_capacity(len as usize);
    let read = std::fs::File::open(path)
        .and_then(|f| f.take(MAX_DIFF_FILE_BYTES as u64 + 1).read_to_end(&mut bytes));
    match read {
        Ok(_) if bytes.len() > MAX_DIFF_FILE_BYTES => DiffSide::TooLarge(bytes.len() as u64),
        Ok(_) => DiffSide::Bytes(bytes),
        Err(_) => DiffSide::Unreadable,
    }
}

fn classify_diff_side(side: DiffSide) -> (&'static str, Option<String>) {
    match side {
        DiffSide::Bytes(bytes) => classify_diff_bytes(Some(bytes)),
        DiffSide::TooLarge(_) => ("too_large", None),
        DiffSide::Unreadable => ("binary", None),
    }
}

/// Compare two files too large to preview a block at a time.
fn same_large_file(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    fn fill(file: &mut std::fs::File, buf: &mut [u8]) -> Option<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            match file.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => return None,
            }
        }
        Some(filled)
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut ba = vec![0u8; 64 * 1024];
    let mut bb = vec![0u8; 64 * 1024];
    loop {
        match (fill(&mut fa, &mut ba), fill(&mut fb, &mut bb)) {
            (Some(na), Some(nb)) if na == nb && ba[..na] == bb[..nb] => {
                if na == 0 {
                    return true;
                }
            }
            _ => return false,
        }
    }
}

struct SourceDiffEntries {
    entries: Vec<SkillSourceDiffEntryDto>,
    truncated: bool,
}

/// Diff the whole content scope of two skill directories. `original_dir` is
/// the central copy (old), `updated_dir` is the source (new). Uses the same
/// file enumeration as the hash so it reports exactly what flips the badge,
/// within the preview's limits ([`MAX_DIFF_ENTRIES`], [`MAX_DIFF_TEXT_BYTES`]).
fn build_source_diff_entries(original_dir: &Path, updated_dir: &Path) -> SourceDiffEntries {
    use crate::core::content_hash::{self, ContentEntry};
    use std::collections::BTreeMap;

    let index = |dir: &Path| -> BTreeMap<String, ContentEntry> {
        content_hash::list_content_files(dir)
            .into_iter()
            .map(|e| (e.relative_path.clone(), e))
            .collect()
    };
    let original = index(original_dir);
    let updated = index(updated_dir);

    let mut keys: Vec<&String> = original.keys().chain(updated.keys()).collect();
    keys.sort();
    keys.dedup();

    let mut entries = Vec::new();
    let mut text_bytes = 0usize;
    let mut truncated = false;
    for key in keys {
        let entry = match (original.get(key), updated.get(key)) {
            (None, Some(u)) => {
                let (kind, text) = classify_diff_side(read_diff_side(&u.path));
                SkillSourceDiffEntryDto {
                    relative_path: key.clone(),
                    status: "added".into(),
                    content_kind: kind.into(),
                    original_text: None,
                    updated_text: text,
                    executable_before: false,
                    executable_after: u.is_executable(),
                }
            }
            (Some(o), None) => {
                let (kind, text) = classify_diff_side(read_diff_side(&o.path));
                SkillSourceDiffEntryDto {
                    relative_path: key.clone(),
                    status: "removed".into(),
                    content_kind: kind.into(),
                    original_text: text,
                    updated_text: None,
                    executable_before: o.is_executable(),
                    executable_after: false,
                }
            }
            (Some(o), Some(u)) => {
                let o_side = read_diff_side(&o.path);
                let u_side = read_diff_side(&u.path);
                let exec_before = o.is_executable();
                let exec_after = u.is_executable();
                let bytes_equal = match (&o_side, &u_side) {
                    (DiffSide::Bytes(a), DiffSide::Bytes(b)) => a == b,
                    (DiffSide::TooLarge(a), DiffSide::TooLarge(b)) => {
                        a == b && same_large_file(&o.path, &u.path)
                    }
                    _ => false,
                };

                if bytes_equal {
                    if exec_before == exec_after {
                        continue; // unchanged — must match the hash's verdict
                    }
                    SkillSourceDiffEntryDto {
                        relative_path: key.clone(),
                        status: "modified".into(),
                        content_kind: "permission_only".into(),
                        original_text: None,
                        updated_text: None,
                        executable_before: exec_before,
                        executable_after: exec_after,
                    }
                } else {
                    let (o_kind, o_text) = classify_diff_side(o_side);
                    let (u_kind, u_text) = classify_diff_side(u_side);
                    let (kind, original_text, updated_text) =
                        if o_kind == "text" && u_kind == "text" {
                            ("text", o_text, u_text)
                        } else if o_kind == "too_large" || u_kind == "too_large" {
                            ("too_large", None, None)
                        } else {
                            ("binary", None, None)
                        };
                    SkillSourceDiffEntryDto {
                        relative_path: key.clone(),
                        status: "modified".into(),
                        content_kind: kind.into(),
                        original_text,
                        updated_text,
                        executable_before: exec_before,
                        executable_after: exec_after,
                    }
                }
            }
            (None, None) => continue,
        };

        if entries.len() == MAX_DIFF_ENTRIES {
            truncated = true;
            break;
        }
        let mut entry = entry;
        if entry.content_kind == "text" {
            let size = entry.original_text.as_ref().map_or(0, String::len)
                + entry.updated_text.as_ref().map_or(0, String::len);
            if text_bytes + size > MAX_DIFF_TEXT_BYTES {
                entry.content_kind = "omitted".into();
                entry.original_text = None;
                entry.updated_text = None;
            } else {
                text_bytes += size;
            }
        }
        entries.push(entry);
    }

    SourceDiffEntries { entries, truncated }
}

#[tauri::command]
pub async fn get_skill_source_diff(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<SkillSourceDiffDto, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let skill = store
            .get_skill_by_id(&skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill not found"))?;

        let central_dir = PathBuf::from(&skill.central_path);
        let source_label = source_label_for_skill(&skill);

        if matches!(skill.source_type.as_str(), "local" | "import") {
            let source_path = skill.source_ref.as_ref().ok_or_else(|| {
                AppError::not_found("Local skill is missing its original source path")
            })?;
            let source_dir = PathBuf::from(source_path);
            if !source_dir.exists() {
                return Err(AppError::not_found("Original source path no longer exists"));
            }
            let diff = build_source_diff_entries(&central_dir, &source_dir);
            return Ok(SkillSourceDiffDto {
                skill_id,
                source_label,
                revision: "workspace".to_string(),
                entries: diff.entries,
                truncated: diff.truncated,
            });
        }

        if !matches!(skill.source_type.as_str(), "git" | "skillssh") {
            return Err(AppError::invalid_input(
                "Skill does not support source diff preview",
            ));
        }

        let git_source = git_source_from_skill(&skill)?;
        git_fetcher::validate_git_url(&git_source.clone_url).map_err(AppError::git)?;
        let remote_revision = git_fetcher::resolve_remote_revision(
            &git_source.clone_url,
            git_source.branch.as_deref(),
            proxy_url.as_deref(),
        )
        .map_err(AppError::git)?;

        let temp_dir = git_fetcher::clone_repo_ref_scoped(
            &git_source.clone_url,
            git_source.branch.as_deref(),
            git_source.subpath.as_deref(),
            None,
            proxy_url.as_deref(),
            None,
        )
        .map_err(AppError::classify_git_error)?;

        let result = (|| -> Result<SkillSourceDiffDto, AppError> {
            git_fetcher::checkout_revision(&temp_dir, &remote_revision).map_err(AppError::git)?;
            let skill_dir = resolve_skill_dir(
                &temp_dir,
                git_source.subpath.as_deref(),
                git_source.locator_skill_id.as_deref(),
            )?;
            let diff = build_source_diff_entries(&central_dir, &skill_dir);
            Ok(SkillSourceDiffDto {
                skill_id,
                source_label,
                revision: remote_revision,
                entries: diff.entries,
                truncated: diff.truncated,
            })
        })();

        git_fetcher::cleanup_temp(&temp_dir);
        result
    })
    .await?
}

fn read_skill_document_from_dir(dir: &Path) -> Result<(String, String), AppError> {
    let candidates = [
        "SKILL.md",
        "skill.md",
        "CLAUDE.md",
        "claude.md",
        "README.md",
        "readme.md",
    ];

    for name in &candidates {
        let path = dir.join(name);
        if path.exists() {
            let content = std::fs::read_to_string(&path)?;
            return Ok((name.to_string(), content));
        }
    }

    for e in WalkDir::new(dir).max_depth(4).into_iter().flatten() {
        let fname = e.file_name().to_string_lossy();
        if candidates.contains(&fname.as_ref()) {
            let content = std::fs::read_to_string(e.path())?;
            return Ok((fname.to_string(), content));
        }
    }

    Err(AppError::not_found("No documentation file found"))
}

fn source_label_for_skill(skill: &SkillRecord) -> String {
    match skill.source_type.as_str() {
        "skillssh" => "skills.sh".to_string(),
        "git" => "Git".to_string(),
        "local" => "Local".to_string(),
        "import" => "Imported".to_string(),
        other => other.to_string(),
    }
}

#[tauri::command]
pub async fn delete_managed_skill(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = delete_managed_skills_by_ids(&store, &[skill_id.clone()])?;
        if result.deleted == 0 {
            return Err(AppError::not_found("Skill not found"));
        }
        Ok(())
    })
    .await?
}

#[tauri::command]
pub async fn delete_managed_skills(
    skill_ids: Vec<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<BatchDeleteSkillsResult, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || delete_managed_skills_by_ids(&store, &skill_ids))
        .await?
}

pub fn delete_managed_skills_by_ids(
    store: &SkillStore,
    skill_ids: &[String],
) -> Result<BatchDeleteSkillsResult, AppError> {
    sync_metadata::with_repo_lock("delete skills", || {
        let mut deleted = 0;
        let mut failed = Vec::new();

        for skill_id in skill_ids {
            let Some(skill) = store.get_skill_by_id(skill_id)? else {
                store.log_audit(
                    AuditDraft::new("remove")
                        .skill(skill_id.clone(), "")
                        .fail("not found"),
                );
                failed.push(skill_id.clone());
                continue;
            };

            // Checked before anything is removed, deployments included.
            if let Err(error) = library_dir(&skill.central_path) {
                store.log_audit(
                    AuditDraft::new("remove")
                        .skill(skill_id.clone(), skill.name.clone())
                        .fail(error.to_string()),
                );
                failed.push(skill_id.clone());
                continue;
            }

            let targets = store.get_targets_for_skill(skill_id)?;
            for target in &targets {
                sync_engine::remove_recorded_target_or_warn(
                    &PathBuf::from(&target.target_path),
                    &target.mode,
                );
            }

            let central = PathBuf::from(&skill.central_path);
            if central.exists() {
                std::fs::remove_dir_all(&central).ok();
            }

            store.delete_skill(skill_id)?;
            store.set_note_for_skill(skill_id, "")?;
            store.log_audit(
                AuditDraft::new("remove")
                    .skill(skill_id.clone(), skill.name.clone())
                    .ok(),
            );
            deleted += 1;
        }

        if deleted > 0 {
            sync_metadata::write_all_from_db_unlocked(store)?;
        }

        Ok(BatchDeleteSkillsResult { deleted, failed })
    })
    .map_err(AppError::db)
}

/// Append an audit log entry summarising an install attempt.
/// `source_label` is short text identifying the source (e.g. "local", "git", "skillssh").
fn log_install_outcome(
    store: &SkillStore,
    source_label: &str,
    outcome: Result<&(String, String), &AppError>,
) {
    let draft = AuditDraft::new("install").detail(source_label);
    let draft = match outcome {
        Ok((id, name)) => draft.skill(id.clone(), name.clone()).ok(),
        Err(e) => draft.fail(e.to_string()),
    };
    store.log_audit(draft);
}

fn log_update_outcome(
    store: &SkillStore,
    skill_id: &str,
    source_label: &str,
    outcome: Result<&UpdateSkillResult, &AppError>,
) {
    let mut draft = AuditDraft::new("update").detail(source_label);
    match outcome {
        Ok(result) if !result.pending_removals.is_empty() => {
            // Held back, not applied. Recording it as a successful "unchanged"
            // would make the audit trail disagree with what actually happened.
            draft = draft
                .skill(result.skill.id.clone(), result.skill.name.clone())
                .detail(format!(
                    "{source_label}; held back — would remove {} path(s)",
                    result.pending_removals.len()
                ))
                .ok();
        }
        Ok(result) => {
            draft = draft
                .skill(result.skill.id.clone(), result.skill.name.clone())
                .detail(if result.content_changed {
                    format!("{source_label}; content changed")
                } else {
                    format!("{source_label}; unchanged")
                })
                .ok();
        }
        Err(e) => {
            let name = store
                .get_skill_by_id(skill_id)
                .ok()
                .flatten()
                .map(|s| s.name)
                .unwrap_or_default();
            draft = draft.skill(skill_id.to_string(), name).fail(e.to_string());
        }
    }
    store.log_audit(draft);
}

fn log_reimport_outcome(
    store: &SkillStore,
    skill_id: &str,
    outcome: Result<&ReimportSkillResult, &AppError>,
) {
    let mut draft = AuditDraft::new("update").detail("local");
    match outcome {
        Ok(result) if !result.pending_removals.is_empty() => {
            draft = draft
                .skill(result.skill.id.clone(), result.skill.name.clone())
                .detail(format!(
                    "local; held back — would remove {} path(s)",
                    result.pending_removals.len()
                ))
                .ok();
        }
        Ok(result) => {
            draft = draft
                .skill(result.skill.id.clone(), result.skill.name.clone())
                .ok();
        }
        Err(e) => {
            let name = store
                .get_skill_by_id(skill_id)
                .ok()
                .flatten()
                .map(|s| s.name)
                .unwrap_or_default();
            draft = draft.skill(skill_id.to_string(), name).fail(e.to_string());
        }
    }
    store.log_audit(draft);
}

/// Whether `<skills_dir>/<target_name>` already exists on disk (including a
/// dangling symlink) or is recorded as a `central_path` in SQLite.
pub fn skill_target_name_exists(store: &SkillStore, target_name: &str) -> Result<bool, AppError> {
    if !skill_metadata::is_portable_dir_name(target_name) {
        return Err(AppError::invalid_input(format!(
            "Invalid skill name: '{target_name}'"
        )));
    }
    let candidate = central_repo::skills_dir().join(target_name);
    if std::fs::symlink_metadata(&candidate).is_ok() {
        return Ok(true);
    }
    let candidate_str = candidate.to_string_lossy().to_string();
    Ok(store
        .get_skill_by_central_path(&candidate_str)
        .map_err(AppError::db)?
        .is_some())
}

/// Reject batches whose own entries collide on the same canonical target name,
/// so a batch can never silently overwrite its own earlier item.
pub fn ensure_unique_batch_target_names(names: &[String]) -> Result<(), AppError> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut duplicates: Vec<String> = Vec::new();
    for name in names {
        let key = name.to_lowercase();
        if !seen.insert(key) && !duplicates.iter().any(|existing| existing.eq_ignore_ascii_case(name)) {
            duplicates.push(name.clone());
        }
    }
    if !duplicates.is_empty() {
        return Err(AppError::invalid_input(format!(
            "Duplicate target skill name(s) in the same batch: {}",
            duplicates.join(", ")
        )));
    }
    Ok(())
}

/// Validate a persistent archive temp directory created by [`prepare_local_install`].
pub fn validate_archive_temp_path(temp_dir: &str) -> Result<PathBuf, AppError> {
    let raw_path = PathBuf::from(temp_dir);
    if !raw_path.exists() {
        return Err(AppError::invalid_input(
            "Archive session expired, please try again",
        ));
    }
    let temp_path = raw_path
        .canonicalize()
        .map_err(|_| AppError::invalid_input("Invalid temp directory"))?;
    let expected_prefix = std::env::temp_dir()
        .canonicalize()
        .unwrap_or_else(|_| std::env::temp_dir());
    if temp_path.starts_with(&expected_prefix) {
        let dir_name_str = temp_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if dir_name_str.starts_with(installer::ARCHIVE_TEMP_PREFIX) {
            return Ok(temp_path);
        }
    }
    Err(AppError::invalid_input("Invalid temp directory"))
}

struct ArchiveTempCleanupGuard(Option<PathBuf>);

impl Drop for ArchiveTempCleanupGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            installer::cleanup_archive_temp(&path);
        }
    }
}

/// Stage `source_skill_dir` into a sibling temp directory inside the central
/// library, swap it into `destination`, update the DB record in place
/// (preserving `skill.id`, presets, tags, notes, and agent bindings), and
/// resync all copy-mode deployments. Caller must hold `RepoLock`.
pub fn overwrite_skill_dir_in_place_unlocked(
    store: &SkillStore,
    source_skill_dir: &Path,
    target_name: &str,
    destination: &Path,
    metadata: &InstallSourceMetadata,
    active_scenario_id: Option<&str>,
) -> Result<(String, installer::InstallResult, bool), AppError> {
    let destination = library_dir(&destination.to_string_lossy())?;
    let destination_str = destination.to_string_lossy().to_string();
    let existing_record = store
        .get_skill_by_central_path(&destination_str)
        .map_err(AppError::db)?;
    let existed_before =
        std::fs::symlink_metadata(&destination).is_ok() || existing_record.is_some();

    let staged_path = staged_path_for(&destination_str)?;
    let staged_result =
        installer::install_skill_dir_to_destination(source_skill_dir, target_name, &staged_path)
            .inspect_err(|_| {
                let _ = remove_path_if_exists(&staged_path);
            })
            .map_err(AppError::io)?;
    let staged_guard = StagedPathGuard::new(&staged_path, true);

    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let existing_targets = existing_record
        .as_ref()
        .and_then(|rec| store.get_targets_for_skill(&rec.id).ok())
        .unwrap_or_default();
    crate::core::file_watcher::mute_self_writes(&destination);
    for target in &existing_targets {
        if target.mode == "symlink" {
            crate::core::file_watcher::mute_self_writes(Path::new(&target.target_path));
        }
    }
    swap_skill_directory(&staged_path, &destination)?;
    staged_guard.release();
    crate::core::file_watcher::mute_self_writes(&destination);
    for target in &existing_targets {
        if target.mode == "symlink" {
            crate::core::file_watcher::mute_self_writes(Path::new(&target.target_path));
        }
    }

    let final_result = installer::InstallResult {
        name: target_name.to_string(),
        description: staged_result.description,
        central_path: destination,
        content_hash: staged_result.content_hash,
    };

    let skill_id =
        store_installed_skill_unlocked(store, &final_result, metadata, active_scenario_id)?;
    resync_copy_targets(store, &skill_id)?;
    Ok((skill_id, final_result, existed_before))
}

pub fn prepare_local_install_internal(
    store: &SkillStore,
    source_path: &str,
    name: Option<&str>,
) -> Result<LocalInstallPrepared, AppError> {
    let path = PathBuf::from(source_path);
    if !path.exists() {
        return Err(AppError::not_found("Selected path does not exist"));
    }

    let (temp_dir, skill_dir) = if path.is_dir() {
        (None, path)
    } else {
        let (temp_root, extracted_skill_dir) =
            installer::extract_archive_to_persistent_temp(&path).map_err(AppError::io)?;
        (Some(temp_root), extracted_skill_dir)
    };

    let check = (|| -> Result<LocalInstallPrepared, AppError> {
        let target_name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(custom) => skill_metadata::sanitize_skill_name(custom)
                .ok_or_else(|| AppError::invalid_input(format!("Invalid skill name: '{custom}'")))?,
            None => skill_metadata::infer_skill_name(&skill_dir),
        };
        let conflict = skill_target_name_exists(store, &target_name)?;
        Ok(LocalInstallPrepared {
            conflicts: if conflict {
                vec![target_name.clone()]
            } else {
                Vec::new()
            },
            target_name,
            temp_dir: temp_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        })
    })();

    if check.is_err() {
        if let Some(temp_root) = temp_dir {
            installer::cleanup_archive_temp(&temp_root);
        }
    }

    check
}

#[tauri::command]
pub async fn prepare_local_install(
    source_path: String,
    name: Option<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<LocalInstallPrepared, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        prepare_local_install_internal(&store, &source_path, name.as_deref())
    })
    .await?
}

pub fn cancel_local_install_preview_internal(temp_dir: &str) -> Result<(), AppError> {
    if let Ok(temp_path) = validate_archive_temp_path(temp_dir) {
        installer::cleanup_archive_temp(&temp_path);
    }
    Ok(())
}

#[tauri::command]
pub async fn cancel_local_install_preview(temp_dir: String) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || cancel_local_install_preview_internal(&temp_dir))
        .await?
}

pub fn install_local_internal(
    store: &SkillStore,
    source_path: &str,
    name: Option<&str>,
    conflict_mode: InstallConflictMode,
    prepared_temp_dir: Option<&str>,
) -> Result<InstallLocalResult, AppError> {
    let mut temp_guard = ArchiveTempCleanupGuard(None);
    let prepared_skill_dir = if let Some(temp_dir_str) = prepared_temp_dir {
        let validated_temp = validate_archive_temp_path(temp_dir_str)?;
        temp_guard.0 = Some(validated_temp.clone());
        Some(
            installer::find_skill_dir_in_extracted_archive(&validated_temp)
                .map_err(AppError::io)?,
        )
    } else {
        None
    };

    let outcome = (|| -> Result<(String, String, bool), AppError> {
        let path = PathBuf::from(source_path);
        let metadata = InstallSourceMetadata {
            source_type: "local".to_string(),
            source_ref: Some(source_path.to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            update_status: "local_only".to_string(),
        };
        let _lock =
            RepoLock::acquire_foreground("install local skill").map_err(AppError::db)?;

        match conflict_mode {
            InstallConflictMode::Overwrite => {
                // If no prepared_temp_dir was passed for an archive, extract into
                // a temp dir now and let temp_guard clean it up automatically.
                let source_dir = if let Some(dir) = prepared_skill_dir.as_ref() {
                    dir.clone()
                } else if path.is_dir() {
                    path.clone()
                } else {
                    let (temp_root, extracted_dir) =
                        installer::extract_archive_to_persistent_temp(&path)
                            .map_err(AppError::io)?;
                    temp_guard.0 = Some(temp_root);
                    extracted_dir
                };
                let target_name = match name.map(str::trim).filter(|n| !n.is_empty()) {
                    Some(custom) => skill_metadata::sanitize_skill_name(custom).ok_or_else(
                        || AppError::invalid_input(format!("Invalid skill name: '{custom}'")),
                    )?,
                    None => skill_metadata::infer_skill_name(&source_dir),
                };
                let destination = central_repo::skills_dir().join(&target_name);
                let (skill_id, result, overwritten) = overwrite_skill_dir_in_place_unlocked(
                    store,
                    &source_dir,
                    &target_name,
                    &destination,
                    &metadata,
                    None,
                )?;
                Ok((skill_id, result.name, overwritten))
            }
            InstallConflictMode::KeepExisting => {
                let effective_source = prepared_skill_dir.as_deref().unwrap_or(path.as_path());
                let result = installer::install_from_local(effective_source, name)
                    .map_err(AppError::io)?;
                let skill_name = result.name.clone();
                // Install only adds the skill to the central library; preset
                // membership is an explicit action (see issue #213).
                let skill_id = store_installed_skill_unlocked(store, &result, &metadata, None)?;
                Ok((skill_id, skill_name, false))
            }
        }
    })();

    let audit_outcome = outcome.as_ref().map(|(id, n, _)| (id.clone(), n.clone()));
    log_install_outcome(store, "local", audit_outcome.as_ref().map_err(|e| *e));
    outcome.map(|(skill_id, name, overwritten)| InstallLocalResult {
        skill_id,
        name,
        overwritten,
    })
}

#[tauri::command]
pub async fn install_local(
    source_path: String,
    name: Option<String>,
    conflict_mode: Option<InstallConflictMode>,
    prepared_temp_dir: Option<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<InstallLocalResult, AppError> {
    let store = store.inner().clone();
    let mode = conflict_mode.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        install_local_internal(
            &store,
            &source_path,
            name.as_deref(),
            mode,
            prepared_temp_dir.as_deref(),
        )
    })
    .await?
}

/// Install a skill a website publishes itself (skills.sh `/site/<domain>/<skill>`).
/// It is a snapshot: there is no repository to check for updates against.
fn install_site_skill(
    store: &SkillStore,
    site_url: &str,
    name: Option<&str>,
    proxy_url: Option<&str>,
    emit_progress: &dyn Fn(&str),
    cancel: &AtomicBool,
    conflict_mode: InstallConflictMode,
) -> Result<(String, String, bool), AppError> {
    emit_progress("cloning");
    let downloaded =
        well_known::download_site_skill(site_url, proxy_url).map_err(AppError::network)?;
    let result = (|| -> Result<(String, String, bool), AppError> {
        emit_progress("installing");
        let _lock = RepoLock::acquire_foreground("install website skill").map_err(AppError::db)?;
        // Checked once the lock is held, right before anything is written: the
        // download is not interruptible and the lock can take a while, and a
        // cancel during either must still leave the library untouched.
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AppError::cancelled("Installation cancelled by user"));
        }
        let (skill_id, result, overwritten) = install_site_skill_dir_with_mode(
            store,
            site_url,
            &downloaded.skill_dir,
            name,
            &downloaded.resolved_url,
            downloaded.revision.clone(),
            None,
            conflict_mode,
        )?;
        Ok((skill_id, result.name, overwritten))
    })();
    well_known::cleanup_temp(&downloaded.temp_dir);
    result
}

/// Put a downloaded website skill into the library; the caller holds the repo
/// lock. Every entry point records the canonical skills.sh URL, so reinstalling
/// from the market, a pasted link or the CLI lands on the same record and
/// directory instead of adding a `-2` copy.
pub fn install_site_skill_dir(
    store: &SkillStore,
    site_url: &str,
    skill_dir: &Path,
    name: Option<&str>,
    resolved_url: &str,
    revision: Option<String>,
    active_scenario_id: Option<&str>,
) -> Result<(String, installer::InstallResult), AppError> {
    install_site_skill_dir_with_mode(
        store,
        site_url,
        skill_dir,
        name,
        resolved_url,
        revision,
        active_scenario_id,
        InstallConflictMode::KeepExisting,
    )
    .map(|(id, result, _)| (id, result))
}

#[allow(clippy::too_many_arguments)]
pub fn install_site_skill_dir_with_mode(
    store: &SkillStore,
    site_url: &str,
    skill_dir: &Path,
    name: Option<&str>,
    resolved_url: &str,
    revision: Option<String>,
    active_scenario_id: Option<&str>,
    conflict_mode: InstallConflictMode,
) -> Result<(String, installer::InstallResult, bool), AppError> {
    let site = well_known::parse_site_ref(site_url)
        .map_err(|error| AppError::invalid_input(error.to_string()))?;
    let source_ref = site.canonical_url();
    let base_name = match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(custom) => skill_metadata::sanitize_skill_name(custom)
            .ok_or_else(|| AppError::invalid_input(format!("Invalid skill name: '{custom}'")))?,
        None => site.skill_name,
    };
    let metadata = InstallSourceMetadata {
        source_type: "well-known".to_string(),
        source_ref: Some(source_ref.clone()),
        source_ref_resolved: Some(resolved_url.to_string()),
        source_subpath: None,
        source_branch: None,
        source_revision: revision.clone(),
        remote_revision: revision,
        update_status: "local_only".to_string(),
    };
    if conflict_mode == InstallConflictMode::Overwrite {
        let (target_name, destination) = if let Some(existing) = store
            .get_skill_by_source_ref("well-known", &source_ref)
            .map_err(AppError::db)?
        {
            (existing.name, library_dir(&existing.central_path)?)
        } else {
            if !skill_metadata::is_portable_dir_name(&base_name) {
                return Err(AppError::invalid_input(format!(
                    "Invalid skill name: '{base_name}'"
                )));
            }
            (base_name.clone(), central_repo::skills_dir().join(&base_name))
        };
        return overwrite_skill_dir_in_place_unlocked(
            store,
            skill_dir,
            &target_name,
            &destination,
            &metadata,
            active_scenario_id,
        );
    }

    let (install_name, destination) =
        resolve_install_target(store, "well-known", &source_ref, &base_name)?;
    let result = installer::install_skill_dir_to_destination(skill_dir, &install_name, &destination)
        .map_err(AppError::io)?;
    let skill_id = store_installed_skill_unlocked(store, &result, &metadata, active_scenario_id)?;
    Ok((skill_id, result, false))
}

#[tauri::command]
pub async fn install_git(
    repo_url: String,
    name: Option<String>,
    store: State<'_, Arc<SkillStore>>,
    cancel_registry: State<'_, Arc<InstallCancelRegistry>>,
    app_handle: tauri::AppHandle,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    let registry = cancel_registry.inner().clone();
    let cancel_key = repo_url.clone();
    let cancel = registry.register(&cancel_key);
    let _cancel_guard = CancelRegistrationGuard::new(registry.clone(), cancel_key);

    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let emit_progress = |phase: &str| {
            app_handle
                .emit(
                    "install-progress",
                    serde_json::json!({
                        "skill_id": repo_url,
                        "phase": phase,
                    }),
                )
                .ok();
        };

        if well_known::is_site_ref(&repo_url) {
            let outcome = install_site_skill(
                &store,
                &repo_url,
                name.as_deref(),
                proxy_url.as_deref(),
                &emit_progress,
                &cancel,
                InstallConflictMode::KeepExisting,
            )
            .map(|(id, n, _)| (id, n));
            log_install_outcome(&store, "well-known", outcome.as_ref());
            outcome?;
            emit_progress("done");
            return Ok(());
        }

        let outcome = (|| -> Result<(String, String), AppError> {
            git_fetcher::validate_git_url(&repo_url).map_err(AppError::git)?;
            emit_progress("cloning");
            let parsed = git_fetcher::parse_git_source_resolved(&repo_url, proxy_url.as_deref());
            let app_for_progress = app_handle.clone();
            let url_for_progress = repo_url.clone();
            let progress_cb: git_fetcher::ProgressCallback = Box::new(move |msg: &str| {
                app_for_progress
                    .emit(
                        "install-progress",
                        serde_json::json!({
                            "skill_id": url_for_progress,
                            "phase": "cloning",
                            "detail": msg,
                        }),
                    )
                    .ok();
            });
            let temp_dir = git_fetcher::clone_repo_ref_scoped(
                &parsed.clone_url,
                parsed.branch.as_deref(),
                parsed.subpath.as_deref(),
                Some(&cancel),
                proxy_url.as_deref(),
                Some(progress_cb),
            )
            .map_err(AppError::classify_git_error)?;

            emit_progress("installing");
            let install_result = (|| -> Result<(String, String), AppError> {
                let _lock =
                    RepoLock::acquire_foreground("install git skill").map_err(AppError::db)?;
                let skill_dir = resolve_skill_dir(&temp_dir, parsed.subpath.as_deref(), None)?;
                let revision = git_fetcher::get_head_revision(&temp_dir).map_err(AppError::git)?;
                let result = installer::install_from_git_dir(&skill_dir, name.as_deref())
                    .map_err(AppError::io)?;
                let metadata = InstallSourceMetadata {
                    source_type: "git".to_string(),
                    source_ref: Some(parsed.original_url.clone()),
                    source_ref_resolved: Some(parsed.clone_url.clone()),
                    source_subpath: git_fetcher::relative_subpath(&temp_dir, &skill_dir),
                    source_branch: parsed.branch.clone(),
                    source_revision: Some(revision.clone()),
                    remote_revision: Some(revision),
                    update_status: "up_to_date".to_string(),
                };
                let skill_name = result.name.clone();
                let skill_id = store_installed_skill_unlocked(&store, &result, &metadata, None)?;
                Ok((skill_id, skill_name))
            })();

            git_fetcher::cleanup_temp(&temp_dir);
            install_result
        })();

        log_install_outcome(&store, "git", outcome.as_ref());
        outcome?;

        emit_progress("done");
        Ok(())
    })
    .await?
}

pub fn check_skillssh_install_conflicts_internal(
    store: &SkillStore,
    source: &str,
    skill_id: &str,
) -> Result<Vec<String>, AppError> {
    if !source.contains('/') {
        let site_url = format!("https://skills.sh/site/{source}/{skill_id}");
        let site = well_known::parse_site_ref(&site_url)
            .map_err(|error| AppError::invalid_input(error.to_string()))?;
        let source_ref = site.canonical_url();
        if let Some(existing) = store
            .get_skill_by_source_ref("well-known", &source_ref)
            .map_err(AppError::db)?
        {
            return Ok(vec![existing.name]);
        }
        if skill_target_name_exists(store, &site.skill_name)? {
            return Ok(vec![site.skill_name]);
        }
        return Ok(Vec::new());
    }

    if skill_id.trim().is_empty() || !skill_metadata::is_portable_dir_name(skill_id) {
        return Err(AppError::invalid_input(format!(
            "Invalid skill id: '{skill_id}'"
        )));
    }
    let source_ref = format!("{source}/{skill_id}");
    if let Some(existing) = store
        .get_skill_by_source_ref("skillssh", &source_ref)
        .map_err(AppError::db)?
    {
        return Ok(vec![existing.name]);
    }
    if skill_target_name_exists(store, skill_id)? {
        return Ok(vec![skill_id.to_string()]);
    }
    Ok(Vec::new())
}

#[tauri::command]
pub async fn check_skillssh_install_conflicts(
    source: String,
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        check_skillssh_install_conflicts_internal(&store, &source, &skill_id)
    })
    .await?
}

/// Apply a cloned skills.sh repository checkout to the central library; caller
/// owns the checkout directory. Factored out so tests can exercise market
/// overwrite and keep-existing semantics against local fixtures.
pub fn install_skillssh_from_checkout(
    store: &SkillStore,
    source: &str,
    skill_id: &str,
    repo_url: &str,
    temp_dir: &Path,
    conflict_mode: InstallConflictMode,
) -> Result<(String, String, InstallBatchOutcome), AppError> {
    let _lock = RepoLock::acquire_foreground("install skillssh skill").map_err(AppError::db)?;
    let source_ref = format!("{source}/{skill_id}");
    if conflict_mode == InstallConflictMode::KeepExisting {
        if let Some(existing) = store
            .get_skill_by_source_ref("skillssh", &source_ref)
            .map_err(AppError::db)?
        {
            return Ok((
                existing.id,
                existing.name,
                InstallBatchOutcome {
                    installed: 0,
                    overwritten: 0,
                    skipped: 1,
                },
            ));
        }
    }

    let skill_dir = resolve_skill_dir(temp_dir, None, Some(skill_id))?;
    let revision = git_fetcher::get_head_revision(temp_dir).map_err(AppError::git)?;
    let metadata = InstallSourceMetadata {
        source_type: "skillssh".to_string(),
        source_ref: Some(source_ref.clone()),
        source_ref_resolved: Some(repo_url.to_string()),
        source_subpath: git_fetcher::relative_subpath(temp_dir, &skill_dir),
        source_branch: None,
        source_revision: Some(revision.clone()),
        remote_revision: Some(revision),
        update_status: "up_to_date".to_string(),
    };

    if conflict_mode == InstallConflictMode::Overwrite {
        let (target_name, destination) = if let Some(existing) = store
            .get_skill_by_source_ref("skillssh", &source_ref)
            .map_err(AppError::db)?
        {
            (existing.name, library_dir(&existing.central_path)?)
        } else {
            if !skill_metadata::is_portable_dir_name(skill_id) {
                return Err(AppError::invalid_input(format!(
                    "Invalid skill id: '{skill_id}'"
                )));
            }
            (skill_id.to_string(), central_repo::skills_dir().join(skill_id))
        };
        let (new_id, result, overwritten) = overwrite_skill_dir_in_place_unlocked(
            store,
            &skill_dir,
            &target_name,
            &destination,
            &metadata,
            None,
        )?;
        let outcome = if overwritten {
            InstallBatchOutcome {
                installed: 0,
                overwritten: 1,
                skipped: 0,
            }
        } else {
            InstallBatchOutcome {
                installed: 1,
                overwritten: 0,
                skipped: 0,
            }
        };
        return Ok((new_id, result.name, outcome));
    }

    let (install_name, destination) =
        resolve_skillssh_install_target(store, &source_ref, skill_id)?;
    let result = installer::install_skill_dir_to_destination(&skill_dir, &install_name, &destination)
        .map_err(AppError::io)?;
    let skill_name = result.name.clone();
    let new_id = store_installed_skill_unlocked(store, &result, &metadata, None)?;
    Ok((
        new_id,
        skill_name,
        InstallBatchOutcome {
            installed: 1,
            overwritten: 0,
            skipped: 0,
        },
    ))
}

#[tauri::command]
pub async fn install_from_skillssh(
    source: String,
    skill_id: String,
    conflict_mode: Option<InstallConflictMode>,
    store: State<'_, Arc<SkillStore>>,
    cancel_registry: State<'_, Arc<InstallCancelRegistry>>,
    app_handle: tauri::AppHandle,
) -> Result<InstallBatchOutcome, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    let registry = cancel_registry.inner().clone();
    let cancel_key_owned = format!("{}/{}", source, skill_id);
    let cancel = registry.register(&cancel_key_owned);
    let _cancel_guard = CancelRegistrationGuard::new(registry.clone(), cancel_key_owned);
    let mode = conflict_mode.unwrap_or_default();

    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let skill_key = format!("{}/{}", source, skill_id);
        let emit_progress = |phase: &str| {
            app_handle
                .emit(
                    "install-progress",
                    serde_json::json!({
                        "skill_id": skill_key,
                        "phase": phase,
                    }),
                )
                .ok();
        };

        // skills.sh also lists skills that websites publish themselves; their
        // source is the site's domain, not a GitHub `owner/repo`.
        if !source.contains('/') {
            let site_url = format!("https://skills.sh/site/{source}/{skill_id}");
            if mode == InstallConflictMode::KeepExisting {
                if let Ok(site) = well_known::parse_site_ref(&site_url) {
                    if store
                        .get_skill_by_source_ref("well-known", &site.canonical_url())
                        .map_err(AppError::db)?
                        .is_some()
                    {
                        emit_progress("done");
                        return Ok(InstallBatchOutcome {
                            installed: 0,
                            overwritten: 0,
                            skipped: 1,
                        });
                    }
                }
            }
            let outcome = install_site_skill(
                &store,
                &site_url,
                None,
                proxy_url.as_deref(),
                &emit_progress,
                &cancel,
                mode,
            );
            let audit = outcome.as_ref().map(|(id, n, _)| (id.clone(), n.clone()));
            log_install_outcome(&store, "well-known", audit.as_ref().map_err(|e| *e));
            let (_, _, overwritten) = outcome?;
            emit_progress("done");
            return Ok(InstallBatchOutcome {
                installed: usize::from(!overwritten),
                overwritten: usize::from(overwritten),
                skipped: 0,
            });
        }

        // Same-source reinstall with KeepExisting skips network & disk writes.
        let source_ref = format!("{source}/{skill_id}");
        if mode == InstallConflictMode::KeepExisting
            && store
                .get_skill_by_source_ref("skillssh", &source_ref)
                .map_err(AppError::db)?
                .is_some()
        {
            emit_progress("done");
            return Ok(InstallBatchOutcome {
                installed: 0,
                overwritten: 0,
                skipped: 1,
            });
        }

        let outcome = (|| -> Result<(String, String, InstallBatchOutcome), AppError> {
            emit_progress("cloning");
            let repo_url = format!("https://github.com/{}.git", source);
            let app_for_progress = app_handle.clone();
            let skill_key_for_progress = skill_key.clone();
            let progress_cb: git_fetcher::ProgressCallback = Box::new(move |msg: &str| {
                app_for_progress
                    .emit(
                        "install-progress",
                        serde_json::json!({
                            "skill_id": skill_key_for_progress,
                            "phase": "cloning",
                            "detail": msg,
                        }),
                    )
                    .ok();
            });
            let temp_dir = git_fetcher::clone_repo_ref_with_progress(
                &repo_url,
                None,
                Some(&cancel),
                proxy_url.as_deref(),
                Some(progress_cb),
            )
            .map_err(AppError::classify_git_error)?;

            emit_progress("installing");
            let install_result = install_skillssh_from_checkout(
                &store,
                &source,
                &skill_id,
                &repo_url,
                &temp_dir,
                mode,
            );

            git_fetcher::cleanup_temp(&temp_dir);
            install_result
        })();

        let audit = outcome.as_ref().map(|(id, n, _)| (id.clone(), n.clone()));
        log_install_outcome(&store, "skillssh", audit.as_ref().map_err(|e| *e));
        let (_, _, batch_outcome) = outcome?;

        emit_progress("done");
        Ok(batch_outcome)
    })
    .await?
}

/// Clone a git repo and return a preview list of skills found, without installing.
/// The caller must follow up with `confirm_git_install` using the returned `temp_dir`.
#[tauri::command]
pub async fn preview_git_install(
    repo_url: String,
    store: State<'_, Arc<SkillStore>>,
    cancel_registry: State<'_, Arc<InstallCancelRegistry>>,
    app_handle: tauri::AppHandle,
) -> Result<GitPreviewResult, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.get_setting("proxy_url").ok().flatten();
    let registry = cancel_registry.inner().clone();
    let cancel_key = repo_url.clone();
    let cancel = registry.register(&cancel_key);
    let _cancel_guard = CancelRegistrationGuard::new(registry.clone(), cancel_key);

    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        if well_known::is_site_ref(&repo_url) {
            app_handle
                .emit(
                    "install-progress",
                    serde_json::json!({
                        "skill_id": repo_url,
                        "phase": "cloning",
                    }),
                )
                .ok();
            let downloaded = well_known::download_site_skill(&repo_url, proxy_url.as_deref())
                .map_err(AppError::network)?;
            let result = (|| -> Result<GitPreviewResult, AppError> {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(AppError::cancelled("Installation cancelled by user"));
                }
                let dirs = collect_git_skill_dirs(&downloaded.skill_dir);
                if dirs.is_empty() {
                    return Err(AppError::not_found("Downloaded source contains no skills"));
                }
                let skills = dirs
                    .iter()
                    .map(|dir| {
                        let meta = skill_metadata::parse_skill_md(dir);
                        let rel_path = skill_rel_key(&downloaded.skill_dir, dir);
                        let basename = dir
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| rel_path.clone());
                        let name = meta
                            .name
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(basename);
                        GitSkillPreview {
                            rel_path,
                            name,
                            description: meta.description,
                        }
                    })
                    .collect();
                Ok(GitPreviewResult {
                    temp_dir: downloaded.temp_dir.to_string_lossy().to_string(),
                    skills,
                })
            })();
            if result.is_err() {
                well_known::cleanup_temp(&downloaded.temp_dir);
            }
            return result;
        }
        app_handle
            .emit(
                "install-progress",
                serde_json::json!({
                    "skill_id": repo_url,
                    "phase": "cloning",
                }),
            )
            .ok();

        let parsed = git_fetcher::parse_git_source_resolved(&repo_url, proxy_url.as_deref());
        let app_for_progress = app_handle.clone();
        let url_for_progress = repo_url.clone();
        let progress_cb: git_fetcher::ProgressCallback = Box::new(move |msg: &str| {
            app_for_progress
                .emit(
                    "install-progress",
                    serde_json::json!({
                        "skill_id": url_for_progress,
                        "phase": "cloning",
                        "detail": msg,
                    }),
                )
                .ok();
        });
        let temp_dir = git_fetcher::clone_repo_ref_scoped(
            &parsed.clone_url,
            parsed.branch.as_deref(),
            parsed.subpath.as_deref(),
            Some(&cancel),
            proxy_url.as_deref(),
            Some(progress_cb),
        )
        .map_err(AppError::classify_git_error)?;

        let build_preview = || -> Result<GitPreviewResult, AppError> {
            let skill_dir = resolve_skill_dir(&temp_dir, parsed.subpath.as_deref(), None)?;
            let dirs = collect_git_skill_dirs(&skill_dir);

            let skills: Vec<GitSkillPreview> = dirs
                .iter()
                .map(|dir| {
                    let meta = skill_metadata::parse_skill_md(dir);
                    let rel_path = skill_rel_key(&skill_dir, dir);
                    let basename = dir
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| rel_path.clone());
                    let name = meta
                        .name
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| basename.clone());
                    GitSkillPreview {
                        rel_path,
                        name,
                        description: meta.description,
                    }
                })
                .collect();

            Ok(GitPreviewResult {
                temp_dir: temp_dir.to_string_lossy().to_string(),
                skills,
            })
        };

        build_preview().inspect_err(|_e| {
            git_fetcher::cleanup_temp(&temp_dir);
        })
    })
    .await?
}

/// Preflight the final checked + renamed Git/website preview items without
/// mutating disk, DB, or deleting `temp_dir`.
pub fn check_git_install_conflicts_internal(
    store: &SkillStore,
    repo_url: &str,
    temp_dir: &str,
    items: &[SkillInstallItem],
) -> Result<Vec<String>, AppError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let temp_path = validate_clone_temp_path(temp_dir)?;
    if well_known::is_site_ref(repo_url) {
        let site = well_known::parse_site_ref(repo_url)
            .map_err(|error| AppError::invalid_input(error.to_string()))?;
        let source_ref = site.canonical_url();
        let skill_dir = well_known::skill_dir_from_temp(&temp_path)
            .map_err(|error| AppError::invalid_input(error.to_string()))?;
        let all_dirs = collect_git_skill_dirs(&skill_dir);
        let mut target_names = Vec::new();
        let mut conflicts = Vec::new();
        for dir in &all_dirs {
            let rel_key = skill_rel_key(&skill_dir, dir);
            let Some(item) = items.iter().find(|item| item.rel_path == rel_key) else {
                continue;
            };
            let target_name = match item.name.trim() {
                "" => site.skill_name.clone(),
                custom => skill_metadata::sanitize_skill_name(custom).ok_or_else(|| {
                    AppError::invalid_input(format!("Invalid skill name: '{custom}'"))
                })?,
            };
            target_names.push(target_name.clone());
            if let Some(existing) = store
                .get_skill_by_source_ref("well-known", &source_ref)
                .map_err(AppError::db)?
            {
                if !conflicts.contains(&existing.name) {
                    conflicts.push(existing.name);
                }
            } else if skill_target_name_exists(store, &target_name)?
                && !conflicts.contains(&target_name)
            {
                conflicts.push(target_name);
            }
        }
        ensure_unique_batch_target_names(&target_names)?;
        return Ok(conflicts);
    }

    let proxy_url = store.proxy_url();
    let parsed = git_fetcher::parse_git_source_resolved(repo_url, proxy_url.as_deref());
    let skill_dir = resolve_skill_dir(&temp_path, parsed.subpath.as_deref(), None)?;
    let all_dirs = collect_git_skill_dirs(&skill_dir);
    let mut target_names = Vec::new();
    let mut conflicts = Vec::new();
    for dir in &all_dirs {
        let rel_key = skill_rel_key(&skill_dir, dir);
        let Some(item) = items.iter().find(|i| i.rel_path == rel_key) else {
            continue;
        };
        let target_name = match item.name.trim() {
            "" => skill_metadata::infer_skill_name(dir),
            custom => skill_metadata::sanitize_skill_name(custom)
                .ok_or_else(|| AppError::invalid_input(format!("Invalid skill name: '{custom}'")))?,
        };
        target_names.push(target_name.clone());
        if skill_target_name_exists(store, &target_name)? && !conflicts.contains(&target_name) {
            conflicts.push(target_name);
        }
    }
    ensure_unique_batch_target_names(&target_names)?;
    Ok(conflicts)
}

#[tauri::command]
pub async fn check_git_install_conflicts(
    repo_url: String,
    temp_dir: String,
    items: Vec<SkillInstallItem>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        check_git_install_conflicts_internal(&store, &repo_url, &temp_dir, &items)
    })
    .await?
}

pub fn confirm_git_install_internal(
    store: &SkillStore,
    repo_url: &str,
    temp_dir: &str,
    items: &[SkillInstallItem],
    conflict_mode: InstallConflictMode,
) -> Result<InstallBatchOutcome, AppError> {
    if well_known::is_site_ref(repo_url) {
        let temp_path = validate_clone_temp_path(temp_dir)?;
        let result: Result<InstallBatchOutcome, AppError> = (|| {
            if items.is_empty() {
                return Ok(InstallBatchOutcome::default());
            }
            let site = well_known::parse_site_ref(repo_url)
                .map_err(|error| AppError::invalid_input(error.to_string()))?;
            let source_ref = site.canonical_url();
            let skill_dir = well_known::skill_dir_from_temp(&temp_path)
                .map_err(|error| AppError::invalid_input(error.to_string()))?;
            let all_dirs = collect_git_skill_dirs(&skill_dir);
            let mut planned: Vec<(&PathBuf, String)> = Vec::new();
            for dir in &all_dirs {
                let rel_key = skill_rel_key(&skill_dir, dir);
                let Some(item) = items.iter().find(|item| item.rel_path == rel_key) else {
                    continue;
                };
                let target_name = match item.name.trim() {
                    "" => site.skill_name.clone(),
                    custom => skill_metadata::sanitize_skill_name(custom).ok_or_else(|| {
                        AppError::invalid_input(format!("Invalid skill name: '{custom}'"))
                    })?,
                };
                planned.push((dir, target_name));
            }
            let planned_names: Vec<String> = planned.iter().map(|(_, n)| n.clone()).collect();
            ensure_unique_batch_target_names(&planned_names)?;

            let _lock = RepoLock::acquire_foreground("confirm website skill install")
                .map_err(AppError::db)?;
            let mut outcome = InstallBatchOutcome::default();
            for (dir, target_name) in planned {
                if conflict_mode == InstallConflictMode::KeepExisting
                    && store
                        .get_skill_by_source_ref("well-known", &source_ref)
                        .map_err(AppError::db)?
                        .is_some()
                {
                    outcome.skipped += 1;
                    continue;
                }
                let (_, _, overwritten) = install_site_skill_dir_with_mode(
                    store,
                    repo_url,
                    dir,
                    Some(target_name.as_str()),
                    repo_url,
                    None,
                    None,
                    conflict_mode,
                )?;
                if overwritten {
                    outcome.overwritten += 1;
                } else {
                    outcome.installed += 1;
                }
            }
            Ok(outcome)
        })();
        well_known::cleanup_temp(&temp_path);
        return result;
    }

    let temp_path = validate_clone_temp_path(temp_dir)?;
    let proxy_url = store.proxy_url();

    let result: Result<InstallBatchOutcome, AppError> = (|| {
        if items.is_empty() {
            return Ok(InstallBatchOutcome::default());
        }

        let parsed = git_fetcher::parse_git_source_resolved(repo_url, proxy_url.as_deref());
        let skill_dir = resolve_skill_dir(&temp_path, parsed.subpath.as_deref(), None)?;
        let all_dirs = collect_git_skill_dirs(&skill_dir);
        let revision = git_fetcher::get_head_revision(&temp_path).map_err(AppError::git)?;

        let mut planned: Vec<(&PathBuf, Option<&str>, String)> = Vec::new();
        for dir in &all_dirs {
            let rel_key = skill_rel_key(&skill_dir, dir);
            let Some(item) = items.iter().find(|i| i.rel_path == rel_key) else {
                continue;
            };
            let custom_name = item.name.trim();
            let install_name = (!custom_name.is_empty()).then_some(custom_name);
            let target_name = match install_name {
                Some(custom) => skill_metadata::sanitize_skill_name(custom).ok_or_else(|| {
                    AppError::invalid_input(format!("Invalid skill name: '{custom}'"))
                })?,
                None => skill_metadata::infer_skill_name(dir),
            };
            planned.push((dir, install_name, target_name));
        }
        let planned_names: Vec<String> = planned.iter().map(|(_, _, n)| n.clone()).collect();
        ensure_unique_batch_target_names(&planned_names)?;

        let _lock =
            RepoLock::acquire_foreground("confirm git install").map_err(AppError::db)?;

        let mut outcome = InstallBatchOutcome::default();
        for (dir, install_name, target_name) in planned {
            let subpath = git_fetcher::relative_subpath(&temp_path, dir);
            let metadata = InstallSourceMetadata {
                source_type: "git".to_string(),
                source_ref: Some(repo_url.to_string()),
                source_ref_resolved: Some(parsed.clone_url.clone()),
                source_subpath: subpath,
                source_branch: parsed.branch.clone(),
                source_revision: Some(revision.clone()),
                remote_revision: Some(revision.clone()),
                update_status: "up_to_date".to_string(),
            };
            match conflict_mode {
                InstallConflictMode::Overwrite => {
                    let destination = central_repo::skills_dir().join(&target_name);
                    let (_, _, overwritten) = overwrite_skill_dir_in_place_unlocked(
                        store,
                        dir,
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
                }
                InstallConflictMode::KeepExisting => {
                    let result = installer::install_from_git_dir(dir, install_name)
                        .map_err(AppError::io)?;
                    store_installed_skill_unlocked(store, &result, &metadata, None)?;
                    outcome.installed += 1;
                }
            }
        }
        Ok(outcome)
    })();

    // Always clean up temp directory, regardless of success or failure.
    git_fetcher::cleanup_temp(&temp_path);
    result
}

/// Install selected skills from a previously cloned temp directory.
#[tauri::command]
pub async fn confirm_git_install(
    repo_url: String,
    temp_dir: String,
    items: Vec<SkillInstallItem>,
    conflict_mode: Option<InstallConflictMode>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<InstallBatchOutcome, AppError> {
    let store = store.inner().clone();
    let mode = conflict_mode.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        confirm_git_install_internal(&store, &repo_url, &temp_dir, &items, mode)
    })
    .await?
}

/// Clean up temp directory from a cancelled preview session.
#[tauri::command]
pub async fn cancel_git_preview(temp_dir: String) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(temp_path) = validate_clone_temp_path(&temp_dir) {
            git_fetcher::cleanup_temp(&temp_path);
        }
        Ok(())
    })
    .await?
}

#[tauri::command]
pub async fn check_skill_update(
    skill_id: String,
    force: Option<bool>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<ManagedSkillDto, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let force = force.unwrap_or(false);
        // Resolve first, take the lock second. Holding it across `ls-remote`
        // meant one check of a slow remote could occupy the repository for the
        // whole round-trip and fail every concurrent operation (#315).
        let prefetched = prefetch_skill_remote(&store, &skill_id, force, proxy_url.as_deref());
        let _lock = RepoLock::acquire_foreground("check skill update").map_err(AppError::db)?;
        check_skill_update_internal_with_remote(&store, &skill_id, force, prefetched)
    })
    .await?
}

#[tauri::command]
pub async fn check_all_skill_updates(
    force: Option<bool>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let force_check = force.unwrap_or(false);
        let skills = store.get_all_skills().map_err(AppError::db)?;

        // ── Phase A: resolve every distinct remote once, concurrently ──
        // Collect the git-backed skills that still need a network check keyed by
        // (clone_url, branch). Skills installed from subdirectories of the same
        // monorepo collapse to a single `ls-remote`, and each remote is queried
        // off the central-repo lock so a slow remote (e.g. vercel/ai's ref
        // advertisement runs ~30s) never starves a concurrent check into a 20s
        // lock-timeout "busy" failure — the reason "检查全部" both crawled and
        // popped failures. Each remote also carries its subpath skills' installed
        // directories, so the monorepo siblings share one subtree fetch (#561).
        let mut remotes: HashMap<RemoteKey, HashSet<(String, String)>> = HashMap::new();
        for skill in &skills {
            if !matches!(skill.source_type.as_str(), "git" | "skillssh") {
                continue;
            }
            match should_skip_update_check(&store, skill, force_check) {
                Ok(true) => continue,
                Ok(false) => {}
                // A transient skip-decision error (e.g. a settings read) must not
                // abort the whole batch: fall through so Phase B still checks this
                // skill and collects any real failure per-skill, as before.
                Err(err) => log::warn!(
                    "check all: skip-decision for {} failed, checking anyway: {}",
                    skill.id,
                    err.message
                ),
            }
            if let Ok(source) = git_source_from_skill(skill) {
                let installed = installed_subtree(skill, &source);
                remotes
                    .entry(RemoteKey::from(source))
                    .or_default()
                    .extend(installed);
            }
        }
        let remote_revisions = if remotes.is_empty() {
            HashMap::new()
        } else {
            resolve_remotes_concurrent(remotes, proxy_url.clone())
        };

        // ── Phase B: apply the resolved revisions + local-source checks ──
        // Phase A already did every network read, so this loop only computes and
        // writes each skill's status columns. Re-take the central-repo lock per
        // skill around that write — the same guard the pre-concurrent code used so
        // a concurrent manual install/update can't race the `update_status` write
        // — but now the lock is never held across a slow `ls-remote`, because the
        // network happened off the lock in Phase A, and the apply step itself
        // can't reach the network. A skill whose source moved (or whose TTL
        // expired) between the two phases has no usable prefetch and is simply
        // left for the next round. Lock contention is still reported per skill
        // so the caller knows the check didn't complete for it.
        let mut failed = Vec::new();
        for skill in &skills {
            let prefetched = if matches!(skill.source_type.as_str(), "git" | "skillssh") {
                git_source_from_skill(skill)
                    .ok()
                    .and_then(|source| remote_revisions.get(&RemoteKey::from(source)).cloned())
            } else {
                None
            };
            let _lock = match RepoLock::acquire("check skill update") {
                Ok(lock) => lock,
                Err(err) => {
                    failed.push(format!("{}: {}", skill.id, err));
                    continue;
                }
            };
            if let Err(err) =
                check_skill_update_internal_with_remote(&store, &skill.id, force_check, prefetched)
            {
                // Surface the real per-skill reason so a batch that "just fails"
                // is diagnosable from the logs, not only the aggregated toast.
                log::warn!("check all: {} failed: {}", skill.id, err.message);
                failed.push(format!("{}: {}", skill.id, err));
            }
        }

        if failed.is_empty() {
            Ok(())
        } else {
            Err(AppError::internal(format!(
                "Failed to check {} skill(s): {}",
                failed.len(),
                failed.join("; ")
            )))
        }
    })
    .await?
}

/// A distinct remote to resolve once during a batch check. Several skills can
/// share one — e.g. many skills installed from subdirectories of a single
/// monorepo — so keying by (clone_url, branch) collapses the redundant network
/// queries the per-skill loop used to make.
#[derive(Clone, PartialEq, Eq, Hash)]
struct RemoteKey {
    clone_url: String,
    branch: Option<String>,
}

impl From<GitSkillSource> for RemoteKey {
    fn from(source: GitSkillSource) -> Self {
        RemoteKey {
            clone_url: source.clone_url,
            branch: source.branch,
        }
    }
}

impl RemoteKey {
    /// Whether `source` still points at this remote. Subpath is deliberately
    /// ignored: two subdirectories of one repo share a head revision.
    fn matches(&self, source: &GitSkillSource) -> bool {
        self.clone_url == source.clone_url && self.branch == source.branch
    }
}

/// A remote revision resolved off the central-repo lock, tagged with the remote
/// it was resolved for. The tag is what makes it safe to apply later: a
/// reinstall keeps a skill's row and repoints its source
/// (`update_skill_after_reinstall`), so the applying side re-derives the key
/// from the freshly read record and drops a prefetch that no longer matches.
#[derive(Clone)]
pub struct PrefetchedRemote {
    key: RemoteKey,
    result: Result<String, String>,
    /// The `(source_revision, subpath)` pairs whose directory is the same tree
    /// at the resolved revision — see [`git_fetcher::unchanged_subtrees`].
    unchanged: HashSet<(String, String)>,
    /// Why those directories could not be compared. A resolved head alone
    /// does not establish whether an installed subtree changed.
    comparison_error: Option<String>,
}

/// The directory a subpath skill was installed from, as `(revision, subpath)`.
/// `None` for a skill installed from the repository root, which keeps comparing
/// the whole repository's head.
fn installed_subtree(skill: &SkillRecord, source: &GitSkillSource) -> Option<(String, String)> {
    let subpath = source.subpath.as_deref().filter(|s| !s.is_empty())?;
    Some((skill.source_revision.clone()?, subpath.to_string()))
}

/// Resolve `key`'s head, then which of `installed` it leaves unchanged.
fn resolve_remote(
    key: RemoteKey,
    installed: &HashSet<(String, String)>,
    proxy_url: Option<&str>,
) -> PrefetchedRemote {
    let resolve = || {
        git_fetcher::resolve_remote_revision(&key.clone_url, key.branch.as_deref(), proxy_url)
            .map_err(|err| err.to_string())
    };
    let result = resolve();
    let (unchanged, comparison_error) = match &result {
        Ok(head) => {
            match git_fetcher::unchanged_subtrees(&key.clone_url, head, installed, proxy_url) {
                Ok(unchanged) => (unchanged, None),
                Err(err) => (HashSet::new(), Some(err.to_string())),
            }
        }
        Err(_) => (HashSet::new(), None),
    };
    PrefetchedRemote {
        key,
        result,
        unchanged,
        comparison_error,
    }
}

/// Resolve one skill's remote revision *before* the caller takes the
/// central-repo lock. Every lock-holding update-check path goes through this:
/// holding the lock across a slow `ls-remote` is what made an unrelated
/// foreground operation fail with a 20s "repository is busy" (#315).
///
/// Returns `None` when there is nothing to resolve — a local skill, one still
/// inside its check TTL, or an unparseable source — in which case the check
/// itself does no network either.
pub fn prefetch_skill_remote(
    store: &SkillStore,
    skill_id: &str,
    force: bool,
    proxy_url: Option<&str>,
) -> Option<PrefetchedRemote> {
    let skill = store.get_skill_by_id(skill_id).ok().flatten()?;
    if !matches!(skill.source_type.as_str(), "git" | "skillssh") {
        return None;
    }
    if should_skip_update_check(store, &skill, force).unwrap_or(false) {
        return None;
    }
    let source = git_source_from_skill(&skill).ok()?;
    let installed = installed_subtree(&skill, &source).into_iter().collect();
    Some(resolve_remote(
        RemoteKey::from(source),
        &installed,
        proxy_url,
    ))
}

/// Upper bound on concurrent `ls-remote` queries during a batch check. Collapses
/// the wall-clock cost of a large library from "sum of every remote" to "slowest
/// single remote" without opening an unbounded number of git subprocesses.
const MAX_CHECK_CONCURRENCY: usize = 8;

/// Resolve each remote's head revision concurrently, without the central-repo
/// lock — these are read-only remote reads. A failed resolution is stored as
/// `Err(message)` so Phase B can mark just that remote's skills as errored
/// without aborting the batch.
fn resolve_remotes_concurrent(
    remotes: HashMap<RemoteKey, HashSet<(String, String)>>,
    proxy_url: Option<String>,
) -> HashMap<RemoteKey, PrefetchedRemote> {
    resolve_concurrent(remotes.keys().cloned().collect(), |key| {
        resolve_remote(key.clone(), &remotes[key], proxy_url.as_deref())
    })
}

/// Run `resolve` over every remote concurrently (bounded by
/// `MAX_CHECK_CONCURRENCY`) with work-stealing, and collect each result. Factored
/// out of [`resolve_remotes_concurrent`] so the concurrency contract is testable
/// with an injected resolver instead of live network: every remote is resolved
/// exactly once, a per-remote failure is stored as `Err` rather than aborting the
/// batch, and — since this function never touches `RepoLock` — resolution always
/// runs off the central-repo lock.
fn resolve_concurrent<T, F>(remotes: Vec<RemoteKey>, resolve: F) -> HashMap<RemoteKey, T>
where
    T: Send,
    F: Fn(&RemoteKey) -> T + Sync,
{
    use std::sync::atomic::{AtomicUsize, Ordering};

    let next = AtomicUsize::new(0);
    let results: Mutex<HashMap<RemoteKey, T>> = Mutex::new(HashMap::with_capacity(remotes.len()));
    let worker_count = MAX_CHECK_CONCURRENCY.min(remotes.len().max(1));

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some(key) = remotes.get(idx) else { break };

                let resolved = resolve(key);
                if let Ok(mut map) = results.lock() {
                    map.insert(key.clone(), resolved);
                }
            });
        }
    });

    results.into_inner().unwrap_or_default()
}

/// Update one skill.
///
/// `approved_removals` carries back `removal_approval` from a call that
/// declined. The first call from the UI passes `None`; if it comes back with
/// `pending_removals`, the user is shown exactly what would disappear and only
/// then is it called again with that token.
#[tauri::command]
pub async fn update_skill(
    skill_id: String,
    approved_removals: Option<String>,
    store: State<'_, Arc<SkillStore>>,
    cancel_registry: State<'_, Arc<InstallCancelRegistry>>,
) -> Result<UpdateSkillResult, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    let registry = cancel_registry.inner().clone();
    let cancel_key = format!("update:{}", skill_id);
    let cancel = registry.register(&cancel_key);
    let _cancel_guard = CancelRegistrationGuard::new(registry.clone(), cancel_key);

    tauri::async_runtime::spawn_blocking(move || {
        let outcome =
            update_git_skill_internal(
                &store,
                &skill_id,
                proxy_url.as_deref(),
                Some(&cancel),
                approved_removals.as_deref(),
            );
        log_update_outcome(&store, &skill_id, "git", outcome.as_ref());
        outcome
    })
    .await?
}

#[tauri::command]
pub async fn reimport_local_skill(
    skill_id: String,
    approved_removals: Option<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<ReimportSkillResult, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let outcome =
            reimport_local_skill_internal(&store, &skill_id, approved_removals.as_deref());
        log_reimport_outcome(&store, &skill_id, outcome.as_ref());
        outcome
    })
    .await?
}

#[tauri::command]
pub async fn batch_update_skills(
    skill_ids: Vec<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<BatchUpdateSkillsResult, AppError> {
    let store = store.inner().clone();
    let proxy_url = store.proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let mut refreshed = 0usize;
        let mut unchanged = 0usize;
        let mut source_gone = Vec::new();
        let mut failed = Vec::new();
        let mut held_back = Vec::new();

        for skill_id in skill_ids {
            let skill = match store.get_skill_by_id(&skill_id).map_err(AppError::db)? {
                Some(skill) => skill,
                None => {
                    failed.push(format!("{skill_id}: Skill not found"));
                    continue;
                }
            };

            match skill.source_type.as_str() {
                "git" | "skillssh" => {
                    let outcome = update_git_skill_internal(
                        &store,
                        &skill_id,
                        proxy_url.as_deref(),
                        None,
                        None,
                    );
                    log_update_outcome(&store, &skill_id, "git", outcome.as_ref());
                    match outcome {
                        Ok(result) if result.skill.update_status == "source_gone" => {
                            source_gone.push(skill.name.clone());
                        }
                        Ok(result) if !result.pending_removals.is_empty() => {
                            // Held back rather than applied: it would have taken
                            // away files the new version does not have, and a
                            // batch has nobody to ask.
                            held_back.push(skill.name.clone());
                        }
                        Ok(result) => {
                            if result.content_changed {
                                refreshed += 1;
                            } else {
                                unchanged += 1;
                            }
                        }
                        Err(err) => failed.push(format!("{}: {}", skill.name, err.message)),
                    }
                }
                "local" | "import" => {
                    let outcome = reimport_local_skill_internal(&store, &skill_id, None);
                    log_reimport_outcome(&store, &skill_id, outcome.as_ref());
                    match outcome {
                        Ok(result) if !result.pending_removals.is_empty() => {
                            held_back.push(skill.name.clone());
                        }
                        Ok(_) => refreshed += 1,
                        Err(err) => failed.push(format!("{}: {}", skill.name, err.message)),
                    }
                }
                _ => failed.push(format!("{}: Source type cannot be refreshed", skill.name)),
            }
        }

        Ok(BatchUpdateSkillsResult {
            source_gone,
            refreshed,
            unchanged,
            failed,
            held_back,
        })
    })
    .await?
}

#[tauri::command]
/// Re-point a local skill at a different source directory.
///
/// `approved_removals` behaves as on the update paths: choosing a new source is
/// not a statement about discarding what the library has accumulated, so a
/// replacement that would take files away stops and reports them first.
pub async fn relink_local_skill_source(
    skill_id: String,
    source_path: String,
    approved_removals: Option<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<ReimportSkillResult, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let skill = store
            .get_skill_by_id(&skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill not found"))?;

        if !matches!(skill.source_type.as_str(), "local" | "import") {
            return Err(AppError::invalid_input(
                "Only local skills can relink source paths",
            ));
        }

        let path = PathBuf::from(&source_path);
        if !path.exists() {
            return Err(AppError::not_found("Selected source path does not exist"));
        }
        if !is_valid_skill_dir(&path) {
            return Err(AppError::invalid_input(
                "Selected source path is not a valid skill directory",
            ));
        }

        store
            .update_skill_update_status(&skill_id, "updating")
            .map_err(AppError::db)?;

        let result = (|| -> Result<(Vec<PendingRemoval>, Option<String>), AppError> {
            let _lock = RepoLock::acquire_foreground("relink local skill").map_err(AppError::db)?;
            let staged_path = staged_path_for(&skill.central_path)?;
            let install_result = installer::install_from_local_to_destination(
                &path,
                Some(&skill.name),
                &staged_path,
            )
            .inspect_err(|_| {
                let _ = remove_path_if_exists(&staged_path);
            })
            .map_err(AppError::io)?;
            let staged_guard = StagedPathGuard::new(&staged_path, true);

            // Picking a new source says which source to follow. It does not say
            // to discard whatever has accumulated in the library since — same
            // replacement, same guard.
            let pending = pending_removals_for(&store, &skill, Some(&staged_path))?;
            let approval = removal_approval_token(&source_path, &pending);
            if !pending.is_empty() && approved_removals.as_deref() != Some(approval.as_str()) {
                // Put back exactly what was there. Hardcoding a status loses
                // `source_missing` — the only state relink is reachable from —
                // so declining would hide the Relink and Detach buttons on the
                // next refresh, and `check_state` would also clear the recorded
                // error and check time that nothing here has re-established.
                store
                    .update_skill_update_status(&skill.id, &skill.update_status)
                    .map_err(AppError::db)?;
                return Ok((pending, Some(approval)));
            }

            swap_skill_directory(&staged_path, Path::new(&skill.central_path))?;
            staged_guard.release();
            store
                .update_skill_after_reinstall(
                    &skill.id,
                    &skill.name,
                    install_result.description.as_deref(),
                    &skill.source_type,
                    Some(&source_path),
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(&install_result.content_hash),
                    "local_only",
                )
                .map_err(AppError::db)?;
            resync_copy_targets(&store, &skill.id)?;
            sync_metadata::write_all_from_db_unlocked(&store).map_err(AppError::db)?;
            Ok((Vec::new(), None))
        })();

        match result {
            Ok((pending_removals, removal_approval)) => Ok(ReimportSkillResult {
                skill: managed_skill_by_id(&store, &skill_id)?,
                pending_removals,
                removal_approval,
            }),
            Err(e) => {
                let _ = store.update_skill_check_state(&skill_id, None, "error", Some(&e.message));
                Err(e)
            }
        }
    })
    .await?
}

#[tauri::command]
pub async fn detach_local_skill_source(
    skill_id: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<ManagedSkillDto, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let skill = store
            .get_skill_by_id(&skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill not found"))?;

        if !matches!(skill.source_type.as_str(), "local" | "import") {
            return Err(AppError::invalid_input(
                "Only local skills can detach source paths",
            ));
        }

        {
            let _lock = RepoLock::acquire_foreground("detach local skill").map_err(AppError::db)?;
            store
                .update_skill_after_reinstall(
                    &skill.id,
                    &skill.name,
                    skill.description.as_deref(),
                    &skill.source_type,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    skill.content_hash.as_deref(),
                    "local_only",
                )
                .map_err(AppError::db)?;
            sync_metadata::write_all_from_db_unlocked(&store).map_err(AppError::db)?;
        }

        managed_skill_by_id(&store, &skill_id)
    })
    .await?
}

fn managed_skill_to_dto(
    store: &SkillStore,
    skill: SkillRecord,
    all_targets: &[SkillTargetRecord],
    tags_map: &std::collections::HashMap<String, Vec<String>>,
    notes_map: &std::collections::HashMap<String, String>,
) -> ManagedSkillDto {
    let targets = all_targets
        .iter()
        .filter(|target| target.skill_id == skill.id)
        .map(|target| TargetDto {
            id: target.id.clone(),
            skill_id: target.skill_id.clone(),
            tool: target.tool.clone(),
            target_path: target.target_path.clone(),
            mode: target.mode.clone(),
            status: target.status.clone(),
            synced_at: target.synced_at,
        })
        .collect();

    let preset_ids = store.get_scenarios_for_skill(&skill.id).unwrap_or_default();
    let tags = tags_map.get(&skill.id).cloned().unwrap_or_default();
    let note = notes_map.get(&skill.id).cloned().unwrap_or_default();

    // Prefer description from SKILL.md so the list view reflects edits made
    // directly on disk (file watcher emits a change event; this read serves
    // the fresh value). Keep `name` on the DB value to avoid drift with
    // sync target directory names.
    let description = skill_metadata::parse_skill_md(Path::new(&skill.central_path))
        .description
        .filter(|s| !s.trim().is_empty())
        .or(skill.description);

    ManagedSkillDto {
        id: skill.id,
        name: skill.name,
        description,
        source_type: skill.source_type,
        source_ref: skill.source_ref,
        source_ref_resolved: skill.source_ref_resolved,
        source_subpath: skill.source_subpath,
        source_branch: skill.source_branch,
        source_revision: skill.source_revision,
        remote_revision: skill.remote_revision,
        update_status: skill.update_status,
        last_checked_at: skill.last_checked_at,
        last_check_error: skill.last_check_error,
        central_path: skill.central_path,
        enabled: skill.enabled,
        created_at: skill.created_at,
        updated_at: skill.updated_at,
        status: skill.status,
        targets,
        preset_ids,
        tags,
        note,
    }
}

pub fn managed_skill_by_id(
    store: &SkillStore,
    skill_id: &str,
) -> Result<ManagedSkillDto, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;
    let all_targets = store.get_all_targets().map_err(AppError::db)?;
    let tags_map = store.get_tags_map().map_err(AppError::db)?;
    let notes_map = store.get_notes_map().map_err(AppError::db)?;
    Ok(managed_skill_to_dto(store, skill, &all_targets, &tags_map, &notes_map))
}

/// Update an installed git-sourced skill.
///
/// `approved_removals` carries back the token from a previous call that
/// declined, approving exactly the list it reported at exactly that revision.
/// Without it — or with a stale one — an update that would take away files the
/// new version does not have stops and reports them instead, having changed
/// nothing. See [`crate::core::removals`].
///
/// Unattended callers pass `None` and simply do not update: nobody is there to
/// be asked, and applying anyway is what #256 was.
pub fn update_git_skill_internal(
    store: &SkillStore,
    skill_id: &str,
    proxy_url: Option<&str>,
    cancel: Option<&Arc<AtomicBool>>,
    approved_removals: Option<&str>,
) -> Result<UpdateSkillResult, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;

    if !matches!(skill.source_type.as_str(), "git" | "skillssh") {
        return Err(AppError::invalid_input(
            "Only git-based skills can be updated",
        ));
    }

    let git_source = git_source_from_skill(&skill)?;
    git_fetcher::validate_git_url(&git_source.clone_url).map_err(AppError::git)?;
    let remote_revision = git_fetcher::resolve_remote_revision(
        &git_source.clone_url,
        git_source.branch.as_deref(),
        proxy_url,
    )
    .map_err(|e| {
        let message = e.to_string();
        let _ = store.update_skill_check_state(
            skill_id,
            skill.remote_revision.as_deref(),
            "error",
            Some(&message),
        );
        AppError::git(message)
    })?;

    store
        .update_skill_update_status(skill_id, "updating")
        .map_err(AppError::db)?;

    let temp_dir = git_fetcher::clone_repo_ref_scoped(
        &git_source.clone_url,
        git_source.branch.as_deref(),
        git_source.subpath.as_deref(),
        cancel,
        proxy_url,
        None,
    )
    .map_err(AppError::classify_git_error)?;
    let result = apply_git_skill_update(
        store,
        &skill,
        &git_source,
        &temp_dir,
        &remote_revision,
        approved_removals,
    );
    git_fetcher::cleanup_temp(&temp_dir);
    result
}

/// Only a completed lookup in a readable checkout proves removal. In
/// particular, an unsupported or broken symlink is not evidence of deletion.
/// Read Git modes rather than filesystem types: Windows may materialize a
/// 120000 entry as an ordinary file. Locator lookup can follow a moved skill,
/// so a link on one of its candidate paths keeps this a retryable error.
fn upstream_absence_is_certain(repo_dir: &Path, source: &GitSkillSource, err: &AppError) -> bool {
    use crate::core::error::ErrorKind;
    if !matches!(err.kind, ErrorKind::NotFound | ErrorKind::Git) {
        return false;
    }
    let inspect = || -> Option<bool> {
        let repo = git2::Repository::open(repo_dir).ok()?;
        let tree = repo.head().ok()?.peel_to_tree().ok()?;
        if let Some(id) = source.locator_skill_id.as_deref() {
            // These are the link-following candidates used by resolve_skill_dir
            // and find_skill_dir. Recursive fallback does not follow links.
            let mut candidates = vec![
                id.to_string(),
                format!("skills/{id}"),
                format!(".agents/skills/{id}"),
            ];
            candidates.extend(source.subpath.clone());
            for candidate in candidates {
                let candidate = candidate.replace('\\', "/");
                let mut prefix = PathBuf::new();
                for part in Path::new(&candidate).components() {
                    if !matches!(part, std::path::Component::Normal(_)) {
                        return Some(false);
                    }
                    prefix.push(part);
                    match tree.get_path(&prefix) {
                        Ok(entry) if entry.filemode() == 0o120000 => return Some(false),
                        Ok(_) => {}
                        Err(e) if e.code() == git2::ErrorCode::NotFound => break,
                        Err(_) => return None,
                    }
                }
            }
            // find_skill_dir historically discards walk errors. Do not turn an
            // incomplete search into a permanent classification.
            if WalkDir::new(repo_dir)
                .max_depth(6)
                .into_iter()
                .any(|e| e.is_err())
            {
                return Some(false);
            }
            return Some(true);
        }
        // Stored paths may come from a Windows install; Git tree paths use /.
        let subpath = source.subpath.as_deref()?.replace('\\', "/");
        let mut path = PathBuf::new();
        for part in Path::new(&subpath).components() {
            if !matches!(part, std::path::Component::Normal(_)) {
                return Some(false);
            }
            path.push(part);
            match tree.get_path(&path) {
                Ok(entry) if entry.filemode() == 0o120000 => return Some(false),
                Ok(entry) if entry.kind() != Some(git2::ObjectType::Tree) => return Some(true),
                Ok(_) => {}
                Err(e) if e.code() == git2::ErrorCode::NotFound => return Some(true),
                Err(_) => return None,
            }
        }
        // A tracked directory that failed to materialize is an I/O problem.
        Some(false)
    };
    inspect().unwrap_or(false)
}

/// Apply a fetched revision; separated from transport so local Git fixtures
/// exercise the same resolution, status writes and file guards as an update.
fn apply_git_skill_update(
    store: &SkillStore,
    skill: &SkillRecord,
    git_source: &GitSkillSource,
    temp_dir: &Path,
    remote_revision: &str,
    approved_removals: Option<&str>,
) -> Result<UpdateSkillResult, AppError> {
    let skill_id = &skill.id;
    let update_result = (|| -> Result<UpdateOutcome, AppError> {
        git_fetcher::checkout_revision(temp_dir, remote_revision).map_err(AppError::git)?;
        let skill_dir = match resolve_skill_dir(
            temp_dir,
            git_source.subpath.as_deref(),
            git_source.locator_skill_id.as_deref(),
        ) {
            Ok(dir) => dir,
            Err(err) if upstream_absence_is_certain(temp_dir, git_source, &err) => {
                let _lock =
                    RepoLock::acquire_foreground("record removed source").map_err(AppError::db)?;
                store
                    .update_skill_check_state(skill_id, Some(remote_revision), "source_gone", None)
                    .map_err(AppError::db)?;
                return Ok(UpdateOutcome::SourceGone);
            }
            Err(err) => return Err(err),
        };

        let new_hash =
            crate::core::content_hash::hash_directory(&skill_dir).map_err(AppError::io)?;
        let content_changed = skill.content_hash.as_deref() != Some(new_hash.as_str());
        let source_subpath = git_fetcher::relative_subpath(temp_dir, &skill_dir);
        let _lock = RepoLock::acquire_foreground("update installed skill").map_err(AppError::db)?;

        // Stage first, then compare. The tree that lands in the library is the
        // installer's output, not the raw checkout — it drops `.git` and every
        // symlink — so comparing against the checkout would report a path as
        // surviving that the swap then removes.
        let staged_path = staged_path_for(&skill.central_path)?;
        let install_result = if content_changed {
            Some(
                installer::install_skill_dir_to_destination(&skill_dir, &skill.name, &staged_path)
                    .inspect_err(|_| {
                        let _ = remove_path_if_exists(&staged_path);
                    })
                    .map_err(AppError::io)?,
            )
        } else {
            None
        };
        let staged_guard = StagedPathGuard::new(&staged_path, install_result.is_some());

        let pending = pending_removals_for(
            store,
            &skill,
            install_result.is_some().then_some(staged_path.as_path()),
        )?;

        // A confirmation answers one exact question: this revision, this list
        // as shown. It closes the window while the dialog is open — a push, or
        // a file that changes the list, re-asks. Note a directory the new
        // version drops is one entry, so a file created *inside* it afterwards
        // does not change the list; approving `outputs/` approves the subtree. It cannot close the window
        // between this scan and the removal itself: the repo lock holds off
        // Skills Manager, not the agent processes writing into these very
        // directories. Narrowing that further needs the directories frozen
        // before the scan, not another scan.
        let approval = removal_approval_token(remote_revision, &pending);
        if !pending.is_empty() && approved_removals != Some(approval.as_str()) {
            // Declining is not a failure: nothing was touched and the update is
            // still waiting. Clear the `updating` marker here, inside the lock,
            // rather than after releasing it — doing it later lets a concurrent
            // update overwrite the state, and swallowing the error would leave
            // the skill showing "updating" forever.
            store
                .update_skill_check_state(
                    &skill.id,
                    Some(remote_revision),
                    "update_available",
                    None,
                )
                .map_err(AppError::db)?;
            return Ok(UpdateOutcome::Held { pending, approval });
        }

        if let Some(install_result) = install_result {
            swap_skill_directory(&staged_path, Path::new(&skill.central_path))?;
            // Only now is it the library's. Releasing before the swap left the
            // staged directory behind whenever its first rename failed.
            staged_guard.release();

            store
                .update_skill_source_metadata(
                    &skill.id,
                    Some(&git_source.clone_url),
                    source_subpath.as_deref(),
                    git_source.branch.as_deref(),
                    Some(remote_revision),
                )
                .map_err(AppError::db)?;
            store
                .update_skill_after_install(
                    &skill.id,
                    &skill.name,
                    install_result.description.as_deref(),
                    Some(remote_revision),
                    Some(remote_revision),
                    Some(&install_result.content_hash),
                    "up_to_date",
                )
                .map_err(AppError::db)?;
            resync_copy_targets(store, &skill.id)?;
            sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;
        } else {
            store
                .update_skill_source_metadata(
                    &skill.id,
                    Some(&git_source.clone_url),
                    source_subpath.as_deref(),
                    git_source.branch.as_deref(),
                    Some(remote_revision),
                )
                .map_err(AppError::db)?;
            store
                .update_skill_check_state(&skill.id, Some(remote_revision), "up_to_date", None)
                .map_err(AppError::db)?;
            resync_copy_targets(store, &skill.id)?;
            sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;
        }
        Ok(UpdateOutcome::Applied { content_changed })
    })();

    match update_result {
        Ok(outcome) => {
            let (content_changed, pending_removals, removal_approval) = match outcome {
                UpdateOutcome::Applied { content_changed } => (content_changed, Vec::new(), None),
                UpdateOutcome::SourceGone => (false, Vec::new(), None),
                UpdateOutcome::Held { pending, approval } => (false, pending, Some(approval)),
            };
            let skill = managed_skill_by_id(store, skill_id)?;
            Ok(UpdateSkillResult {
                skill,
                content_changed,
                pending_removals,
                removal_approval,
            })
        }
        Err(e) => {
            let _ = store.update_skill_check_state(
                skill_id,
                Some(remote_revision),
                "error",
                Some(&e.message),
            );
            Err(e)
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SetSourceResult {
    pub skill_id: String,
    pub name: String,
    /// Source type before the change (`local`, `import`, `git`, `skillssh`).
    pub previous_source_type: String,
    pub previous_source_ref: Option<String>,
    pub clone_url: String,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub revision: String,
    /// Whether the new source's content differs from the hash recorded for the
    /// library copy. False means the re-point is metadata-only — no file is
    /// rewritten. Compared against the recorded hash, not a fresh hash of the
    /// central directory, so hand-edits made after install do not count as a
    /// difference (and are left in place, since no file work runs).
    pub content_changed: bool,
    pub dry_run: bool,
}

/// Resolve the skill directory inside a fresh checkout, strictly.
///
/// Unlike [`resolve_skill_dir`], an explicit subpath that does not land on a
/// valid skill directory inside `repo_dir` is an error rather than a silent
/// fallback to repo-wide discovery. Re-pointing establishes a *new* source of
/// truth for an already-installed skill, so guessing is worse than failing: a
/// typo would otherwise install some unrelated directory — or the whole repo —
/// over the existing central copy.
fn resolve_repoint_skill_dir(repo_dir: &Path, subpath: Option<&str>) -> Result<PathBuf, AppError> {
    let Some(subpath) = subpath else {
        return if is_valid_skill_dir(repo_dir) {
            Ok(repo_dir.to_path_buf())
        } else {
            Err(AppError::invalid_input(
                "Repository root is not a skill directory (no SKILL.md); pass --subpath",
            ))
        };
    };

    // `Path::join` returns the argument verbatim when it is absolute, and `..`
    // segments climb out, so the candidate must be checked before it is used.
    // `is_path_safe` canonicalizes both sides, which also catches symlinks that
    // point outside the checkout.
    let candidate = repo_dir.join(subpath);
    if !path_guard::is_path_safe(repo_dir, &candidate) {
        return Err(AppError::invalid_input(format!(
            "Subpath '{subpath}' resolves outside the repository"
        )));
    }
    if !candidate.is_dir() {
        return Err(AppError::not_found(format!(
            "Subpath '{subpath}' does not exist in the repository"
        )));
    }
    if !is_valid_skill_dir(&candidate) {
        return Err(AppError::invalid_input(format!(
            "Subpath '{subpath}' is not a skill directory (no SKILL.md)"
        )));
    }
    Ok(candidate)
}

/// Re-point an installed skill at a git source **in place**.
///
/// The skill row is updated by id, so the skill id, tags, preset membership and
/// deployment targets all survive. This is the only safe way to convert a
/// `local` skill to a `git` one: `install` reuses a central directory only when
/// the content hash matches exactly (see `installer::unique_skill_dest`) and
/// otherwise silently allocates `<name>-2`, while `remove` + `install` drops the
/// id and everything keyed to it.
///
/// When the new source's content differs from the current central copy the
/// command refuses unless `force` is set. Re-pointing is not an update: the
/// remote is not yet known to be the authoritative copy, so overwriting local
/// content that may exist nowhere else has to be a deliberate choice.
#[allow(clippy::too_many_arguments)]
pub fn set_git_source_internal(
    store: &SkillStore,
    skill_id: &str,
    git_url: &str,
    subpath: Option<&str>,
    branch: Option<&str>,
    proxy_url: Option<&str>,
    force: bool,
    dry_run: bool,
) -> Result<SetSourceResult, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;

    // Validate before parsing: resolving a GitHub tree URL runs `ls-remote`, so
    // an unvalidated URL would reach the network first. `install` validates its
    // raw input the same way.
    git_fetcher::validate_git_url(git_url).map_err(AppError::git)?;
    let parsed = git_fetcher::parse_git_source_resolved(git_url, proxy_url);

    // An explicit flag wins over whatever the URL encodes. `--subpath ""` is the
    // caller saying "the skill is at the repo root", which is distinct from
    // omitting the flag and letting the URL decide.
    let branch = branch.map(str::to_string).or_else(|| parsed.branch.clone());
    let subpath = match subpath {
        Some("") => None,
        Some(value) => Some(value.to_string()),
        None => parsed.subpath.clone(),
    };

    let remote_revision =
        git_fetcher::resolve_remote_revision(&parsed.clone_url, branch.as_deref(), proxy_url)
            .map_err(|e| AppError::git(e.to_string()))?;

    let temp_dir = git_fetcher::clone_repo_ref_scoped(
        &parsed.clone_url,
        branch.as_deref(),
        subpath.as_deref(),
        None,
        proxy_url,
        None,
    )
    .map_err(AppError::classify_git_error)?;

    // Nothing before this point has written to the store, so a failure during
    // the network phase leaves no state to unwind — in particular the skill is
    // never left stuck in `updating`.
    let marked_updating = std::cell::Cell::new(false);
    let source_committed = std::cell::Cell::new(false);
    let outcome = (|| -> Result<(String, bool), AppError> {
        git_fetcher::checkout_revision(&temp_dir, &remote_revision).map_err(AppError::git)?;
        let skill_dir = resolve_repoint_skill_dir(&temp_dir, subpath.as_deref())?;
        let resolved_subpath = git_fetcher::relative_subpath(&temp_dir, &skill_dir);

        let new_hash =
            crate::core::content_hash::hash_directory(&skill_dir).map_err(AppError::io)?;
        let content_changed = skill.content_hash.as_deref() != Some(new_hash.as_str());

        // Report before refusing: inspecting a skill whose content differs is
        // exactly what --dry-run is for, so it must not need --force to run.
        if dry_run {
            return Ok((resolved_subpath.unwrap_or_default(), content_changed));
        }
        if content_changed && !force {
            return Err(AppError::invalid_input(
                "New source content differs from the current library copy; \
                 re-run with --dry-run to inspect, or --force to overwrite",
            ));
        }

        let _lock = RepoLock::acquire_foreground("set skill source").map_err(AppError::db)?;

        // The clone happened outside the lock, so the skill may have been
        // removed or re-pointed meanwhile. Re-read and refuse to apply a
        // decision made against a stale snapshot.
        let current = store
            .get_skill_by_id(skill_id)
            .map_err(AppError::db)?
            .ok_or_else(|| AppError::not_found("Skill was removed while fetching the source"))?;
        if current.central_path != skill.central_path
            || current.content_hash != skill.content_hash
            || current.source_type != skill.source_type
            || current.source_ref != skill.source_ref
        {
            return Err(AppError::invalid_input(
                "Skill changed while fetching the source; re-run the command",
            ));
        }

        store
            .update_skill_update_status(skill_id, "updating")
            .map_err(AppError::db)?;
        marked_updating.set(true);

        // Identical content needs no file work — swapping would rewrite the
        // central copy for a metadata-only change, and `installer` does not
        // copy exactly the set of files `content_hash` covers, so the rewrite
        // could alter files while still reporting `content_changed: false`.
        let description = if content_changed {
            let staged_path = staged_path_for(&skill.central_path)?;
            let install_result =
                installer::install_skill_dir_to_destination(&skill_dir, &skill.name, &staged_path)
                    .inspect_err(|_| {
                        let _ = std::fs::remove_dir_all(&staged_path);
                    })
                    .map_err(AppError::io)?;
            swap_skill_directory(&staged_path, Path::new(&skill.central_path))?;
            install_result.description
        } else {
            skill.description.clone()
        };

        store
            .update_skill_after_reinstall(
                &skill.id,
                &skill.name,
                description.as_deref(),
                "git",
                Some(&parsed.original_url),
                Some(&parsed.clone_url),
                resolved_subpath.as_deref(),
                branch.as_deref(),
                Some(&remote_revision),
                Some(&remote_revision),
                Some(&new_hash),
                "up_to_date",
            )
            .map_err(AppError::db)?;
        source_committed.set(true);
        resync_copy_targets(store, &skill.id)?;
        sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;
        Ok((resolved_subpath.unwrap_or_default(), content_changed))
    })();

    git_fetcher::cleanup_temp(&temp_dir);

    match outcome {
        Ok((resolved_subpath, content_changed)) => Ok(SetSourceResult {
            skill_id: skill.id,
            name: skill.name,
            previous_source_type: skill.source_type,
            previous_source_ref: skill.source_ref,
            clone_url: parsed.clone_url,
            subpath: (!resolved_subpath.is_empty()).then_some(resolved_subpath),
            branch,
            revision: remote_revision,
            content_changed,
            dry_run,
        }),
        Err(e) => {
            // Only clear `updating` if this call actually set it. A refusal
            // (bad subpath, content differs without --force) touched nothing,
            // so marking the skill as errored would be a lie.
            //
            // `update_skill_check_state` always writes the revision column, so
            // it has to be given the one that matches whichever source the row
            // now describes: the new source's revision once the re-point
            // committed, otherwise the revision the old source already had.
            // Passing the newly resolved revision unconditionally would file a
            // commit from the new repo under a skill still pointing at the old
            // one; passing None would blank a revision that is still valid.
            if marked_updating.get() {
                let revision = if source_committed.get() {
                    Some(remote_revision.as_str())
                } else {
                    skill.remote_revision.as_deref()
                };
                let _ = store.update_skill_check_state(
                    skill_id,
                    revision,
                    "error",
                    Some(&e.message),
                );
            }
            Err(e)
        }
    }
}

/// Re-import a local skill from its recorded source path.
///
/// `approved_removals` mirrors the git path: without it — or with one that no
/// longer matches the recomputed list — a re-import that would take away files
/// the source does not have stops and reports them.
pub fn reimport_local_skill_internal(
    store: &SkillStore,
    skill_id: &str,
    approved_removals: Option<&str>,
) -> Result<ReimportSkillResult, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;

    if !matches!(skill.source_type.as_str(), "local" | "import") {
        return Err(AppError::invalid_input(
            "Only local skills can be reimported",
        ));
    }

    let source_path = skill
        .source_ref
        .clone()
        .ok_or_else(|| AppError::not_found("Local skill is missing its original source path"))?;
    let path = PathBuf::from(&source_path);
    if !path.exists() {
        store
            .update_skill_check_state(
                &skill.id,
                None,
                "source_missing",
                Some("Original source path no longer exists"),
            )
            .map_err(AppError::db)?;
        return Err(AppError::not_found("Original source path no longer exists"));
    }

    store
        .update_skill_update_status(skill_id, "updating")
        .map_err(AppError::db)?;

    let result = (|| -> Result<(Vec<PendingRemoval>, Option<String>), AppError> {
        let _lock = RepoLock::acquire_foreground("reimport local skill").map_err(AppError::db)?;
        let staged_path = staged_path_for(&skill.central_path)?;
        let install_result =
            installer::install_from_local_to_destination(&path, Some(&skill.name), &staged_path)
                .inspect_err(|_| {
                    let _ = remove_path_if_exists(&staged_path);
                })
                .map_err(AppError::io)?;
        let staged_guard = StagedPathGuard::new(&staged_path, true);

        // Same replacement, same guard. Re-importing is explicit about the
        // *source*, not about discarding whatever has accumulated in the
        // library since — and for a local skill the "update" button runs this,
        // so leaving it uncovered would guard one path and not its twin.
        let pending = pending_removals_for(store, &skill, Some(&staged_path))?;
        // Bound to the set itself, not to a constant. A constant would match on
        // the approving call no matter what the recomputed list said, so a file
        // written while the dialog was open would be deleted having never been
        // shown — which is the whole failure this is here to prevent.
        let approval = removal_approval_token(REIMPORT_APPROVAL_DOMAIN, &pending);
        if !pending.is_empty() && approved_removals != Some(approval.as_str()) {
            // Restore the status this started from rather than asserting one:
            // declining changed nothing, so nothing about the skill's state
            // should read differently afterwards.
            store
                .update_skill_update_status(&skill.id, &skill.update_status)
                .map_err(AppError::db)?;
            return Ok((pending, Some(approval)));
        }

        swap_skill_directory(&staged_path, Path::new(&skill.central_path))?;
        // Only now is it the library's; before this the guard still owns it.
        staged_guard.release();
        store
            .update_skill_after_install(
                &skill.id,
                &skill.name,
                install_result.description.as_deref(),
                None,
                None,
                Some(&install_result.content_hash),
                "local_only",
            )
            .map_err(AppError::db)?;
        resync_copy_targets(store, &skill.id)?;
        sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;
        Ok((Vec::new(), None))
    })();

    match result {
        Ok((pending_removals, removal_approval)) => Ok(ReimportSkillResult {
            skill: managed_skill_by_id(store, skill_id)?,
            pending_removals,
            removal_approval,
        }),
        Err(e) => {
            let _ = store.update_skill_check_state(skill_id, None, "error", Some(&e.message));
            Err(e)
        }
    }
}

pub fn store_installed_skill_unlocked(
    store: &SkillStore,
    result: &installer::InstallResult,
    metadata: &InstallSourceMetadata,
    active_scenario_id: Option<&str>,
) -> Result<String, AppError> {
    let now = chrono::Utc::now().timestamp_millis();
    let central_path = result.central_path.to_string_lossy().to_string();

    if let Some(existing) = store
        .get_skill_by_central_path(&central_path)
        .map_err(AppError::db)?
    {
        store
            .update_skill_after_reinstall(
                &existing.id,
                &result.name,
                result.description.as_deref(),
                &metadata.source_type,
                metadata.source_ref.as_deref(),
                metadata.source_ref_resolved.as_deref(),
                metadata.source_subpath.as_deref(),
                metadata.source_branch.as_deref(),
                metadata.source_revision.as_deref(),
                metadata.remote_revision.as_deref(),
                Some(&result.content_hash),
                &metadata.update_status,
            )
            .map_err(AppError::db)?;
        if let Some(scenario_id) = active_scenario_id {
            store
                .add_skill_to_scenario(scenario_id, &existing.id)
                .map_err(AppError::db)?;
        }
        sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;

        if let Some(scenario_id) = active_scenario_id {
            if let Err(e) =
                super::presets::sync_skill_to_active_preset(store, scenario_id, &existing.id)
            {
                log::warn!("Failed to sync reinstalled skill to preset: {e}");
            }
        }

        return Ok(existing.id);
    }

    let id = uuid::Uuid::new_v4().to_string();

    let record = SkillRecord {
        id: id.clone(),
        name: result.name.clone(),
        description: result.description.clone(),
        source_type: metadata.source_type.clone(),
        source_ref: metadata.source_ref.clone(),
        source_ref_resolved: metadata.source_ref_resolved.clone(),
        source_subpath: metadata.source_subpath.clone(),
        source_branch: metadata.source_branch.clone(),
        source_revision: metadata.source_revision.clone(),
        remote_revision: metadata.remote_revision.clone(),
        central_path,
        content_hash: Some(result.content_hash.clone()),
        enabled: true,
        created_at: now,
        updated_at: now,
        status: "ok".to_string(),
        update_status: metadata.update_status.clone(),
        last_checked_at: Some(now),
        last_check_error: None,
    };

    store.insert_skill(&record).map_err(AppError::db)?;
    if let Some(scenario_id) = active_scenario_id {
        store
            .add_skill_to_scenario(scenario_id, &id)
            .map_err(AppError::db)?;
    }
    sync_metadata::write_all_from_db_unlocked(store).map_err(AppError::db)?;

    if let Some(scenario_id) = active_scenario_id {
        if let Err(e) = super::presets::sync_skill_to_active_preset(store, scenario_id, &id) {
            log::warn!("Failed to sync newly installed skill to preset: {e}");
        }
    }

    Ok(id)
}

/// Check one skill end to end: resolve its remote, then write the status.
///
/// The caller must **not** hold the central-repo lock — the resolution here is
/// a network call. Paths that need the lock take it around
/// [`check_skill_update_internal_with_remote`] only, after prefetching.
pub fn check_skill_update_internal(
    store: &SkillStore,
    skill_id: &str,
    force: bool,
    proxy_url: Option<&str>,
) -> Result<ManagedSkillDto, AppError> {
    let prefetched = prefetch_skill_remote(store, skill_id, force, proxy_url);
    check_skill_update_internal_with_remote(store, skill_id, force, prefetched)
}

/// Write one skill's update status from an already-resolved remote revision.
///
/// This never touches the network — [`prefetch_skill_remote`] does that off the
/// central-repo lock, and callers hold the lock only for this write. A git
/// skill whose `prefetched` is missing or points at a remote the skill no
/// longer uses is left untouched for the next round.
pub fn check_skill_update_internal_with_remote(
    store: &SkillStore,
    skill_id: &str,
    force: bool,
    prefetched: Option<PrefetchedRemote>,
) -> Result<ManagedSkillDto, AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;

    if should_skip_update_check(store, &skill, force)? {
        return managed_skill_by_id(store, skill_id);
    }

    match skill.source_type.as_str() {
        "git" | "skillssh" => {
            let git_source = git_source_from_skill(&skill)?;
            let metadata_updated = skill.source_ref_resolved.as_deref()
                != Some(git_source.clone_url.as_str())
                || skill.source_subpath.as_deref() != git_source.subpath.as_deref()
                || skill.source_branch.as_deref() != git_source.branch.as_deref();
            if metadata_updated {
                store
                    .update_skill_source_metadata(
                        &skill.id,
                        Some(&git_source.clone_url),
                        git_source.subpath.as_deref(),
                        git_source.branch.as_deref(),
                        skill.source_revision.as_deref(),
                    )
                    .map_err(AppError::db)?;
            }

            // Apply the revision resolved off the lock — but only if the skill
            // still points at the remote it was resolved for. A reinstall keeps
            // the row and repoints its source, so a stale prefetch would record
            // a status computed against the wrong remote.
            //
            // When nothing usable was prefetched, skip the skill instead of
            // resolving here: every caller of this function holds the
            // central-repo lock, and a network call under that lock is the
            // 20s "busy" failure the off-lock split exists to remove (#315).
            // The next round picks the skill up.
            let Some(PrefetchedRemote {
                result: remote_result,
                unchanged,
                comparison_error,
                ..
            }) = prefetched.filter(|prefetched| prefetched.key.matches(&git_source))
            else {
                log::debug!(
                    "check update: no usable prefetched remote for {}, skipping this round",
                    skill.id
                );
                return managed_skill_by_id(store, skill_id);
            };
            match remote_result {
                Ok(remote_revision) => {
                    // The repo moved, and the comparison that answers for this
                    // skill's directory failed (#582). That
                    // says nothing about the skill, so it is not an update:
                    // record a failed check, as for a head that could not be
                    // resolved, and let the next round ask again.
                    if let Some(message) = comparison_error.filter(|_| {
                        skill.source_revision.as_deref() != Some(remote_revision.as_str())
                            && installed_subtree(&skill, &git_source).is_some()
                    }) {
                        store
                            .update_skill_check_state(
                                &skill.id,
                                Some(&remote_revision),
                                "error",
                                Some(&message),
                            )
                            .map_err(AppError::db)?;
                        return Err(AppError::git(message));
                    }
                    let update_status = match skill.source_revision.as_deref() {
                        Some(current) if current == remote_revision => "up_to_date",
                        // The repo moved but this skill's directory did not
                        // (#561). Record the new head as its source, as an
                        // update that changed nothing would, so the next
                        // check compares from there without fetching again.
                        Some(_)
                            if installed_subtree(&skill, &git_source)
                                .is_some_and(|installed| unchanged.contains(&installed)) =>
                        {
                            store
                                .update_skill_source_revision(&skill.id, &remote_revision)
                                .map_err(AppError::db)?;
                            "up_to_date"
                        }
                        Some(_) => "update_available",
                        None => "unknown",
                    };
                    store
                        .update_skill_check_state(
                            &skill.id,
                            Some(&remote_revision),
                            update_status,
                            None,
                        )
                        .map_err(AppError::db)?;
                }
                Err(message) => {
                    store
                        .update_skill_check_state(
                            &skill.id,
                            skill.remote_revision.as_deref(),
                            "error",
                            Some(&message),
                        )
                        .map_err(AppError::db)?;
                    return Err(AppError::git(message));
                }
            }
        }
        "local" | "import" => {
            let (status, error): (&str, Option<String>) = match skill.source_ref.as_deref() {
                Some(path) => {
                    let source_path = Path::new(path);
                    if !source_path.exists() {
                        (
                            "source_missing",
                            Some("Original source path no longer exists".to_string()),
                        )
                    } else {
                        match installer::hash_local_source(source_path) {
                            Ok(live_hash) => local_source_status(&skill, source_path, &live_hash),
                            Err(err) => ("error", Some(err.to_string())),
                        }
                    }
                }
                None => ("local_only", None),
            };
            store
                .update_skill_check_state(&skill.id, None, status, error.as_deref())
                .map_err(AppError::db)?;
        }
        // A website snapshot has no revision to compare against; it stays
        // `local_only` rather than turning `unknown` on every check.
        "well-known" => {}
        _ => {
            store
                .update_skill_check_state(&skill.id, None, "unknown", None)
                .map_err(AppError::db)?;
        }
    }

    managed_skill_by_id(store, skill_id)
}

/// Classify a `local`/`import` skill against its freshly hashed source.
fn local_source_status(
    skill: &SkillRecord,
    source: &Path,
    live_hash: &str,
) -> (&'static str, Option<String>) {
    match skill.content_hash.as_deref() {
        None => ("local_only", None),
        Some(stored) if stored == live_hash => ("up_to_date", None),
        // The byte hashes disagree. Before offering an update, rule out the one
        // difference that is not one — see [`differs_only_by_line_endings`].
        Some(_) if differs_only_by_line_endings(source, Path::new(&skill.central_path)) => {
            ("up_to_date", None)
        }
        Some(_) => ("update_available", None),
    }
}

/// True when the original source and the library copy hold the same content in
/// two line-ending encodings, and nothing else.
///
/// A `local`/`import` skill is checked by hashing the user's own source path,
/// which is theirs to keep however they like — commonly a git working tree.
/// Git for Windows defaults to `core.autocrlf=true`, so on a Windows + macOS
/// pair the same checkout is CRLF on one machine and LF on the other while the
/// library copy (our own byte copy, or a copy synced from the other machine)
/// keeps the other encoding. Byte hashes then disagree forever and the skill
/// sits at "update available"; re-importing rewrites the library in the local
/// encoding, the other machine sees *its* copy drift, and the two devices push
/// the same skill back and forth. Nothing changed, so nothing should be offered.
///
/// Deliberately compares the two live trees rather than the stored hash: the
/// stored hash answers "what did we install?", and the question here is "do
/// these two directories differ right now?". Any failure to read either side
/// answers `false`, leaving the byte-hash verdict standing — this may only ever
/// suppress a false update, never assert sameness it could not establish.
fn differs_only_by_line_endings(source: &Path, central: &Path) -> bool {
    let (Ok(source_hash), Ok(central_hash)) = (
        installer::hash_local_source_eol_insensitive(source),
        crate::core::content_hash::hash_directory_eol_insensitive(central),
    ) else {
        return false;
    };
    source_hash == central_hash
}

fn should_skip_update_check(
    store: &SkillStore,
    skill: &SkillRecord,
    force: bool,
) -> Result<bool, AppError> {
    if !force && skill.update_status == "source_gone" {
        return Ok(true);
    }
    if force {
        return Ok(false);
    }

    let ttl_minutes = store
        .get_setting("update_check_ttl_minutes")
        .map_err(AppError::db)?
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(60);
    let ttl_ms = ttl_minutes * 60 * 1000;
    let stable_status = !matches!(
        skill.update_status.as_str(),
        "unknown" | "checking" | "updating" | "error"
    );

    Ok(stable_status
        && skill
            .last_checked_at
            .map(|checked| chrono::Utc::now().timestamp_millis() - checked < ttl_ms)
            .unwrap_or(false))
}

pub fn git_source_from_skill(skill: &SkillRecord) -> Result<GitSkillSource, AppError> {
    if let Some(resolved) = &skill.source_ref_resolved {
        return Ok(GitSkillSource {
            clone_url: resolved.clone(),
            branch: skill.source_branch.clone(),
            subpath: skill.source_subpath.clone(),
            locator_skill_id: skill_ssh_id(skill),
        });
    }

    match skill.source_type.as_str() {
        "git" => {
            let source_ref = skill
                .source_ref
                .as_ref()
                .ok_or_else(|| AppError::invalid_input("Git skill is missing its source URL"))?;
            let parsed = git_fetcher::parse_git_source(source_ref);
            Ok(GitSkillSource {
                clone_url: parsed.clone_url,
                // Prefer the branch resolved at install time — it survives
                // slash-branch tree URLs that the sync parse can't disambiguate.
                branch: skill.source_branch.clone().or(parsed.branch),
                subpath: skill.source_subpath.clone().or(parsed.subpath),
                locator_skill_id: None,
            })
        }
        "skillssh" => {
            let source_ref = skill.source_ref.as_ref().ok_or_else(|| {
                AppError::invalid_input("skills.sh skill is missing its source reference")
            })?;
            let (repo_source, fallback_skill_id) = source_ref
                .rsplit_once('/')
                .ok_or_else(|| AppError::invalid_input("Invalid skills.sh source reference"))?;
            Ok(GitSkillSource {
                clone_url: format!("https://github.com/{}.git", repo_source),
                branch: skill.source_branch.clone(),
                subpath: skill.source_subpath.clone(),
                locator_skill_id: Some(fallback_skill_id.to_string()),
            })
        }
        _ => Err(AppError::invalid_input(
            "Skill does not support git-based updates",
        )),
    }
}

fn skill_ssh_id(skill: &SkillRecord) -> Option<String> {
    if skill.source_type != "skillssh" {
        return None;
    }

    skill.source_ref.as_deref().and_then(|source_ref| {
        source_ref
            .rsplit_once('/')
            .map(|(_, skill_id)| skill_id.to_string())
    })
}

/// Return the list of individual skill directories to install from a resolved repo dir.
/// If `skill_dir` is itself a valid skill, returns `[skill_dir]`.
/// Otherwise recursively walks for skill dirs (e.g. `category/<skill>` layouts).
/// Returns an empty Vec when nothing is found — callers must handle that.
pub fn collect_git_skill_dirs(skill_dir: &Path) -> Vec<PathBuf> {
    if is_valid_skill_dir(skill_dir) {
        return vec![skill_dir.to_path_buf()];
    }
    let mut dirs = scanner::collect_skill_dirs(skill_dir);
    dirs.sort();
    dirs
}

/// Stable identifier for a discovered skill within a preview/confirm cycle.
/// Uses forward slashes regardless of platform so the frontend sees consistent keys.
pub fn skill_rel_key(skill_dir: &Path, dir: &Path) -> String {
    let rel = dir.strip_prefix(skill_dir).unwrap_or(dir);
    if rel.as_os_str().is_empty() {
        dir.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    } else {
        rel.to_string_lossy().replace('\\', "/")
    }
}

/// Validate and canonicalize a temp directory path used by the git preview/install flow.
/// Returns the canonicalized path if it passes security checks.
pub fn validate_clone_temp_path(temp_dir: &str) -> Result<PathBuf, AppError> {
    let raw_path = PathBuf::from(temp_dir);
    if !raw_path.exists() {
        return Err(AppError::invalid_input(
            "Clone session expired, please try again",
        ));
    }
    // Canonicalize to resolve symlinks and `..` segments before checking prefix.
    let temp_path = raw_path
        .canonicalize()
        .map_err(|_| AppError::invalid_input("Invalid temp directory"))?;

    // Preview confirmation must operate on an isolated checkout, never the repo cache.
    let expected_prefix = std::env::temp_dir()
        .canonicalize()
        .unwrap_or_else(|_| std::env::temp_dir());
    if temp_path.starts_with(&expected_prefix) {
        let dir_name_str = temp_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if dir_name_str.starts_with(git_fetcher::CLONE_TEMP_PREFIX)
            || dir_name_str.starts_with(well_known::TEMP_DIR_PREFIX)
        {
            return Ok(temp_path);
        }
    }

    Err(AppError::invalid_input("Invalid temp directory"))
}

/// Resolve which directory of a fresh checkout holds the skill.
///
/// Both inputs are attacker-reachable. `subpath` comes from the path segment of
/// a `…/tree/<branch>/<path>` URL the user pasted, and `skill_id` from the part
/// after `@` in a skills.sh shorthand, which `parse_skillssh_shorthand` does not
/// constrain to a single path segment. `Path::join` returns an absolute argument
/// verbatim and `..` segments climb out of the checkout, so both are checked for
/// containment: without that, `install` copies the resolved directory into the
/// library — which for a git-backed library can then be pushed to the user's
/// backup remote.
///
/// A subpath that stays inside the checkout but does not exist is a different
/// case: it is only recoverable when a skills.sh locator can find the skill by
/// id, which is how a skill that moved upstream is picked up again (#278).
/// Without a locator, falling through to repo-wide discovery would install or
/// update whatever that discovery happens to return — in a repository that
/// groups its skills, the entire `skills/` container.
pub fn resolve_skill_dir(
    repo_dir: &Path,
    subpath: Option<&str>,
    skill_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    if let Some(subpath) = subpath {
        let candidate = repo_dir.join(subpath);
        if !path_guard::is_path_safe(repo_dir, &candidate) {
            return Err(AppError::invalid_input(format!(
                "Path '{subpath}' resolves outside the repository"
            )));
        }
        // With a locator to fall back on, the stored path is only taken when it
        // still holds a skill. An upstream reorganization can leave the path
        // occupied by a container or an unrelated directory, and copying that
        // over the installed skill is the same mistake as guessing — let the
        // locator look the skill up at its new home instead.
        let usable = if skill_id.is_some() {
            is_valid_skill_dir(&candidate)
        } else {
            candidate.is_dir()
        };
        if usable {
            return Ok(candidate);
        }
        if skill_id.is_none() {
            return Err(AppError::not_found(format!(
                "Path '{subpath}' does not exist in the repository"
            )));
        }
    }

    // `find_skill_dir` joins the locator id onto the checkout in several places
    // before falling back to a recursive search, so its answer is checked too.
    let resolved = git_fetcher::find_skill_dir(repo_dir, skill_id).map_err(AppError::git)?;
    if !path_guard::is_path_safe(repo_dir, &resolved) {
        return Err(AppError::invalid_input(
            "Resolved skill directory is outside the repository",
        ));
    }
    Ok(resolved)
}

pub fn resolve_skillssh_install_target(
    store: &SkillStore,
    source_ref: &str,
    skill_id: &str,
) -> Result<(String, PathBuf), AppError> {
    resolve_install_target(store, "skillssh", source_ref, skill_id)
}

/// A reinstall keeps the directory its record already owns; a new skill takes
/// the first name that is neither another record's (even with identical
/// content) nor an existing folder, which installing would replace.
fn resolve_install_target(
    store: &SkillStore,
    source_type: &str,
    source_ref: &str,
    skill_id: &str,
) -> Result<(String, PathBuf), AppError> {
    if skill_id.trim().is_empty() {
        return Err(AppError::invalid_input("Skill id is empty"));
    }
    // Judged as given: trimming first would rewrite `demo ` into `demo`.
    let base_name = skill_id;
    // The id comes from a skills.sh listing or a CLI argument and becomes a
    // directory name under the library: anything but one plain path segment
    // could land the install elsewhere (#422).
    if !skill_metadata::is_portable_dir_name(base_name) {
        return Err(AppError::invalid_input(format!(
            "Invalid skill id: '{skill_id}'"
        )));
    }

    if let Some(existing) = store
        .get_skill_by_source_ref(source_type, source_ref)
        .map_err(AppError::db)?
    {
        // The installer replaces this directory wholesale.
        let central_path = library_dir(&existing.central_path)?;
        return Ok((existing.name, central_path));
    }

    let mut attempt = 1;
    loop {
        let candidate_name = if attempt == 1 {
            base_name.to_string()
        } else {
            format!("{base_name}-{attempt}")
        };
        let candidate_path = central_repo::skills_dir().join(&candidate_name);
        let candidate_path_str = candidate_path.to_string_lossy().to_string();
        let occupied = candidate_path.exists()
            || store
                .get_skill_by_central_path(&candidate_path_str)
                .map_err(AppError::db)?
                .is_some();

        if !occupied {
            return Ok((candidate_name, candidate_path));
        }

        attempt += 1;
    }
}

/// `path` lies below `root` (not equal to it) by plain components, so no
/// `..` can walk it back out.
fn is_strictly_inside(path: &Path, root: &Path) -> bool {
    use std::path::Component;
    match path.strip_prefix(root) {
        Ok(rest) => {
            rest.components().next().is_some()
                && rest.components().all(|c| matches!(c, Component::Normal(_)))
        }
        Err(_) => false,
    }
}

/// The library directory a record names, for an operation about to replace
/// or delete it. A record that points outside the library (possible before
/// skill ids were checked, #422) is refused, never followed.
pub(crate) fn library_dir(central_path: &str) -> Result<PathBuf, AppError> {
    let path = PathBuf::from(central_path);
    if is_strictly_inside(&path, &central_repo::skills_dir()) {
        Ok(path)
    } else {
        Err(AppError::invalid_input(format!(
            "This skill is recorded outside the library ({central_path}); Skills Manager will not modify that folder"
        )))
    }
}

/// Where a replacement is built before it is swapped in: next to the
/// library directory being replaced, which must lie inside the library.
pub fn staged_path_for(central_path: &str) -> Result<PathBuf, AppError> {
    let path = library_dir(central_path)?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string());
    Ok(path.with_file_name(format!(".{file_name}.staged-{}", uuid::Uuid::new_v4())))
}

pub fn swap_skill_directory(staged_path: &Path, current_path: &Path) -> Result<(), AppError> {
    let backup_path = current_path.with_file_name(format!(
        ".{}.backup-{}",
        current_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "skill".to_string()),
        uuid::Uuid::new_v4()
    ));

    if std::fs::symlink_metadata(current_path).is_ok() {
        std::fs::rename(current_path, &backup_path)?;
    }

    if let Err(err) = std::fs::rename(staged_path, current_path) {
        if std::fs::symlink_metadata(&backup_path).is_ok() {
            let _ = std::fs::rename(&backup_path, current_path);
        }
        let _ = remove_path_if_exists(staged_path);
        return Err(err.into());
    }

    remove_path_if_exists(&backup_path)?;
    Ok(())
}

pub fn resync_copy_targets(store: &SkillStore, skill_id: &str) -> Result<(), AppError> {
    let skill = store
        .get_skill_by_id(skill_id)
        .map_err(AppError::db)?
        .ok_or_else(|| AppError::not_found("Skill not found"))?;
    let source = PathBuf::from(&skill.central_path);
    let targets = store
        .get_targets_for_skill(skill_id)
        .map_err(AppError::db)?;

    for target in targets {
        if target.mode != "copy" {
            continue;
        }
        // An update that changed no content leaves the copies alone.
        if scenario_service::recorded_target_is_current(
            Some(&target),
            &source,
            Path::new(&target.target_path),
            sync_engine::SyncMode::Copy,
            skill.content_hash.as_deref(),
        ) {
            continue;
        }

        // Recorded: this walks existing rows, so each path is one we wrote.
        // The row's mode is filtered to "copy" above, and sync_engine still
        // refuses if what is on disk no longer matches that record.
        sync_engine::sync_skill(
            &source,
            Path::new(&target.target_path),
            sync_engine::SyncMode::Copy,
            sync_engine::ReplacePolicy::Recorded {
                mode: target.mode.as_str(),
            },
        )
        .map_err(AppError::io)?;

        let updated_target = SkillTargetRecord {
            synced_at: Some(chrono::Utc::now().timestamp_millis()),
            status: "ok".to_string(),
            last_error: None,
            // Refresh the hash so the startup freshness check (#153)
            // sees this resync as up-to-date instead of stale.
            source_hash: skill.content_hash.clone(),
            ..target
        };
        store.insert_target(&updated_target).map_err(AppError::db)?;
    }

    Ok(())
}

#[tauri::command]
pub async fn get_all_tags(store: State<'_, Arc<SkillStore>>) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.get_all_tags().map_err(AppError::db)).await?
}

#[tauri::command]
pub async fn set_skill_tags(
    skill_id: String,
    tags: Vec<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || set_skill_tags_internal(&store, &skill_id, &tags))
        .await?
}

/// Shared implementation for GUI and CLI tag writes. Keeping the DB row and
/// its backup metadata under one repo lock prevents another process from
/// reindexing the half-written state between those two operations.
pub fn set_skill_tags_internal(
    store: &SkillStore,
    skill_id: &str,
    tags: &[String],
) -> Result<(), AppError> {
    let mut normalized = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if !tag.is_empty() && !normalized.iter().any(|existing| existing == tag) {
            normalized.push(tag.to_string());
        }
    }

    sync_metadata::with_repo_lock("set skill tags", || {
        store.set_tags_for_skill(skill_id, &normalized)?;
        sync_metadata::ensure_skill_metadata_unlocked(store, skill_id)
    })
    .map_err(AppError::db)
}

/// Set a local user-authored note for a skill. The note lives only in
/// `skill_notes` and is never written into SKILL.md, so git skill updates
/// cannot overwrite it.
#[tauri::command]
pub async fn set_skill_note(
    skill_id: String,
    note: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        store
            .set_note_for_skill(&skill_id, &note)
            .map_err(AppError::db)
    })
    .await?
}

/// Globally rename a tag across all skills (used by the tag filter bar). If the
/// new name already exists, the tags are merged.
#[tauri::command]
pub async fn rename_tag(
    old_name: String,
    new_name: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        rename_tag_internal(&store, &old_name, &new_name).map(|_| ())
    })
    .await?
}

pub fn rename_tag_internal(
    store: &SkillStore,
    old_name: &str,
    new_name: &str,
) -> Result<Vec<String>, AppError> {
    let old_name = old_name.trim();
    let new_name = new_name.trim();
    if old_name.is_empty() || new_name.is_empty() {
        return Err(AppError::invalid_input("Tag name cannot be empty"));
    }
    if new_name == old_name {
        return Ok(Vec::new());
    }
    sync_metadata::with_repo_lock("rename tag", || {
        let affected = store.rename_tag(old_name, new_name)?;
        for skill_id in &affected {
            sync_metadata::ensure_skill_metadata_unlocked(store, skill_id)?;
        }
        Ok(affected)
    })
    .map_err(AppError::db)
}

/// Globally delete a tag from all skills (used by the tag filter bar).
#[tauri::command]
pub async fn delete_tag(name: String, store: State<'_, Arc<SkillStore>>) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || delete_tag_internal(&store, &name).map(|_| ()))
        .await?
}

pub fn delete_tag_internal(store: &SkillStore, name: &str) -> Result<Vec<String>, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid_input("Tag name cannot be empty"));
    }
    sync_metadata::with_repo_lock("delete tag", || {
        let affected = store.delete_tag(name)?;
        for skill_id in &affected {
            sync_metadata::ensure_skill_metadata_unlocked(store, skill_id)?;
        }
        Ok(affected)
    })
    .map_err(AppError::db)
}

#[tauri::command]
pub async fn cancel_install(
    key: String,
    cancel_registry: State<'_, Arc<InstallCancelRegistry>>,
) -> Result<bool, AppError> {
    Ok(cancel_registry.cancel(&key))
}

#[derive(Debug, Serialize)]
pub struct BatchImportResult {
    pub imported: usize,
    pub overwritten: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

fn collect_batch_import_candidates(folder_path: &str) -> Result<Vec<(PathBuf, String)>, AppError> {
    let root = PathBuf::from(folder_path);
    if !root.is_dir() {
        return Err(AppError::invalid_input("Selected path is not a directory"));
    }
    let mut skill_dirs: Vec<PathBuf> = Vec::new();
    let entries = std::fs::read_dir(&root)?;
    for entry in entries.flatten() {
        let path = entry.path();
        if is_valid_skill_dir(&path) {
            skill_dirs.push(path);
        }
    }
    skill_dirs.sort();
    let candidates: Vec<(PathBuf, String)> = skill_dirs
        .into_iter()
        .map(|dir| {
            let name = skill_metadata::infer_skill_name(&dir);
            (dir, name)
        })
        .collect();
    let names: Vec<String> = candidates.iter().map(|(_, n)| n.clone()).collect();
    ensure_unique_batch_target_names(&names)?;
    Ok(candidates)
}

pub fn check_batch_import_conflicts_internal(
    store: &SkillStore,
    folder_path: &str,
) -> Result<Vec<String>, AppError> {
    let candidates = collect_batch_import_candidates(folder_path)?;
    let mut conflicts = Vec::new();
    for (_, name) in candidates {
        if skill_target_name_exists(store, &name)? && !conflicts.contains(&name) {
            conflicts.push(name);
        }
    }
    Ok(conflicts)
}

#[tauri::command]
pub async fn check_batch_import_conflicts(
    folder_path: String,
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<String>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        check_batch_import_conflicts_internal(&store, &folder_path)
    })
    .await?
}

pub fn batch_import_folder_internal(
    store: &SkillStore,
    folder_path: &str,
    conflict_mode: InstallConflictMode,
    on_progress: impl Fn(usize, usize, &str),
) -> Result<BatchImportResult, AppError> {
    let candidates = collect_batch_import_candidates(folder_path)?;
    if candidates.is_empty() {
        return Ok(BatchImportResult {
            imported: 0,
            overwritten: 0,
            skipped: 0,
            errors: vec![],
        });
    }

    let total = candidates.len();
    let mut imported = 0usize;
    let mut overwritten = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();

    for (i, (dir, name)) in candidates.iter().enumerate() {
        on_progress(i + 1, total, name);

        let conflict = match skill_target_name_exists(store, name) {
            Ok(exists) => exists,
            Err(e) => {
                errors.push(format!("{}: {}", name, e));
                continue;
            }
        };

        if conflict && conflict_mode == InstallConflictMode::KeepExisting {
            skipped += 1;
            continue;
        }

        let install_result = (|| -> Result<bool, AppError> {
            let _lock =
                RepoLock::acquire_foreground("batch import skill").map_err(AppError::db)?;
            let metadata = InstallSourceMetadata {
                source_type: "local".to_string(),
                source_ref: Some(dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                update_status: "local_only".to_string(),
            };
            if conflict && conflict_mode == InstallConflictMode::Overwrite {
                let destination = central_repo::skills_dir().join(name);
                let (_, _, did_overwrite) = overwrite_skill_dir_in_place_unlocked(
                    store,
                    dir,
                    name,
                    &destination,
                    &metadata,
                    None,
                )?;
                Ok(did_overwrite)
            } else {
                let result =
                    installer::install_from_local(dir, Some(name)).map_err(AppError::io)?;
                store_installed_skill_unlocked(store, &result, &metadata, None)?;
                Ok(false)
            }
        })();

        match install_result {
            Ok(true) => {
                overwritten += 1;
                imported += 1;
            }
            Ok(false) => imported += 1,
            Err(e) => errors.push(format!("{}: {}", name, e)),
        }
    }

    Ok(BatchImportResult {
        imported,
        overwritten,
        skipped,
        errors,
    })
}

#[tauri::command]
pub async fn batch_import_folder(
    folder_path: String,
    conflict_mode: Option<InstallConflictMode>,
    store: State<'_, Arc<SkillStore>>,
    app_handle: tauri::AppHandle,
) -> Result<BatchImportResult, AppError> {
    let store = store.inner().clone();
    let mode = conflict_mode.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        batch_import_folder_internal(&store, &folder_path, mode, |current, total, name| {
            app_handle
                .emit(
                    "batch-import-progress",
                    serde_json::json!({
                        "current": current,
                        "total": total,
                        "name": name,
                    }),
                )
                .ok();
        })
    })
    .await?
}

fn remove_path_if_exists(path: &Path) -> Result<(), AppError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    if meta.file_type().is_symlink() {
        sync_engine::remove_target(path).map_err(AppError::io)?;
    } else if meta.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::{tempdir, TempDir};

    struct TestRepo {
        _lock: std::sync::MutexGuard<'static, ()>,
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

    fn sample_skill(id: &str, name: &str, central_path: &Path) -> SkillRecord {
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

    #[test]
    fn batch_delete_removes_skills_targets_and_stale_metadata_once() {
        let repo = test_repo();
        let skill_one_dir = write_skill_dir("skill-one");
        let skill_two_dir = write_skill_dir("skill-two");
        repo.store
            .insert_skill(&sample_skill("skill-1", "skill-one", &skill_one_dir))
            .unwrap();
        repo.store
            .insert_skill(&sample_skill("skill-2", "skill-two", &skill_two_dir))
            .unwrap();

        let target_dir = repo._tmp.path().join("target-skill-one");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("SKILL.md"), "# target").unwrap();
        // A real directory pairs with a copy record; a symlink record over a
        // real directory is the #435 data-loss shape and now preserves it
        // (see deleting_a_skill_preserves_user_content_...).
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "target-1".to_string(),
                skill_id: "skill-1".to_string(),
                tool: "cursor".to_string(),
                target_path: target_dir.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        sync_metadata::write_all_from_db_unlocked(&repo.store).unwrap();
        assert!(sync_metadata::metadata_dir()
            .join("skills/skill-1.json")
            .exists());
        assert!(sync_metadata::metadata_dir()
            .join("skills/skill-2.json")
            .exists());

        let result = delete_managed_skills_by_ids(
            &repo.store,
            &["skill-1".to_string(), "missing-skill".to_string()],
        )
        .unwrap();

        assert_eq!(result.deleted, 1);
        assert_eq!(result.failed, vec!["missing-skill".to_string()]);
        assert!(repo.store.get_skill_by_id("skill-1").unwrap().is_none());
        assert!(repo.store.get_skill_by_id("skill-2").unwrap().is_some());
        assert!(!skill_one_dir.exists());
        assert!(skill_two_dir.exists());
        assert!(!target_dir.exists());
        assert!(!sync_metadata::metadata_dir()
            .join("skills/skill-1.json")
            .exists());
        assert!(sync_metadata::metadata_dir()
            .join("skills/skill-2.json")
            .exists());
    }

    /// The whole point of the preflight: it must see the user's file in the
    /// library *and* the one in an agent's deployed copy, and say which is
    /// which — a bare filename does not tell anyone where to go and rescue it.
    #[test]
    fn the_preflight_covers_the_library_and_every_deployed_copy() {
        let repo = test_repo();
        let central = write_skill_dir("ppt-master");
        fs::create_dir_all(central.join("templates")).unwrap();
        fs::write(central.join("templates/mine.pptx"), "user work").unwrap();
        repo.store
            .insert_skill(&sample_skill("skill-1", "ppt-master", &central))
            .unwrap();

        // A copy-mode deployment the user has also written into.
        let target_dir = repo._tmp.path().join("agent/ppt-master");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("SKILL.md"), "x").unwrap();
        fs::write(target_dir.join("notes.md"), "notes in the agent copy").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "skill-1".to_string(),
                tool: "claude_code".to_string(),
                target_path: target_dir.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        // The new version carries only SKILL.md.
        let staged = repo._tmp.path().join("staged");
        fs::create_dir_all(&staged).unwrap();
        fs::write(staged.join("SKILL.md"), "v2").unwrap();

        let skill = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        let pending = pending_removals_for(&repo.store, &skill, Some(&staged)).unwrap();

        let found: Vec<(String, String)> = pending
            .iter()
            .map(|p| (p.location.clone(), p.path.replace('\\', "/")))
            .collect();
        assert!(
            found.contains(&(LIBRARY_LOCATION.to_string(), "templates/".to_string())),
            "the library's own directory must be reported: {found:?}"
        );
        assert!(
            found.contains(&("claude_code".to_string(), "notes.md".to_string())),
            "the agent copy is torn down and rebuilt too: {found:?}"
        );
    }

    /// With no content change nothing is swapped, so the library keeps what it
    /// has — but the deployments are still rebuilt from it, which is its own way
    /// to lose a file.
    #[test]
    fn a_metadata_only_update_still_checks_the_deployed_copies() {
        let repo = test_repo();
        let central = write_skill_dir("stable");
        repo.store
            .insert_skill(&sample_skill("skill-1", "stable", &central))
            .unwrap();

        let target_dir = repo._tmp.path().join("agent/stable");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("SKILL.md"), "x").unwrap();
        fs::write(target_dir.join("mine.txt"), "only in the agent copy").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "skill-1".to_string(),
                tool: "cursor".to_string(),
                target_path: target_dir.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        let skill = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        // `None` staged: the library is unchanged, and is itself the baseline.
        let pending = pending_removals_for(&repo.store, &skill, None).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].location, "cursor");
        assert_eq!(pending[0].path, "mine.txt");
    }

    /// Symlink-mode deployments are not copied over, so they are not at risk and
    /// must not generate noise.
    #[test]
    fn symlink_deployments_are_not_reported() {
        let repo = test_repo();
        let central = write_skill_dir("linked");
        repo.store
            .insert_skill(&sample_skill("skill-1", "linked", &central))
            .unwrap();

        let target_dir = repo._tmp.path().join("agent/linked");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("whatever.md"), "x").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "skill-1".to_string(),
                tool: "grok".to_string(),
                target_path: target_dir.to_string_lossy().to_string(),
                mode: "symlink".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        let skill = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert!(pending_removals_for(&repo.store, &skill, None)
            .unwrap()
            .is_empty());
    }

    /// An approval answers one exact question: this revision, this list.
    #[test]
    fn an_approval_does_not_carry_to_a_different_revision_or_list() {
        let a = vec![PendingRemoval {
            location: LIBRARY_LOCATION.to_string(),
            path: "templates/mine.pptx".to_string(),
        }];
        let mut b = a.clone();
        b.push(PendingRemoval {
            location: LIBRARY_LOCATION.to_string(),
            path: "templates/another.pptx".to_string(),
        });

        assert_eq!(
            removal_approval_token("rev1", &a),
            removal_approval_token("rev1", &a),
            "the same question must produce the same token"
        );
        assert_ne!(
            removal_approval_token("rev1", &a),
            removal_approval_token("rev2", &a),
            "upstream moved on"
        );
        assert_ne!(
            removal_approval_token("rev1", &a),
            removal_approval_token("rev1", &b),
            "the skill wrote another file while the dialog was open"
        );
    }

    /// Drives the real `reimport_local_skill_internal`, because the bug this
    /// guards against was in the wiring, not the hash: the approval was compared
    /// against a constant, so the recomputed list was never consulted. A test
    /// that only calls the token function twice passes either way.
    #[test]
    fn a_stale_reimport_approval_does_not_authorize_a_grown_list() {
        let repo = test_repo();
        let source = repo._tmp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), "---\nname: gen\n---\n").unwrap();

        let central = write_skill_dir("gen");
        fs::write(central.join("mine.txt"), "user work").unwrap();
        let mut record = sample_skill("skill-1", "gen", &central);
        record.source_ref = Some(source.to_string_lossy().to_string());
        repo.store.insert_skill(&record).unwrap();

        // First attempt: held, with a token for the list the user is shown.
        let first = reimport_local_skill_internal(&repo.store, "skill-1", None).unwrap();
        assert_eq!(first.pending_removals.len(), 1);
        let shown = first.removal_approval.clone().unwrap();
        assert!(central.join("mine.txt").is_file(), "nothing may be touched");

        // The skill writes another file while the dialog is open.
        fs::write(central.join("appeared-later.txt"), "also mine").unwrap();

        // The old approval must not cover it.
        let second =
            reimport_local_skill_internal(&repo.store, "skill-1", Some(&shown)).unwrap();
        assert_eq!(
            second.pending_removals.len(),
            2,
            "the grown list must be shown again, not silently applied"
        );
        assert!(central.join("appeared-later.txt").is_file());
        assert!(central.join("mine.txt").is_file());

        // Approving the list actually shown does go through.
        let approved = second.removal_approval.clone().unwrap();
        let third =
            reimport_local_skill_internal(&repo.store, "skill-1", Some(&approved)).unwrap();
        assert!(third.pending_removals.is_empty());
        assert!(!central.join("mine.txt").exists(), "the approved removal applies");
    }

    fn write_skill_at(root: &Path, rel: &str) -> PathBuf {
        let dir = root.join(rel);
        fs::create_dir_all(&dir).unwrap();
        let basename = dir.file_name().unwrap().to_string_lossy().to_string();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {basename}\n---\n"),
        )
        .unwrap();
        dir
    }

    #[test]
    fn collect_git_skill_dirs_finds_nested_categories() {
        // Mirrors mattpocock/skills layout: skills/<category>/<skill>/SKILL.md.
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_skill_at(root, "in-progress/foo");
        write_skill_at(root, "in-progress/bar");
        write_skill_at(root, "stable/baz");

        let dirs = collect_git_skill_dirs(root);
        let keys: Vec<String> = dirs.iter().map(|d| skill_rel_key(root, d)).collect();
        assert_eq!(dirs.len(), 3, "should find skills two levels deep");
        assert!(keys.contains(&"in-progress/foo".to_string()));
        assert!(keys.contains(&"in-progress/bar".to_string()));
        assert!(keys.contains(&"stable/baz".to_string()));
    }

    #[test]
    fn collect_git_skill_dirs_returns_self_when_root_is_skill() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("SKILL.md"), "---\nname: x\n---").unwrap();
        let dirs = collect_git_skill_dirs(root);
        assert_eq!(dirs, vec![root.to_path_buf()]);
    }

    #[test]
    fn collect_git_skill_dirs_returns_empty_when_no_skills() {
        // Previously this case returned [skill_dir] as a bogus fallback,
        // which then surfaced a non-skill category dir as installable.
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("empty-category")).unwrap();
        let dirs = collect_git_skill_dirs(root);
        assert!(dirs.is_empty(), "no fallback to scan root when empty");
    }

    #[test]
    fn skill_rel_key_uses_forward_slashes() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("repo");
        let nested = root.join("a").join("b");
        let key = skill_rel_key(&root, &nested);
        assert_eq!(key, "a/b");
    }

    #[test]
    fn skill_rel_key_disambiguates_same_basename_across_categories() {
        // Two skills with the same dir basename in different categories must
        // produce distinct rel keys — that's the point of using rel paths.
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let a_foo = write_skill_at(root, "category-a/foo");
        let b_foo = write_skill_at(root, "category-b/foo");

        let dirs = collect_git_skill_dirs(root);
        assert_eq!(dirs.len(), 2);

        let k_a = skill_rel_key(root, &a_foo);
        let k_b = skill_rel_key(root, &b_foo);
        assert_ne!(k_a, k_b);
        assert_eq!(k_a, "category-a/foo");
        assert_eq!(k_b, "category-b/foo");
    }

    // ── RemoteKey dedup (batch check_all fan-out) ──

    fn source(clone_url: &str, branch: Option<&str>, subpath: Option<&str>) -> GitSkillSource {
        GitSkillSource {
            clone_url: clone_url.to_string(),
            branch: branch.map(str::to_string),
            subpath: subpath.map(str::to_string),
            locator_skill_id: None,
        }
    }

    /// The whole point of keying Phase A by `RemoteKey`: skills installed from
    /// different subdirectories of the same monorepo (same clone_url + branch)
    /// must collapse to one network query, while a different branch stays
    /// distinct. This is what turns 4 `mattpocock/skills` skills into 1
    /// `ls-remote` instead of 4.
    #[test]
    fn remote_key_dedups_by_url_and_branch_ignoring_subpath() {
        let mut per_remote: HashMap<RemoteKey, usize> = HashMap::new();
        let skills = [
            source("https://github.com/mattpocock/skills.git", None, Some("a")),
            source("https://github.com/mattpocock/skills.git", None, Some("b")),
            source("https://github.com/mattpocock/skills.git", None, None),
            source("https://github.com/vercel/ai.git", None, None),
            // Same repo, different branch → must NOT collapse with the None-branch group.
            source(
                "https://github.com/mattpocock/skills.git",
                Some("next"),
                None,
            ),
        ];
        for s in skills {
            *per_remote.entry(RemoteKey::from(s)).or_insert(0) += 1;
        }

        assert_eq!(per_remote.len(), 3, "distinct remotes to query");
        assert_eq!(
            per_remote[&RemoteKey {
                clone_url: "https://github.com/mattpocock/skills.git".to_string(),
                branch: None,
            }],
            3,
            "three subpaths of one repo/branch share a single query"
        );
        assert_eq!(
            per_remote[&RemoteKey {
                clone_url: "https://github.com/mattpocock/skills.git".to_string(),
                branch: Some("next".to_string()),
            }],
            1,
            "a different branch is a separate remote"
        );
    }

    fn remote(url: &str, branch: Option<&str>) -> RemoteKey {
        RemoteKey {
            clone_url: url.to_string(),
            branch: branch.map(|b| b.to_string()),
        }
    }

    /// Work-stealing must cover every remote exactly once and collect each
    /// resolver result under its own key — this exercises the real concurrent
    /// loop, not just `RemoteKey`'s hashing.
    #[test]
    fn resolve_concurrent_resolves_every_remote_exactly_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let remotes: Vec<RemoteKey> = (0..20)
            .map(|i| remote(&format!("https://example.test/r{i}"), None))
            .collect();
        let calls = AtomicUsize::new(0);

        let out = resolve_concurrent(remotes.clone(), |key| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok::<_, String>(format!("rev:{}", key.clone_url))
        });

        assert_eq!(
            calls.load(Ordering::Relaxed),
            remotes.len(),
            "each remote resolved exactly once"
        );
        assert_eq!(out.len(), remotes.len());
        for key in &remotes {
            assert!(matches!(out.get(key), Some(Ok(v)) if *v == format!("rev:{}", key.clone_url)));
        }
    }

    /// A single remote failing must be stored as `Err` for that key alone and
    /// never abort the batch (the "检查全部 both crawled and popped failures" fix
    /// depends on this isolation).
    #[test]
    fn resolve_concurrent_isolates_per_remote_failures() {
        let ok = remote("https://example.test/ok", None);
        let bad = remote("https://example.test/bad", Some("main"));

        let out = resolve_concurrent(vec![ok.clone(), bad.clone()], |key| {
            if key.clone_url.ends_with("/bad") {
                Err("boom".to_string())
            } else {
                Ok("rev".to_string())
            }
        });

        assert!(matches!(out.get(&ok), Some(Ok(v)) if v == "rev"));
        assert!(matches!(out.get(&bad), Some(Err(e)) if e == "boom"));
    }

    /// The resolutions must genuinely overlap: with several remotes and a
    /// resolver that lingers, more than one worker is inside `resolve` at once.
    /// Because `resolve_concurrent` holds no `RepoLock`, this is also the proof
    /// that the network step runs off the central-repo lock.
    #[test]
    fn resolve_concurrent_runs_remotes_in_parallel() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let remotes: Vec<RemoteKey> = (0..8).map(|i| remote(&format!("r{i}"), None)).collect();
        let in_flight = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);

        let out = resolve_concurrent(remotes, |_key| {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(20));
            in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok::<_, String>("rev".to_string())
        });

        assert_eq!(out.len(), 8);
        assert!(
            peak.load(Ordering::SeqCst) >= 2,
            "expected concurrent resolution, peak in-flight was {}",
            peak.load(Ordering::SeqCst)
        );
    }

    // ── Applying a prefetched remote under the lock ──

    /// A git-backed skill pinned at `old-rev` on `remote_url`.
    fn insert_git_skill(store: &SkillStore, id: &str, remote_url: &str) {
        let dir = write_skill_dir(id);
        let mut skill = sample_skill(id, id, &dir);
        skill.source_type = "git".to_string();
        skill.source_ref = Some(remote_url.to_string());
        skill.source_ref_resolved = Some(remote_url.to_string());
        skill.source_revision = Some("old-rev".to_string());
        skill.update_status = "unknown".to_string();
        store.insert_skill(&skill).unwrap();
    }

    fn prefetch(url: &str, revision: &str) -> Option<PrefetchedRemote> {
        Some(PrefetchedRemote {
            key: remote(url, None),
            result: Ok(revision.to_string()),
            unchanged: HashSet::new(),
            comparison_error: None,
        })
    }

    /// The happy path: a prefetch resolved for the skill's own remote is applied.
    #[test]
    fn matching_prefetched_remote_is_applied() {
        let repo = test_repo();
        insert_git_skill(&repo.store, "skill-1", "https://example.test/a.git");

        let dto = check_skill_update_internal_with_remote(
            &repo.store,
            "skill-1",
            false,
            prefetch("https://example.test/a.git", "new-rev"),
        )
        .unwrap();

        assert_eq!(dto.update_status, "update_available");
        let stored = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(stored.remote_revision.as_deref(), Some("new-rev"));
    }

    /// A reinstall between the off-lock resolve and this write keeps the skill's
    /// row but repoints its source. The revision resolved for the *old* remote
    /// must not be recorded against the new one — it would show a fabricated
    /// "up to date"/"update available" for a source it was never read from.
    #[test]
    fn prefetched_remote_for_a_different_source_is_discarded() {
        let repo = test_repo();
        insert_git_skill(&repo.store, "skill-1", "https://example.test/new.git");

        let dto = check_skill_update_internal_with_remote(
            &repo.store,
            "skill-1",
            false,
            prefetch("https://example.test/old.git", "rev-of-old-remote"),
        )
        .unwrap();

        assert_eq!(
            dto.update_status, "unknown",
            "status left for the next round"
        );
        let stored = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(
            stored.remote_revision, None,
            "no revision from a stale remote"
        );
        assert_eq!(stored.last_checked_at, None, "the check did not complete");
    }

    /// Insert a `local` skill whose library copy is `central_body` and whose
    /// original source path holds `source_body`, with the stored hash recorded
    /// from the library copy exactly as an install would leave it.
    fn insert_local_skill(repo: &TestRepo, id: &str, central_body: &str, source_body: &str) {
        let central = central_repo::skills_dir().join(id);
        fs::create_dir_all(&central).unwrap();
        fs::write(central.join("SKILL.md"), central_body).unwrap();

        let source = repo._tmp.path().join(format!("{id}-source"));
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), source_body).unwrap();

        let mut skill = sample_skill(id, id, &central);
        skill.source_type = "local".to_string();
        skill.source_ref = Some(source.to_string_lossy().to_string());
        skill.content_hash = Some(crate::core::content_hash::hash_directory(&central).unwrap());
        skill.update_status = "unknown".to_string();
        repo.store.insert_skill(&skill).unwrap();
    }

    /// Drives the real check, because the wiring is where this can go wrong:
    /// the tiebreaker can be correct and still never be consulted. A Windows
    /// checkout of the same skill is CRLF while the library copy synced from a
    /// Mac is LF — byte hashes disagree, but there is no update to offer, and
    /// offering one starts a re-import ping-pong between the two machines.
    #[test]
    fn a_local_source_that_differs_only_in_line_endings_is_up_to_date() {
        let repo = test_repo();
        insert_local_skill(
            &repo,
            "skill-1",
            "---\nname: skill-1\n---\nbody\n",
            "---\r\nname: skill-1\r\n---\r\nbody\r\n",
        );

        let dto =
            check_skill_update_internal_with_remote(&repo.store, "skill-1", true, None).unwrap();

        assert_eq!(dto.update_status, "up_to_date");
    }

    /// #502: `npm install` in a local skill's source is not an update.
    #[test]
    fn a_local_source_with_only_installed_dependencies_is_up_to_date() {
        let repo = test_repo();
        let body = "---\nname: skill-1\n---\nbody\n";
        insert_local_skill(&repo, "skill-1", body, body);
        let deps = repo._tmp.path().join("skill-1-source/node_modules/pkg");
        fs::create_dir_all(&deps).unwrap();
        fs::write(deps.join("index.js"), "module.exports = 1;\n").unwrap();

        let dto =
            check_skill_update_internal_with_remote(&repo.store, "skill-1", true, None).unwrap();

        assert_eq!(dto.update_status, "up_to_date");
    }

    /// A vanished library copy still has an update to offer. This is a
    /// regression guard on the end-to-end path, not proof of the empty-tree
    /// guard itself — a non-empty source cannot collide with an empty library,
    /// so what pins that collision is
    /// `content_hash::tests::an_empty_or_missing_directory_has_no_tiebreaker_hash`.
    #[test]
    fn a_missing_library_copy_is_not_up_to_date() {
        let repo = test_repo();
        insert_local_skill(
            &repo,
            "skill-1",
            "---\nname: skill-1\n---\nbody\n",
            "---\r\nname: skill-1\r\n---\r\nbody\r\n",
        );
        fs::remove_dir_all(central_repo::skills_dir().join("skill-1")).unwrap();

        let dto =
            check_skill_update_internal_with_remote(&repo.store, "skill-1", true, None).unwrap();

        assert_eq!(dto.update_status, "update_available");
    }

    /// The other half of the same wiring: the tiebreaker must not swallow a
    /// real edit. Without this, "always up to date" would pass the test above.
    #[test]
    fn a_local_source_with_a_real_edit_still_reports_an_update() {
        let repo = test_repo();
        insert_local_skill(
            &repo,
            "skill-1",
            "---\nname: skill-1\n---\nbody\n",
            "---\r\nname: skill-1\r\n---\r\nbody, rewritten\r\n",
        );

        let dto =
            check_skill_update_internal_with_remote(&repo.store, "skill-1", true, None).unwrap();

        assert_eq!(dto.update_status, "update_available");
    }

    /// A remote that failed to resolve off the lock still has to land as an
    /// `error` status here, not be swallowed as "nothing to apply" — the batch
    /// check counts that error and the card shows the reason.
    #[test]
    fn failed_prefetch_for_the_current_source_records_the_error() {
        let repo = test_repo();
        insert_git_skill(&repo.store, "skill-1", "https://example.test/a.git");

        let err = check_skill_update_internal_with_remote(
            &repo.store,
            "skill-1",
            false,
            Some(PrefetchedRemote {
                key: remote("https://example.test/a.git", None),
                result: Err("could not read from remote".to_string()),
                unchanged: HashSet::new(),
                comparison_error: None,
            }),
        )
        .unwrap_err();

        assert!(err.message.contains("could not read from remote"));
        let stored = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(stored.update_status, "error");
        assert_eq!(
            stored.last_check_error.as_deref(),
            Some("could not read from remote")
        );
    }

    /// A head that resolved, followed by a failed subtree comparison (#582).
    fn prefetch_comparison_error(url: &str, revision: &str, reason: &str) -> Option<PrefetchedRemote> {
        Some(PrefetchedRemote {
            comparison_error: Some(reason.to_string()),
            ..prefetch(url, revision).unwrap()
        })
    }

    /// The repo moved, but whether a subpath skill's directory moved with it
    /// was never established: the comparison failed. That
    /// is a failed check, like a head that could not be resolved — not an
    /// update, which the badge, the notification and auto-update would act on.
    /// The installed revision stays, so the next round compares again.
    #[test]
    fn a_failed_subtree_comparison_records_a_failed_check() {
        let repo = test_repo();
        let url = "https://example.test/a.git";
        insert_monorepo_skill(&repo.store, "a", url, Some("skills/a"), "old-rev");
        let reason = "fatal: unable to access: SSL_connect: SSL_ERROR_SYSCALL";

        let err = check_skill_update_internal_with_remote(
            &repo.store,
            "a",
            false,
            prefetch_comparison_error(url, "new-rev", reason),
        )
        .unwrap_err();

        assert_eq!(err.message, reason);
        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        assert_eq!(stored.update_status, "error");
        assert_eq!(stored.last_check_error.as_deref(), Some(reason));
        assert_eq!(stored.source_revision.as_deref(), Some("old-rev"));
        assert_eq!(stored.remote_revision.as_deref(), Some("new-rev"));
    }

    /// The comparison only ever answers for a subpath skill whose revision is
    /// behind the head. A skill installed from the repository root still sees
    /// the moved head as its update, and a subpath skill already at the head
    /// is up to date, whatever became of the comparison.
    #[test]
    fn a_failed_comparison_leaves_skills_it_does_not_answer_for() {
        let repo = test_repo();
        let url = "https://example.test/a.git";
        insert_monorepo_skill(&repo.store, "root", url, None, "old-rev");
        insert_monorepo_skill(&repo.store, "current", url, Some("skills/b"), "new-rev");
        let check = |id: &str| {
            check_skill_update_internal_with_remote(
                &repo.store,
                id,
                false,
                prefetch_comparison_error(url, "new-rev", "remote unreachable"),
            )
            .unwrap()
        };

        assert_eq!(check("root").update_status, "update_available");
        assert_eq!(check("current").update_status, "up_to_date");
    }

    /// Callers hold the central-repo lock across this write, so a git skill with
    /// nothing prefetched must be skipped rather than resolved inline — that
    /// inline call is the lock-held network round-trip behind the 20s "busy"
    /// failures (#315).
    #[test]
    fn missing_prefetch_never_resolves_under_the_lock() {
        let repo = test_repo();
        insert_git_skill(&repo.store, "skill-1", "https://example.test/a.git");

        let dto =
            check_skill_update_internal_with_remote(&repo.store, "skill-1", false, None).unwrap();

        assert_eq!(dto.update_status, "unknown");
        let stored = repo.store.get_skill_by_id("skill-1").unwrap().unwrap();
        assert_eq!(stored.last_checked_at, None, "no network, no write");
    }

    // ── Subpath skills of one monorepo (#561) ──

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .expect("git must be runnable");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// `file://` wants forward slashes and, on Windows, a slash before the drive.
    fn file_url(path: &Path) -> String {
        let raw = path.display().to_string().replace('\\', "/");
        if raw.starts_with('/') {
            format!("file://{raw}")
        } else {
            format!("file:///{raw}")
        }
    }

    /// A repository holding a root skill and two sibling skills, `skills/a` and
    /// `skills/b`, served over `file://`. Returns its path, URL and first commit.
    fn monorepo(repo: &TestRepo) -> (PathBuf, String, String) {
        let dir = repo._tmp.path().join("monorepo");
        write_skill(&dir, "root");
        write_skill(&dir.join("skills/a"), "a");
        write_skill(&dir.join("skills/b"), "b");
        git_in(&dir, &["init", "-q"]);
        git_in(&dir, &["add", "-A"]);
        git_in(&dir, &["commit", "-qm", "init"]);
        // The blobless fetch is served by this repo, so the switch belongs here.
        git_in(&dir, &["config", "uploadpack.allowFilter", "true"]);
        let first = git_in(&dir, &["rev-parse", "HEAD"]);
        let url = file_url(&dir);
        (dir, url, first)
    }

    fn commit_file(dir: &Path, rel: &str, body: &str) -> String {
        fs::write(dir.join(rel), body).unwrap();
        git_in(dir, &["add", rel]);
        git_in(dir, &["commit", "-qm", rel]);
        git_in(dir, &["rev-parse", "HEAD"])
    }

    fn insert_monorepo_skill(
        store: &SkillStore,
        id: &str,
        url: &str,
        subpath: Option<&str>,
        revision: &str,
    ) {
        insert_git_skill(store, id, url);
        store
            .update_skill_source_metadata(id, Some(url), subpath, None, Some(revision))
            .unwrap();
    }

    #[test]
    fn upstream_lookup_follows_locator_before_declaring_removal() {
        let repo = test_repo();
        let (dir, url, first) = monorepo(&repo);
        insert_monorepo_skill(&repo.store, "a", &url, Some("skills/a"), &first);
        git_in(&dir, &["mv", "skills/a", "skills/moved"]);
        git_in(&dir, &["commit", "-qm", "move a"]);
        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        let mut source = git_source_from_skill(&stored).unwrap();
        source.locator_skill_id = Some("a".to_string());
        let head = git_in(&dir, &["rev-parse", "HEAD"]);
        let result =
            apply_git_skill_update(&repo.store, &stored, &source, &dir, &head, None).unwrap();
        assert_eq!(result.skill.update_status, "up_to_date");
        assert_eq!(result.skill.source_subpath.as_deref(), Some("skills/moved"));

        git_in(&dir, &["rm", "-r", "skills/moved"]);
        git_in(&dir, &["commit", "-qm", "retire a"]);
        let head = git_in(&dir, &["rev-parse", "HEAD"]);
        let result =
            apply_git_skill_update(&repo.store, &stored, &source, &dir, &head, None).unwrap();
        assert_eq!(result.skill.update_status, "source_gone");

        // An explicit retry can recover the same locator at another location.
        write_skill(&dir.join("restored"), "a");
        git_in(&dir, &["add", "restored"]);
        git_in(&dir, &["commit", "-qm", "restore a"]);
        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        let head = git_in(&dir, &["rev-parse", "HEAD"]);
        let result =
            apply_git_skill_update(&repo.store, &stored, &source, &dir, &head, None).unwrap();
        assert_eq!(result.skill.update_status, "up_to_date");
    }

    #[test]
    fn upstream_symlink_modes_are_not_removals_even_when_materialized_as_files() {
        let repo = test_repo();
        let (dir, url, first) = monorepo(&repo);
        insert_monorepo_skill(&repo.store, "a", &url, Some("skills/a"), &first);
        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        let mut source = git_source_from_skill(&stored).unwrap();
        source.subpath = Some("skills\\a".to_string());
        assert!(!upstream_absence_is_certain(&dir, &source, &AppError::not_found("path separator")));
        source.subpath = Some("skills/a".to_string());
        // Real Git mode 120000, but a plain file on disk, as on Windows with
        // core.symlinks=false. Cover both the leaf and its ancestor.
        git_in(&dir, &["rm", "-r", "skills"]);
        fs::write(dir.join("target"), "missing-target").unwrap();
        let blob = git_in(&dir, &["hash-object", "-w", "target"]);
        for path in ["skills/a", "skills"] {
            git_in(&dir, &["read-tree", "--empty"]);
            git_in(
                &dir,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "120000",
                    &blob,
                    path,
                ],
            );
            git_in(&dir, &["commit", "-qm", path]);
            let err = AppError::not_found("not materialized as a directory");
            assert!(!upstream_absence_is_certain(&dir, &source, &err), "{path}");
            source.locator_skill_id = Some("a".to_string());
            assert!(
                !upstream_absence_is_certain(&dir, &source, &err),
                "locator {path}"
            );
            source.locator_skill_id = None;
        }
        // A regular file replacing the directory really does remove the skill.
        git_in(&dir, &["read-tree", "--empty"]);
        git_in(
            &dir,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "100644",
                &blob,
                "skills",
            ],
        );
        git_in(&dir, &["commit", "-qm", "ordinary file"]);
        assert!(upstream_absence_is_certain(
            &dir,
            &source,
            &AppError::not_found("gone")
        ));
        assert!(!upstream_absence_is_certain(
            &dir,
            &source,
            &AppError::invalid_input("unsafe path")
        ));
        assert!(!upstream_absence_is_certain(
            &dir,
            &source,
            &AppError::io("unreadable")
        ));
    }

    #[test]
    fn deleted_upstream_skill_becomes_terminal_without_touching_library() {
        let repo = test_repo();
        let (dir, url, first) = monorepo(&repo);
        insert_monorepo_skill(&repo.store, "a", &url, Some("skills/a"), &first);
        let central = central_repo::skills_dir().join("a");
        fs::write(central.join("mine.txt"), "keep me").unwrap();
        git_in(&dir, &["rm", "-r", "skills/a"]);
        git_in(&dir, &["commit", "-qm", "retire a"]);

        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        let source = git_source_from_skill(&stored).unwrap();
        let head = git_in(&dir, &["rev-parse", "HEAD"]);
        let result =
            apply_git_skill_update(&repo.store, &stored, &source, &dir, &head, None).unwrap();
        assert_eq!(result.skill.update_status, "source_gone");
        assert!(!result.content_changed);
        assert!(result.pending_removals.is_empty());
        assert_eq!(
            fs::read_to_string(central.join("mine.txt")).unwrap(),
            "keep me"
        );
        assert_eq!(result.skill.source_ref.as_deref(), Some(url.as_str()));
        assert_eq!(
            result.skill.source_revision.as_deref(),
            Some(first.as_str())
        );
        assert!(prefetch_skill_remote(&repo.store, "a", false, None).is_none());
        let dto = check_skill_update_internal_with_remote(
            &repo.store,
            "a",
            false,
            prefetch(&url, "another-head"),
        )
        .unwrap();
        assert_eq!(dto.update_status, "source_gone");
        let stored = repo.store.get_skill_by_id("a").unwrap().unwrap();
        assert!(!should_skip_update_check(&repo.store, &stored, true).unwrap());
        sync_metadata::write_all_from_db(&repo.store).unwrap();
        sync_metadata::reindex_from_metadata(&repo.store).unwrap();
        assert_eq!(repo.store.get_skill_by_id("a").unwrap().unwrap().update_status, "source_gone");
    }

    /// The reported bug, end to end through the real check: a commit that only
    /// touches `skills/a` is an update for `a` and nothing else in that repo —
    /// except a skill installed from the repository root, which still sees
    /// every commit, exactly as before.
    #[test]
    fn a_monorepo_commit_flags_only_the_skill_it_touches() {
        let repo = test_repo();
        let (dir, url, first) = monorepo(&repo);
        insert_monorepo_skill(&repo.store, "a", &url, Some("skills/a"), &first);
        insert_monorepo_skill(&repo.store, "b", &url, Some("skills/b"), &first);
        insert_monorepo_skill(&repo.store, "root", &url, None, &first);

        let head = commit_file(&dir, "skills/a/SKILL.md", "---\nname: a\n---\nchanged\n");

        let check = |id: &str| check_skill_update_internal(&repo.store, id, true, None).unwrap();
        assert_eq!(check("a").update_status, "update_available");
        assert_eq!(check("b").update_status, "up_to_date");
        assert_eq!(check("root").update_status, "update_available");

        // `b`'s directory is the same tree at the new head, so that head is now
        // what it was installed from: the next check needs no fetch.
        let b = repo.store.get_skill_by_id("b").unwrap().unwrap();
        assert_eq!(b.source_revision.as_deref(), Some(head.as_str()));
        assert_eq!(b.remote_revision.as_deref(), Some(head.as_str()));
        let a = repo.store.get_skill_by_id("a").unwrap().unwrap();
        assert_eq!(a.source_revision.as_deref(), Some(first.as_str()));

        // A `.gitattributes` above the directory changes the bytes an update
        // writes into it — here every line ending — while its tree stays put.
        commit_file(&dir, ".gitattributes", "skills/b/** text eol=crlf\n");
        assert_eq!(check("b").update_status, "update_available");
        let b = repo.store.get_skill_by_id("b").unwrap().unwrap();
        assert_eq!(b.source_revision.as_deref(), Some(head.as_str()));
    }

    /// An installed revision the server no longer has cannot be compared.
    /// A successful head lookup does not establish an update for that subtree.
    #[test]
    fn an_unfetchable_installed_revision_records_a_failed_check() {
        let repo = test_repo();
        let (dir, url, _) = monorepo(&repo);
        let gone = "0123456789abcdef0123456789abcdef01234567";
        insert_monorepo_skill(&repo.store, "b", &url, Some("skills/b"), gone);
        commit_file(&dir, "skills/a/SKILL.md", "---\nname: a\n---\nchanged\n");

        let err = check_skill_update_internal(&repo.store, "b", true, None).unwrap_err();

        let b = repo.store.get_skill_by_id("b").unwrap().unwrap();
        assert_eq!(b.update_status, "error");
        assert_eq!(b.last_check_error.as_deref(), Some(err.message.as_str()));
        assert_eq!(b.source_revision.as_deref(), Some(gone));
    }

    /// "Check all" resolves each remote once. Its siblings — here installed at
    /// different revisions — are answered from that one resolution.
    #[test]
    fn one_resolution_answers_every_sibling_of_a_remote() {
        let repo = test_repo();
        let (dir, url, first) = monorepo(&repo);
        let second = commit_file(&dir, "SKILL.md", "---\nname: root\n---\nroot only\n");
        commit_file(&dir, "skills/a/SKILL.md", "---\nname: a\n---\nchanged\n");

        let key = remote(&url, None);
        let installed: HashSet<(String, String)> = [
            (first.clone(), "skills/a".to_string()),
            (second.clone(), "skills/b".to_string()),
        ]
        .into_iter()
        .collect();
        let out = resolve_remotes_concurrent(HashMap::from([(key.clone(), installed)]), None);

        assert_eq!(
            out[&key].unchanged,
            HashSet::from([(second, "skills/b".to_string())])
        );
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: d\n---\nbody\n"),
        )
        .unwrap();
    }

    #[test]
    fn repoint_accepts_a_valid_subpath() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        write_skill(&repo.join("note-manager"), "note-manager");

        let resolved = resolve_repoint_skill_dir(repo, Some("note-manager")).unwrap();
        assert_eq!(resolved, repo.join("note-manager"));
    }

    #[test]
    fn repoint_accepts_repo_root_when_it_is_a_skill() {
        let tmp = tempdir().unwrap();
        write_skill(tmp.path(), "root-skill");

        let resolved = resolve_repoint_skill_dir(tmp.path(), None).unwrap();
        assert_eq!(resolved, tmp.path());
    }

    #[test]
    fn repoint_rejects_repo_root_without_skill_md() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("some-dir")).unwrap();

        let err = resolve_repoint_skill_dir(tmp.path(), None).unwrap_err();
        assert!(
            err.message.contains("not a skill directory"),
            "{}",
            err.message
        );
    }

    #[test]
    fn repoint_rejects_missing_subpath_instead_of_falling_back() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        // A real skill exists elsewhere: the lenient resolver would discover it.
        write_skill(&repo.join("other"), "other");

        let err = resolve_repoint_skill_dir(repo, Some("typo")).unwrap_err();
        assert!(err.message.contains("does not exist"), "{}", err.message);
    }

    #[test]
    fn repoint_rejects_subpath_that_is_not_a_skill_dir() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        fs::create_dir_all(repo.join("docs")).unwrap();

        let err = resolve_repoint_skill_dir(repo, Some("docs")).unwrap_err();
        assert!(
            err.message.contains("not a skill directory"),
            "{}",
            err.message
        );
    }

    #[test]
    fn repoint_rejects_absolute_subpath() {
        let tmp = tempdir().unwrap();
        let outside = tmp.path().join("outside");
        write_skill(&outside, "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        // `Path::join` returns an absolute argument verbatim, so without the
        // guard this would install a directory from outside the checkout.
        let err = resolve_repoint_skill_dir(&repo, Some(outside.to_str().unwrap())).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    #[test]
    fn repoint_rejects_parent_traversal_subpath() {
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("outside"), "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        let err = resolve_repoint_skill_dir(&repo, Some("../outside")).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    #[cfg(unix)]
    #[test]
    fn repoint_rejects_symlink_escaping_the_checkout() {
        let tmp = tempdir().unwrap();
        let outside = tmp.path().join("outside");
        write_skill(&outside, "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        std::os::unix::fs::symlink(&outside, repo.join("link")).unwrap();

        let err = resolve_repoint_skill_dir(&repo, Some("link")).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    // ── resolve_skill_dir: install / update / preview resolution ───────────
    //
    // Both inputs reach this from a URL the user pasted. The cases below are
    // the ones that let a crafted or merely wrong URL resolve to something the
    // caller did not ask for.

    #[test]
    fn resolve_accepts_a_subpath_inside_the_checkout() {
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("skills").join("pdf"), "pdf");

        let resolved = resolve_skill_dir(tmp.path(), Some("skills/pdf"), None).unwrap();
        assert_eq!(resolved, tmp.path().join("skills").join("pdf"));
    }

    #[test]
    fn resolve_still_returns_a_container_for_enumeration() {
        // preview/confirm install walk a container to list the skills inside
        // it, so an existing non-skill directory must keep resolving.
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("skills").join("pdf"), "pdf");
        write_skill(&tmp.path().join("skills").join("docx"), "docx");

        let resolved = resolve_skill_dir(tmp.path(), Some("skills"), None).unwrap();
        assert_eq!(resolved, tmp.path().join("skills"));
        // What preview/confirm actually do with that container.
        assert_eq!(collect_git_skill_dirs(&resolved).len(), 2);
    }

    #[test]
    fn resolve_rejects_parent_traversal_with_and_without_a_locator() {
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("outside"), "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        // A locator must not soften the traversal check: the escaping path is
        // refused either way, never quietly ignored in favour of discovery.
        for locator in [None, Some("outside")] {
            let err = resolve_skill_dir(&repo, Some("../outside"), locator).unwrap_err();
            assert!(
                err.message.contains("outside the repository"),
                "locator {locator:?}: {}",
                err.message
            );
        }
    }

    #[test]
    fn resolve_rejects_absolute_subpath() {
        let tmp = tempdir().unwrap();
        let outside = tmp.path().join("outside");
        write_skill(&outside, "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        let err =
            resolve_skill_dir(&repo, Some(outside.to_str().unwrap()), None).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_subpath_symlinked_out_of_the_checkout() {
        let tmp = tempdir().unwrap();
        let outside = tmp.path().join("outside");
        write_skill(&outside, "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        std::os::unix::fs::symlink(&outside, repo.join("link")).unwrap();

        let err = resolve_skill_dir(&repo, Some("link"), None).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    #[test]
    fn resolve_rejects_a_locator_that_escapes_the_checkout() {
        // `owner/repo@../../x` survives parse_skillssh_shorthand, which only
        // checks the owner/repo half, so the locator itself can climb out.
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("outside"), "outside");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        let err = resolve_skill_dir(&repo, None, Some("../outside")).unwrap_err();
        assert!(
            err.message.contains("outside the repository"),
            "{}",
            err.message
        );
    }

    #[test]
    fn resolve_refuses_a_missing_subpath_instead_of_discovering_the_container() {
        // The measured bug: a tree URL naming a directory that does not exist
        // installed the whole `skills/` container as one skill.
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("skills").join("pdf"), "pdf");

        let err = resolve_skill_dir(tmp.path(), Some("artifacts-builder"), None).unwrap_err();
        assert!(err.message.contains("does not exist"), "{}", err.message);
    }

    #[test]
    fn resolve_lets_a_locator_recover_a_skill_that_moved_upstream() {
        // #278's recovery path: the stored subpath is stale because upstream
        // reorganized, and the locator finds the skill at its new home.
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("skills").join("db"), "db");

        let resolved = resolve_skill_dir(tmp.path(), Some("db"), Some("db")).unwrap();
        assert_eq!(resolved, tmp.path().join("skills").join("db"));
    }

    #[test]
    fn resolve_lets_a_locator_override_a_path_that_is_no_longer_the_skill() {
        // The harder half of a reorganization: the stored path still exists,
        // but upstream turned it into a container and moved the skill. Taking
        // the path would copy the container over the installed skill.
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("db")).unwrap();
        write_skill(&tmp.path().join("db").join("nested"), "nested");
        write_skill(&tmp.path().join("skills").join("db"), "db");

        let resolved = resolve_skill_dir(tmp.path(), Some("db"), Some("db")).unwrap();
        assert_eq!(resolved, tmp.path().join("skills").join("db"));
    }

    #[test]
    fn resolve_errors_when_the_locator_finds_nothing() {
        // Still #278: no match must not fall through to a container or root.
        let tmp = tempdir().unwrap();
        write_skill(&tmp.path().join("skills").join("db"), "db");

        let err = resolve_skill_dir(tmp.path(), Some("gone"), Some("nope-not-here")).unwrap_err();
        assert!(err.message.contains("not found"), "{}", err.message);
    }

    /// #435: removing a library skill used to delete whatever sat at each
    /// recorded target. A real directory that replaced our symlink is the
    /// user's local fork — it must survive the removal.
    #[test]
    fn deleting_a_skill_preserves_user_content_that_replaced_a_recorded_link() {
        let repo = test_repo();
        let dir = write_skill_dir("my-skill");
        repo.store
            .insert_skill(&sample_skill("s1", "my-skill", &dir))
            .unwrap();

        let agent_tmp = tempdir().unwrap();
        let target = agent_tmp.path().join("my-skill");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("mine.txt"), "DO_NOT_OVERWRITE").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "t1".to_string(),
                skill_id: "s1".to_string(),
                tool: "test_agent".to_string(),
                target_path: target.to_string_lossy().to_string(),
                mode: "symlink".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        let result = delete_managed_skills_by_ids(&repo.store, &["s1".to_string()]).unwrap();

        assert_eq!(result.deleted, 1);
        assert!(result.failed.is_empty());
        assert_eq!(
            fs::read_to_string(target.join("mine.txt")).unwrap(),
            "DO_NOT_OVERWRITE",
            "the user's local fork must survive the skill removal"
        );
        assert!(repo.store.get_targets_for_skill("s1").unwrap().is_empty());
    }

    fn site_skill_source(body: &str) -> TempDir {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("SKILL.md"), body).unwrap();
        dir
    }

    /// Reinstalling a website skill, however its URL is spelled, updates the
    /// record and directory it already has. A same-named skill from another
    /// site gets its own, even with identical content.
    #[test]
    fn a_site_skill_reinstall_keeps_its_record_and_another_site_gets_its_own() {
        let repo = test_repo();
        let feishu = "https://skills.sh/site/open.feishu.cn/lark-im";
        let v1 = site_skill_source("---\nname: lark-im\n---\nv1\n");
        let (id, installed) =
            install_site_skill_dir(&repo.store, feishu, v1.path(), None, "r", None, None).unwrap();

        let v2 = site_skill_source("---\nname: lark-im\n---\nv2\n");
        let respelled = "https://www.skills.sh/site/open.feishu.cn/lark-im";
        let (again, _) =
            install_site_skill_dir(&repo.store, respelled, v2.path(), None, "r", None, None).unwrap();
        assert_eq!(again, id);
        assert!(fs::read_to_string(installed.central_path.join("SKILL.md")).unwrap().ends_with("v2\n"));
        assert!(!central_repo::skills_dir().join("lark-im-2").exists());

        let larksuite = "https://skills.sh/site/open.larksuite.com/lark-im";
        let (other, other_result) =
            install_site_skill_dir(&repo.store, larksuite, v2.path(), None, "r", None, None).unwrap();
        assert_ne!(other, id);
        assert_eq!(other_result.name, "lark-im-2");
        let original = repo.store.get_skill_by_id(&id).unwrap().unwrap();
        assert_eq!(original.source_ref.as_deref(), Some(feishu));
    }

    /// A skills.sh id becomes a directory name in the library, so only one
    /// plain path segment is accepted (#422), checked before any record is
    /// looked up; ordinary names still install under their own name.
    #[test]
    fn a_skillssh_id_must_be_one_path_segment() {
        let repo = test_repo();
        for bad in [
            "../escape", "../../escape", "a/b", "a\\b", "..", ".", "/abs", "  ../x  ",
            "C:x", "a:b", "a\u{1}b", "a|b", "a*b", "CON", "nul.txt", "trailing.",
            "demo ", " demo", "demo\n", "\tdemo", "COM¹", "lpt³.txt",
        ] {
            let result = resolve_skillssh_install_target(&repo.store, &format!("o/r/{bad}"), bad);
            assert!(result.is_err(), "{bad:?} must be rejected, got {result:?}");
        }
        // A record for the same source does not let a bad id through.
        let inside = write_skill_dir("evil");
        let mut record = sample_skill("s-evil", "evil", &inside);
        record.source_type = "skillssh".to_string();
        record.source_ref = Some("o/r/../evil".to_string());
        repo.store.insert_skill(&record).unwrap();
        assert!(resolve_skillssh_install_target(&repo.store, "o/r/../evil", "../evil").is_err());

        for good in ["frontend-design", "my_skill", "v1.2", "技能", "a b", "x@y", "(beta)"] {
            let (name, path) =
                resolve_skillssh_install_target(&repo.store, &format!("o/r/{good}"), good).unwrap();
            assert_eq!(name, good);
            assert_eq!(path, central_repo::skills_dir().join(good));
        }
    }

    /// A record written before ids were checked can point outside the library;
    /// reinstalling it would replace that directory wholesale, so it is refused
    /// and the directory is left alone (#422).
    #[test]
    fn a_reinstall_recorded_outside_the_library_is_refused() {
        let repo = test_repo();
        // The shape an unchecked id left behind: lexically under the library.
        let outside = central_repo::skills_dir().join("../outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "mine").unwrap();
        let mut record = sample_skill("s-out", "escape", &outside);
        record.source_type = "skillssh".to_string();
        record.source_ref = Some("o/r/escape".to_string());
        repo.store.insert_skill(&record).unwrap();

        let result = resolve_skillssh_install_target(&repo.store, "o/r/escape", "escape");
        assert!(result.is_err(), "got {result:?}");
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "mine");

        let inside = write_skill_dir("fine");
        let mut ok = sample_skill("s-in", "fine", &inside);
        ok.source_type = "skillssh".to_string();
        ok.source_ref = Some("o/r/fine".to_string());
        repo.store.insert_skill(&ok).unwrap();
        let (name, path) = resolve_skillssh_install_target(&repo.store, "o/r/fine", "fine").unwrap();
        assert_eq!((name.as_str(), path), ("fine", inside));
    }

    /// Every replace-in-place (update, set-source, relink, reimport) stages
    /// next to the directory it replaces through `staged_path_for`, which
    /// refuses a directory outside the library (#422).
    #[test]
    fn staging_is_refused_outside_the_library() {
        let repo = test_repo();
        let outside = repo._tmp.path().join("outside");
        assert!(staged_path_for(&outside.to_string_lossy()).is_err());
        let lib = central_repo::skills_dir();
        assert!(staged_path_for(&lib.join("../outside").to_string_lossy()).is_err());
        assert!(staged_path_for(&lib.to_string_lossy()).is_err());
        let staged = staged_path_for(&lib.join("cat/fine").to_string_lossy()).unwrap();
        assert_eq!(staged.parent(), Some(lib.join("cat").as_path()));
    }

    /// A local reimport of a record that points outside the library fails
    /// without creating anything next to, or touching, that directory.
    #[test]
    fn a_reimport_recorded_outside_the_library_leaves_it_alone() {
        let repo = test_repo();
        let outside = central_repo::skills_dir().join("../outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("SKILL.md"), "---\nname: escape\n---\nmine\n").unwrap();
        let source = repo._tmp.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), "---\nname: escape\n---\nnew\n").unwrap();
        let mut record = sample_skill("s-out", "escape", &outside);
        record.source_type = "local".to_string();
        record.source_ref = Some(source.to_string_lossy().to_string());
        repo.store.insert_skill(&record).unwrap();

        assert!(reimport_local_skill_internal(&repo.store, "s-out", None).is_err());
        assert!(fs::read_to_string(outside.join("SKILL.md")).unwrap().ends_with("mine\n"));
        let parent = central_repo::skills_dir().parent().unwrap().to_path_buf();
        let siblings: Vec<_> = fs::read_dir(parent).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(
            siblings.iter().all(|n| !n.to_string_lossy().contains("staged")),
            "staging created next to the outside directory: {siblings:?}"
        );
    }

    /// Deleting a record that points outside the library fails and removes
    /// nothing: not the directory, not its deployments, not the record.
    #[test]
    fn deleting_a_skill_recorded_outside_the_library_removes_nothing() {
        let repo = test_repo();
        let outside = central_repo::skills_dir().join("../outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "mine").unwrap();
        repo.store.insert_skill(&sample_skill("s-out", "escape", &outside)).unwrap();
        let deployed = repo._tmp.path().join("agent/escape");
        fs::create_dir_all(&deployed).unwrap();
        fs::write(deployed.join("SKILL.md"), "copy").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "t-out".to_string(),
                skill_id: "s-out".to_string(),
                tool: "cursor".to_string(),
                target_path: deployed.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();

        let result = delete_managed_skills_by_ids(&repo.store, &["s-out".to_string()]).unwrap();
        assert_eq!(result.deleted, 0);
        assert_eq!(result.failed, vec!["s-out".to_string()]);
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "mine");
        assert!(deployed.join("SKILL.md").exists(), "its deployment is left alone too");
        assert!(repo.store.get_skill_by_id("s-out").unwrap().is_some());
    }

    /// A folder already in the library that no record owns is not ours to
    /// replace: a new website skill with the same name goes next to it.
    #[test]
    fn a_new_site_skill_never_replaces_an_unrecorded_folder() {
        let repo = test_repo();
        let stray = central_repo::skills_dir().join("lark-doc");
        fs::create_dir_all(&stray).unwrap();
        fs::write(stray.join("notes.md"), "mine").unwrap();

        let source = site_skill_source("---\nname: lark-doc\n---\n");
        let (_, installed) = install_site_skill_dir(
            &repo.store,
            "https://skills.sh/site/open.feishu.cn/lark-doc",
            source.path(),
            None,
            "r",
            None,
            None,
        )
        .unwrap();
        assert_eq!(installed.name, "lark-doc-2");
        assert_eq!(fs::read_to_string(stray.join("notes.md")).unwrap(), "mine");
    }

    fn diff_dirs() -> (TempDir, PathBuf, PathBuf) {
        let tmp = tempdir().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("SKILL.md"), "# Demo\n").unwrap();
        fs::write(new.join("SKILL.md"), "# Demo\n").unwrap();
        (tmp, old, new)
    }

    /// #658: thousands of changed files list only the first
    /// MAX_DIFF_ENTRIES and say there are more.
    #[test]
    fn source_diff_lists_at_most_max_entries_and_flags_the_rest() {
        let (_tmp, old, new) = diff_dirs();
        for i in 0..MAX_DIFF_ENTRIES + 50 {
            fs::write(new.join(format!("f{i:04}.txt")), "x\n").unwrap();
        }
        let diff = build_source_diff_entries(&old, &new);
        assert_eq!(diff.entries.len(), MAX_DIFF_ENTRIES);
        assert!(diff.truncated);
        assert_eq!(diff.entries[0].relative_path, "f0000.txt");

        let (_tmp, old, new) = diff_dirs();
        for i in 0..3 {
            fs::write(new.join(format!("f{i}.txt")), "x\n").unwrap();
        }
        let diff = build_source_diff_entries(&old, &new);
        assert_eq!(diff.entries.len(), 3);
        assert!(!diff.truncated);
    }

    /// Text across entries stays within MAX_DIFF_TEXT_BYTES; the files past it
    /// are still listed, without their text.
    #[test]
    fn source_diff_text_stays_within_the_budget() {
        let (_tmp, old, new) = diff_dirs();
        let body = "line\n".repeat(MAX_DIFF_FILE_BYTES / 5 - 1);
        let files = MAX_DIFF_TEXT_BYTES / body.len() + 5;
        for i in 0..files {
            fs::write(new.join(format!("f{i:02}.md")), &body).unwrap();
        }
        let diff = build_source_diff_entries(&old, &new);
        assert_eq!(diff.entries.len(), files);
        let sent: usize = diff
            .entries
            .iter()
            .map(|e| e.updated_text.as_ref().map_or(0, String::len))
            .sum();
        assert!(sent <= MAX_DIFF_TEXT_BYTES, "sent {sent} bytes");
        assert_eq!(diff.entries[0].content_kind, "text");
        let omitted = diff.entries.iter().filter(|e| e.content_kind == "omitted").count();
        assert!(omitted >= 5, "only {omitted} omitted");
        assert!(diff.entries.iter().filter(|e| e.content_kind == "omitted").all(|e| e.updated_text.is_none()));
    }

    /// Files too large to preview are compared by content without being read
    /// whole: an identical pair is unchanged, a same-sized different pair is
    /// reported as too large.
    #[test]
    fn source_diff_compares_large_files_by_content() {
        let (_tmp, old, new) = diff_dirs();
        let big = "a".repeat(MAX_DIFF_FILE_BYTES + 100_000);
        fs::write(old.join("same.bin"), &big).unwrap();
        fs::write(new.join("same.bin"), &big).unwrap();
        let mut changed = big.clone();
        changed.replace_range(MAX_DIFF_FILE_BYTES + 50_000..MAX_DIFF_FILE_BYTES + 50_001, "b");
        fs::write(old.join("changed.bin"), &big).unwrap();
        fs::write(new.join("changed.bin"), &changed).unwrap();

        let diff = build_source_diff_entries(&old, &new);
        let paths: Vec<_> = diff.entries.iter().map(|e| (e.relative_path.as_str(), e.content_kind.as_str())).collect();
        assert_eq!(paths, [("changed.bin", "too_large")]);
    }

    fn skill_files_fixture() -> (TempDir, PathBuf) {
        let tmp = tempdir().unwrap();
        let skill = tmp.path().join("skill");
        fs::create_dir_all(skill.join("references")).unwrap();
        fs::write(skill.join("SKILL.md"), "# Demo\n").unwrap();
        fs::write(skill.join("references/notes.md"), "notes").unwrap();
        fs::write(skill.join("logo.bin"), [0u8, 1, 2, 3]).unwrap();
        fs::write(skill.join("big.txt"), "a".repeat(MAX_DIFF_FILE_BYTES + 1)).unwrap();
        // A sibling outside the skill that a traversal would reach.
        fs::write(tmp.path().join("secret.txt"), "outside").unwrap();
        (tmp, skill)
    }

    #[test]
    fn list_skill_files_returns_content_scope_with_sizes() {
        let (_tmp, skill) = skill_files_fixture();
        fs::create_dir_all(skill.join(".git")).unwrap();
        fs::write(skill.join(".git/HEAD"), "ref").unwrap();

        let files = list_skill_files_in(&skill);
        let paths: Vec<&str> = files.iter().map(|f| f.relative_path.as_str()).collect();
        assert_eq!(
            paths,
            ["SKILL.md", "big.txt", "logo.bin", "references/notes.md"]
        );
        let notes = files
            .iter()
            .find(|f| f.relative_path == "references/notes.md")
            .unwrap();
        assert_eq!(notes.size, 5);
        assert!(!notes.executable);
    }

    #[cfg(unix)]
    #[test]
    fn list_skill_files_marks_executables() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, skill) = skill_files_fixture();
        let script = skill.join("run.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let files = list_skill_files_in(&skill);
        assert!(
            files
                .iter()
                .find(|f| f.relative_path == "run.sh")
                .unwrap()
                .executable
        );
        assert!(
            !files
                .iter()
                .find(|f| f.relative_path == "SKILL.md")
                .unwrap()
                .executable
        );
    }

    #[test]
    fn read_skill_file_classifies_text_binary_and_too_large() {
        let (_tmp, skill) = skill_files_fixture();

        let text = read_skill_file_in(&skill, "references/notes.md").unwrap();
        assert_eq!(text.content_kind, "text");
        assert_eq!(text.text.as_deref(), Some("notes"));

        let binary = read_skill_file_in(&skill, "logo.bin").unwrap();
        assert_eq!(binary.content_kind, "binary");
        assert!(binary.text.is_none());

        let big = read_skill_file_in(&skill, "big.txt").unwrap();
        assert_eq!(big.content_kind, "too_large");
        assert!(big.text.is_none());
    }

    /// An unreadable file pins both rules: a large one is judged from its size
    /// without being read (reading it would fail), and a small one reports the
    /// read failure instead of passing for binary.
    #[cfg(unix)]
    #[test]
    fn read_skill_file_judges_size_unread_and_reports_read_failures() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, skill) = skill_files_fixture();
        let small = skill.join("locked.md");
        fs::write(&small, "locked").unwrap();
        for name in ["big.txt", "locked.md"] {
            fs::set_permissions(skill.join(name), fs::Permissions::from_mode(0o000)).unwrap();
        }
        // Root reads through 0o000, so there is nothing to pin.
        if fs::read(&small).is_ok() {
            return;
        }

        let big = read_skill_file_in(&skill, "big.txt").unwrap();
        assert_eq!(big.content_kind, "too_large");
        assert!(read_skill_file_in(&skill, "locked.md").is_err());
    }

    #[test]
    fn read_skill_file_only_reads_listed_paths() {
        let (tmp, skill) = skill_files_fixture();
        let outside = tmp.path().join("secret.txt");
        let absolute = outside.to_string_lossy().into_owned();
        for path in [
            "../secret.txt",
            "references/../../secret.txt",
            absolute.as_str(),
            "./SKILL.md",
            "references",
            "missing.md",
        ] {
            assert!(
                read_skill_file_in(&skill, path).is_err(),
                "{path} must not be readable"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn read_skill_file_does_not_follow_symlinks_out_of_the_skill() {
        let (tmp, skill) = skill_files_fixture();
        std::os::unix::fs::symlink(tmp.path().join("secret.txt"), skill.join("link.txt")).unwrap();

        assert!(list_skill_files_in(&skill)
            .iter()
            .all(|f| f.relative_path != "link.txt"));
        assert!(read_skill_file_in(&skill, "link.txt").is_err());
    }

    fn write_zip_skill(zip_path: &Path, root_folder: &str, skill_md: &str) {
        let file = fs::File::create(zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("{root_folder}/SKILL.md"), options)
            .unwrap();
        std::io::Write::write_all(&mut zip, skill_md.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn install_local_overwrite_updates_db_in_place_preserves_relations_and_resyncs_copy_targets() {
        use crate::core::skill_store::ScenarioRecord;

        let repo = test_repo();
        let central = write_skill_dir("my-skill");
        fs::write(
            central.join("SKILL.md"),
            "---\nname: my-skill\ndescription: old desc\n---\nold body\n",
        )
        .unwrap();
        let mut existing = sample_skill("orig-id", "my-skill", &central);
        existing.description = Some("old desc".to_string());
        existing.content_hash = crate::core::content_hash::hash_directory(&central).ok();
        repo.store.insert_skill(&existing).unwrap();

        repo.store
            .insert_scenario(&ScenarioRecord {
                id: "preset-1".to_string(),
                name: "Dev".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        repo.store
            .add_skill_to_scenario("preset-1", "orig-id")
            .unwrap();
        repo.store
            .set_tags_for_skill("orig-id", &["rust".to_string(), "cli".to_string()])
            .unwrap();

        let copy_target = repo._tmp.path().join("cursor-skills").join("my-skill");
        fs::create_dir_all(&copy_target).unwrap();
        fs::write(copy_target.join("SKILL.md"), "old body\n").unwrap();
        repo.store
            .insert_target(&SkillTargetRecord {
                id: "target-copy".to_string(),
                skill_id: "orig-id".to_string(),
                tool: "cursor".to_string(),
                target_path: copy_target.to_string_lossy().to_string(),
                mode: "copy".to_string(),
                status: "ok".to_string(),
                synced_at: Some(1),
                last_error: None,
                source_hash: existing.content_hash.clone(),
            })
            .unwrap();

        let incoming = repo._tmp.path().join("incoming").join("my-skill");
        fs::create_dir_all(&incoming).unwrap();
        fs::write(
            incoming.join("SKILL.md"),
            "---\nname: my-skill\ndescription: fresh desc\n---\nfresh body\n",
        )
        .unwrap();

        let prepared =
            prepare_local_install_internal(&repo.store, &incoming.to_string_lossy(), None).unwrap();
        assert_eq!(prepared.conflicts, vec!["my-skill".to_string()]);
        assert_eq!(prepared.target_name, "my-skill");
        assert!(prepared.temp_dir.is_none());

        let result = install_local_internal(
            &repo.store,
            &incoming.to_string_lossy(),
            None,
            InstallConflictMode::Overwrite,
            None,
        )
        .unwrap();
        assert!(result.overwritten);
        assert_eq!(result.skill_id, "orig-id");

        let updated = repo.store.get_skill_by_id("orig-id").unwrap().unwrap();
        assert_eq!(updated.description.as_deref(), Some("fresh desc"));
        assert_eq!(repo.store.get_all_skills().unwrap().len(), 1);
        assert_eq!(
            repo.store.get_scenarios_for_skill("orig-id").unwrap(),
            vec!["preset-1".to_string()]
        );
        let mut tags = repo
            .store
            .get_tags_map()
            .unwrap()
            .get("orig-id")
            .cloned()
            .unwrap_or_default();
        tags.sort();
        assert_eq!(tags, vec!["cli".to_string(), "rust".to_string()]);
        assert_eq!(repo.store.get_targets_for_skill("orig-id").unwrap().len(), 1);
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("fresh body"));
        assert!(fs::read_to_string(copy_target.join("SKILL.md"))
            .unwrap()
            .contains("fresh body"));
    }

    #[test]
    fn install_local_keep_existing_creates_suffixed_copy_and_preserves_original() {
        let repo = test_repo();
        let central = write_skill_dir("my-skill");
        fs::write(central.join("SKILL.md"), "---\nname: my-skill\n---\noriginal\n").unwrap();
        repo.store
            .insert_skill(&sample_skill("orig-id", "my-skill", &central))
            .unwrap();

        let incoming = repo._tmp.path().join("incoming").join("my-skill");
        fs::create_dir_all(&incoming).unwrap();
        fs::write(incoming.join("SKILL.md"), "---\nname: my-skill\n---\ndifferent\n").unwrap();

        let result = install_local_internal(
            &repo.store,
            &incoming.to_string_lossy(),
            None,
            InstallConflictMode::KeepExisting,
            None,
        )
        .unwrap();
        assert!(!result.overwritten);
        assert_ne!(result.skill_id, "orig-id");
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("original"));
        assert!(central_repo::skills_dir()
            .join("my-skill-2")
            .join("SKILL.md")
            .exists());
    }

    #[test]
    fn archive_prepare_cancel_cleans_temp_dir_and_overwrite_replaces_in_place() {
        let repo = test_repo();
        let central = write_skill_dir("pack-skill");
        fs::write(central.join("SKILL.md"), "---\nname: pack-skill\n---\nv1\n").unwrap();
        repo.store
            .insert_skill(&sample_skill("pack-id", "pack-skill", &central))
            .unwrap();

        let archive = repo._tmp.path().join("pack-skill.skill");
        write_zip_skill(
            &archive,
            "pack-skill",
            "---\nname: pack-skill\ndescription: from zip\n---\nv2 zip\n",
        );

        // Prepare detects conflict and extracts into temp dir; cancel deletes temp dir immediately.
        let prepared =
            prepare_local_install_internal(&repo.store, &archive.to_string_lossy(), None).unwrap();
        assert_eq!(prepared.conflicts, vec!["pack-skill".to_string()]);
        let temp_dir = prepared.temp_dir.clone().expect("archive temp dir");
        assert!(Path::new(&temp_dir).exists());

        cancel_local_install_preview_internal(&temp_dir).unwrap();
        assert!(
            !Path::new(&temp_dir).exists(),
            "cancelling archive install must immediately remove temp dir"
        );
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("v1"));

        // Prepare again and overwrite using prepared temp dir; temp dir is cleaned after install.
        let prepared2 =
            prepare_local_install_internal(&repo.store, &archive.to_string_lossy(), None).unwrap();
        let temp_dir2 = prepared2.temp_dir.clone().unwrap();
        let res = install_local_internal(
            &repo.store,
            &archive.to_string_lossy(),
            None,
            InstallConflictMode::Overwrite,
            Some(&temp_dir2),
        )
        .unwrap();
        assert!(res.overwritten);
        assert_eq!(res.skill_id, "pack-id");
        assert!(!Path::new(&temp_dir2).exists());
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("v2 zip"));
    }

    #[test]
    fn batch_import_folder_supports_overwrite_keep_existing_and_rejects_same_batch_duplicates() {
        let repo = test_repo();
        let existing_dir = write_skill_dir("shared");
        fs::write(existing_dir.join("SKILL.md"), "---\nname: shared\n---\nold\n").unwrap();
        repo.store
            .insert_skill(&sample_skill("shared-id", "shared", &existing_dir))
            .unwrap();

        let batch_root = repo._tmp.path().join("batch");
        let s_shared = batch_root.join("shared");
        let s_fresh = batch_root.join("fresh");
        fs::create_dir_all(&s_shared).unwrap();
        fs::create_dir_all(&s_fresh).unwrap();
        fs::write(s_shared.join("SKILL.md"), "---\nname: shared\n---\nnew batch\n").unwrap();
        fs::write(s_fresh.join("SKILL.md"), "---\nname: fresh\n---\nfresh batch\n").unwrap();

        let conflicts =
            check_batch_import_conflicts_internal(&repo.store, &batch_root.to_string_lossy())
                .unwrap();
        assert_eq!(conflicts, vec!["shared".to_string()]);

        // KeepExisting skips conflicting item, imports non-conflicting item.
        let kept = batch_import_folder_internal(
            &repo.store,
            &batch_root.to_string_lossy(),
            InstallConflictMode::KeepExisting,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(kept.imported, 1);
        assert_eq!(kept.overwritten, 0);
        assert_eq!(kept.skipped, 1);
        assert!(fs::read_to_string(existing_dir.join("SKILL.md"))
            .unwrap()
            .contains("old"));
        assert!(central_repo::skills_dir().join("fresh").exists());

        // Overwrite replaces conflicting items in place while preserving skill.id.
        let overwritten = batch_import_folder_internal(
            &repo.store,
            &batch_root.to_string_lossy(),
            InstallConflictMode::Overwrite,
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(overwritten.overwritten, 2);
        assert_eq!(overwritten.imported, 2);
        assert_eq!(
            repo.store.get_skill_by_id("shared-id").unwrap().unwrap().name,
            "shared"
        );
        assert!(fs::read_to_string(existing_dir.join("SKILL.md"))
            .unwrap()
            .contains("new batch"));

        // Same-batch duplicate target names (two folders declaring same frontmatter name) must fail.
        let dup_root = repo._tmp.path().join("dup-batch");
        fs::create_dir_all(dup_root.join("one")).unwrap();
        fs::create_dir_all(dup_root.join("two")).unwrap();
        fs::write(dup_root.join("one").join("SKILL.md"), "---\nname: twin\n---\n1\n").unwrap();
        fs::write(dup_root.join("two").join("SKILL.md"), "---\nname: twin\n---\n2\n").unwrap();
        let err = batch_import_folder_internal(
            &repo.store,
            &dup_root.to_string_lossy(),
            InstallConflictMode::Overwrite,
            |_, _, _| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("Duplicate target skill name"));
    }

    fn init_test_git_repo(dir: &Path) {
        let git_repo = git2::Repository::init(dir).unwrap();
        let mut idx = git_repo.index().unwrap();
        idx.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        let tree_id = idx.write_tree().unwrap();
        let tree = git_repo.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        git_repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
    }

    #[test]
    fn git_preview_conflict_check_preserves_temp_dir_and_confirm_handles_overwrite_and_keep() {
        let repo = test_repo();
        let existing_dir = write_skill_dir("git-skill");
        fs::write(existing_dir.join("SKILL.md"), "---\nname: git-skill\n---\nv1\n").unwrap();
        repo.store
            .insert_skill(&sample_skill("git-orig-id", "git-skill", &existing_dir))
            .unwrap();

        // Create a valid clone temp dir under std::env::temp_dir() with the expected prefix.
        let temp_clone = std::env::temp_dir().join(format!(
            "skills-manager-clone-test-{}",
            uuid::Uuid::new_v4()
        ));
        let sub = temp_clone.join("skills").join("git-skill");
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join("SKILL.md"),
            "---\nname: git-skill\ndescription: from git\n---\nv2 git\n",
        )
        .unwrap();
        init_test_git_repo(&temp_clone);
        // Match the rel_path that preview_git_install produces for this checkout.
        let resolved_root = resolve_skill_dir(&temp_clone, None, None).unwrap();
        let rel_path = skill_rel_key(&resolved_root, &sub);

        let items = vec![SkillInstallItem {
            rel_path,
            name: "git-skill".to_string(),
        }];

        // Preflight conflict check must detect conflict and keep temp_dir intact for cancel/retry.
        let conflicts = check_git_install_conflicts_internal(
            &repo.store,
            "https://github.com/acme/repo.git",
            &temp_clone.to_string_lossy(),
            &items,
        )
        .unwrap();
        assert_eq!(conflicts, vec!["git-skill".to_string()]);
        assert!(
            temp_clone.exists(),
            "preflight/cancel must keep git preview temp_dir intact"
        );

        // Overwrite replaces in place and preserves skill.id.
        let outcome = confirm_git_install_internal(
            &repo.store,
            "https://github.com/acme/repo.git",
            &temp_clone.to_string_lossy(),
            &items,
            InstallConflictMode::Overwrite,
        )
        .unwrap();
        assert_eq!(outcome.overwritten, 1);
        assert_eq!(outcome.installed, 0);
        assert!(!temp_clone.exists());
        assert_eq!(
            repo.store
                .get_skill_by_id("git-orig-id")
                .unwrap()
                .unwrap()
                .description
                .as_deref(),
            Some("from git")
        );
        assert!(fs::read_to_string(existing_dir.join("SKILL.md"))
            .unwrap()
            .contains("v2 git"));
    }

    #[test]
    fn skillssh_same_source_keep_existing_skips_write_and_overwrite_replaces_in_place() {
        let repo = test_repo();
        let central = write_skill_dir("market-skill");
        fs::write(central.join("SKILL.md"), "---\nname: market-skill\n---\nlocal v1\n").unwrap();
        let mut existing = sample_skill("market-orig", "market-skill", &central);
        existing.source_type = "skillssh".to_string();
        existing.source_ref = Some("acme/skills/market-skill".to_string());
        existing.source_ref_resolved = Some("https://github.com/acme/skills.git".to_string());
        existing.source_subpath = Some("skills/market-skill".to_string());
        repo.store.insert_skill(&existing).unwrap();

        let conflicts =
            check_skillssh_install_conflicts_internal(&repo.store, "acme/skills", "market-skill")
                .unwrap();
        assert_eq!(conflicts, vec!["market-skill".to_string()]);

        let checkout = repo._tmp.path().join("checkout");
        let skill_dir = checkout.join("skills").join("market-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: market-skill\ndescription: market v2\n---\nmarket v2\n",
        )
        .unwrap();
        init_test_git_repo(&checkout);

        // KeepExisting for same-source market skill MUST skip write and preserve local version!
        let (_, _, kept) = install_skillssh_from_checkout(
            &repo.store,
            "acme/skills",
            "market-skill",
            "https://github.com/acme/skills.git",
            &checkout,
            InstallConflictMode::KeepExisting,
        )
        .unwrap();
        assert_eq!(kept.overwritten, 0);
        assert_eq!(kept.installed, 0);
        assert_eq!(kept.skipped, 1);
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("local v1"));

        // Overwrite replaces in place and preserves orig skill.id.
        let (skill_id, _, overwritten) = install_skillssh_from_checkout(
            &repo.store,
            "acme/skills",
            "market-skill",
            "https://github.com/acme/skills.git",
            &checkout,
            InstallConflictMode::Overwrite,
        )
        .unwrap();
        assert_eq!(skill_id, "market-orig");
        assert_eq!(overwritten.overwritten, 1);
        assert!(fs::read_to_string(central.join("SKILL.md"))
            .unwrap()
            .contains("market v2"));
    }
}
