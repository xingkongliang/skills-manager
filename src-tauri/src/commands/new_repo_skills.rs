//! Skills a Git repository added after others were installed from it (#349).
//! The update check notes them, the app and the CLI name them, and nothing is
//! installed until the user picks some.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use super::skills::{git_source_from_skill, GitSkillSource};
use crate::core::{
    error::AppError,
    git_fetcher::SubtreeComparison,
    repo_lock::RepoLock,
    skill_store::{SkillRecord, SkillStore},
};

const SETTING: &str = "new_repo_skills";

/// Per repository URL, the directories noted and whether the user dismissed
/// them. A dismissed one stays, or a sibling still on an older revision would
/// bring it back with the next check.
type Noted = BTreeMap<String, BTreeMap<String, bool>>;

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct NewRepoSkills {
    /// What the install page takes.
    pub url: String,
    /// Skill directories, relative to the repository root.
    pub paths: Vec<String>,
}

fn read(store: &SkillStore) -> Result<Noted, AppError> {
    let raw = store.get_setting(SETTING).map_err(AppError::db)?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

fn write(store: &SkillStore, noted: &Noted) -> Result<(), AppError> {
    let raw = serde_json::to_string(noted).map_err(AppError::internal)?;
    store.set_setting(SETTING, &raw).map_err(AppError::db)
}

/// The URL that installs from the same branch, or `None` when no URL can say
/// it: only GitHub's `/tree/` form carries a branch.
fn install_url(source: &GitSkillSource) -> Option<String> {
    let Some(branch) = &source.branch else {
        return Some(source.clone_url.clone());
    };
    source
        .clone_url
        .starts_with("https://github.com/")
        .then(|| {
            let repo = source.clone_url.trim_end_matches(".git");
            format!("{repo}/tree/{branch}")
        })
}

/// Remember what a check found. Directories gone from the repository are
/// forgotten.
pub(super) fn note(
    store: &SkillStore,
    source: &GitSkillSource,
    comparison: &SubtreeComparison,
) -> Result<(), AppError> {
    let Some(url) = install_url(source) else {
        return Ok(());
    };
    let mut noted = read(store)?;
    let before = noted.get(&url).cloned().unwrap_or_default();
    let mut paths = before.clone();
    if let Some(skills) = &comparison.skills {
        paths.retain(|path, _| skills.contains(path));
    }
    for path in &comparison.new_skills {
        paths.entry(path.clone()).or_insert(false);
    }
    if paths == before {
        return Ok(());
    }
    noted.insert(url, paths);
    noted.retain(|_, paths| !paths.is_empty());
    write(store, &noted)
}

/// The noted skills the user has neither installed nor dismissed, for
/// repositories something is still installed from.
pub fn new_repo_skills(store: &SkillStore) -> Result<Vec<NewRepoSkills>, AppError> {
    let noted = read(store)?;
    if noted.is_empty() {
        return Ok(Vec::new());
    }
    let mut installed: HashMap<String, HashSet<String>> = HashMap::new();
    for skill in store.get_all_skills().map_err(AppError::db)? {
        let Ok(source) = git_source_from_skill(&skill) else {
            continue;
        };
        if let Some(url) = install_url(&source) {
            let subpath = source.subpath.unwrap_or_default().replace('\\', "/");
            installed.entry(url).or_default().insert(subpath);
        }
    }
    Ok(noted
        .into_iter()
        .filter_map(|(url, paths)| {
            let have = installed.get(&url)?;
            let paths: Vec<String> = paths
                .into_iter()
                .filter(|(path, dismissed)| !dismissed && !have.contains(path))
                .map(|(path, _)| path)
                .collect();
            (!paths.is_empty()).then_some(NewRepoSkills { url, paths })
        })
        .collect())
}

/// What `new` holds for the repository `skill` was installed from.
pub fn for_skill<'a>(new: &'a [NewRepoSkills], skill: &SkillRecord) -> &'a [String] {
    git_source_from_skill(skill)
        .ok()
        .and_then(|source| install_url(&source))
        .and_then(|url| new.iter().find(|repo| repo.url == url))
        .map_or(&[], |repo| repo.paths.as_slice())
}

/// `paths` are the ones the user was shown: a check may have noted more since.
pub(super) fn dismiss(store: &SkillStore, url: &str, paths: &[String]) -> Result<(), AppError> {
    // Checks write the same setting under this lock.
    let _lock = RepoLock::acquire_foreground("dismiss new skills").map_err(AppError::db)?;
    let mut noted = read(store)?;
    if let Some(known) = noted.get_mut(url) {
        for path in paths {
            known.entry(path.clone()).and_modify(|dismissed| *dismissed = true);
        }
    }
    write(store, &noted)
}

#[tauri::command]
pub async fn get_new_repo_skills(
    store: State<'_, Arc<SkillStore>>,
) -> Result<Vec<NewRepoSkills>, AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || new_repo_skills(&store)).await?
}

#[tauri::command]
pub async fn dismiss_new_repo_skills(
    url: String,
    paths: Vec<String>,
    store: State<'_, Arc<SkillStore>>,
) -> Result<(), AppError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || dismiss(&store, &url, &paths)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preview must look at the branch the skills were installed from, or
    /// say nothing.
    #[test]
    fn the_install_url_carries_the_branch_or_is_not_offered() {
        let url = |clone_url: &str, branch: Option<&str>| {
            install_url(&GitSkillSource {
                clone_url: clone_url.to_string(),
                branch: branch.map(str::to_string),
                subpath: None,
                locator_skill_id: None,
            })
        };
        let github = "https://github.com/o/r.git";
        assert_eq!(url(github, None).as_deref(), Some(github));
        assert_eq!(
            url(github, Some("dev")).as_deref(),
            Some("https://github.com/o/r/tree/dev")
        );
        assert_eq!(url("git@example.com:o/r.git", None).as_deref(), Some("git@example.com:o/r.git"));
        assert_eq!(url("git@example.com:o/r.git", Some("dev")), None);
    }
}
