use serde::Serialize;
use std::collections::{HashMap, HashSet};

use super::{
    scenario_service,
    error::AppError,
    skill_store::SkillStore,
    tool_adapters::{self, CustomToolDef, ToolCategory},
};

#[derive(Debug, Clone, Serialize)]
pub struct ToolInfo {
    pub key: String,
    pub display_name: String,
    pub installed: bool,
    pub skills_dir: String,
    pub enabled: bool,
    pub is_custom: bool,
    pub has_path_override: bool,
    pub project_relative_skills_dir: Option<String>,
    pub has_project_path_override: bool,
    pub category: ToolCategory,
    /// Icon key for custom agents (see `CustomToolDef::icon`). `None` for
    /// built-in tools, which are keyed by `key` instead.
    pub icon: Option<String>,
    /// Folders this agent reads besides `skills_dir`, such as the shared
    /// `~/.agents/skills` (#696).
    pub also_reads: Vec<String>,
    /// Other installed agents, disabled ones included, that read `skills_dir`.
    pub read_by: Vec<String>,
}

pub fn get_disabled_tools(store: &SkillStore) -> Vec<String> {
    store
        .get_setting("disabled_tools")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .unwrap_or_default()
}

pub fn get_tool_order(store: &SkillStore) -> Vec<String> {
    store
        .get_setting("tool_order")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .unwrap_or_default()
}

pub fn set_tool_order(store: &SkillStore, order: &[String]) -> Result<(), AppError> {
    let json = serde_json::to_string(order)
        .map_err(|e| AppError::internal(format!("Failed to serialize: {e}")))?;
    store.set_setting("tool_order", &json).map_err(AppError::db)
}

/// Agents in use (installed and enabled) first, in the order the user dragged
/// them into, then everything else. Agents without a dragged place go by name.
fn sort_tools(infos: &mut [ToolInfo], saved: &[String]) {
    infos.sort_by_cached_key(|info| {
        let in_use = info.installed && info.enabled;
        let place = saved.iter().position(|key| in_use && *key == info.key);
        (!in_use, place.unwrap_or(usize::MAX), info.display_name.to_lowercase())
    });
}

pub fn disabled_tools_set(store: &SkillStore) -> HashSet<String> {
    get_disabled_tools(store).into_iter().collect()
}

pub fn set_disabled_tools(store: &SkillStore, disabled: &[String]) -> Result<(), AppError> {
    let json = serde_json::to_string(disabled)
        .map_err(|e| AppError::internal(format!("Failed to serialize: {e}")))?;
    store
        .set_setting("disabled_tools", &json)
        .map_err(AppError::db)
}

pub fn get_custom_tool_paths(store: &SkillStore) -> HashMap<String, String> {
    tool_adapters::custom_tool_paths(store)
}

pub fn set_custom_tool_paths(
    store: &SkillStore,
    paths: &HashMap<String, String>,
) -> Result<(), AppError> {
    let json = serde_json::to_string(paths)
        .map_err(|e| AppError::internal(format!("Failed to serialize: {e}")))?;
    store
        .set_setting("custom_tool_paths", &json)
        .map_err(AppError::db)
}

pub fn get_custom_tool_project_paths(store: &SkillStore) -> HashMap<String, String> {
    tool_adapters::custom_tool_project_paths(store)
}

pub fn set_custom_tool_project_paths(
    store: &SkillStore,
    paths: &HashMap<String, String>,
) -> Result<(), AppError> {
    let json = serde_json::to_string(paths)
        .map_err(|e| AppError::internal(format!("Failed to serialize: {e}")))?;
    store
        .set_setting("custom_tool_project_paths", &json)
        .map_err(AppError::db)
}

pub fn get_custom_tools(store: &SkillStore) -> Vec<CustomToolDef> {
    tool_adapters::custom_tools(store)
}

pub fn set_custom_tools(store: &SkillStore, custom_tools: &[CustomToolDef]) -> Result<(), AppError> {
    let json = serde_json::to_string(custom_tools)
        .map_err(|e| AppError::internal(format!("Failed to serialize: {e}")))?;
    store
        .set_setting("custom_tools", &json)
        .map_err(AppError::db)
}

pub fn set_custom_tool_icon(
    store: &SkillStore,
    key: &str,
    icon: Option<String>,
) -> Result<(), AppError> {
    let mut customs = get_custom_tools(store);
    let tool = customs
        .iter_mut()
        .find(|ct| ct.key == key)
        .ok_or_else(|| AppError::not_found(format!("Unknown custom agent: {key}")))?;
    tool.icon = icon;
    set_custom_tools(store, &customs)
}

pub fn normalize_skills_dir_input(path: &str) -> Result<String, AppError> {
    let raw = path.trim();
    if raw.is_empty() {
        return Err(AppError::invalid_input("Path is required"));
    }

    let expanded = if raw == "~" {
        dirs::home_dir()
            .ok_or_else(|| AppError::internal("Cannot determine home directory"))?
            .to_string_lossy()
            .to_string()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        dirs::home_dir()
            .ok_or_else(|| AppError::internal("Cannot determine home directory"))?
            .join(rest)
            .to_string_lossy()
            .to_string()
    } else if !std::path::Path::new(raw).is_absolute() {
        return Err(AppError::invalid_input(
            "Skills path must be absolute (or start with ~/)",
        ));
    } else {
        raw.to_string()
    };

    Ok(expanded)
}

pub fn normalize_project_relative_skills_dir_input(path: &str) -> Result<Option<String>, AppError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let candidate = std::path::Path::new(trimmed);
    if candidate.is_absolute() {
        return Err(AppError::invalid_input(
            "Project skills path must be relative to the project root",
        ));
    }
    if candidate
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(AppError::invalid_input(
            "Project skills path cannot contain parent directory segments",
        ));
    }
    Ok(Some(trimmed.trim_matches('/').to_string()))
}

/// What to say about an agent key that does not exist. Names the keys that
/// would work: people and agents guess `claude` for `claude_code`.
pub fn unknown_agent(store: &SkillStore, key: &str) -> String {
    let installed: Vec<String> = list_tool_info(store)
        .into_iter()
        .filter(|info| info.installed)
        .map(|info| info.key)
        .collect();
    if installed.is_empty() {
        return format!("unknown agent: {key}");
    }
    format!("unknown agent: {key}. Installed agents: {}", installed.join(", "))
}

pub fn list_tool_info(store: &SkillStore) -> Vec<ToolInfo> {
    let disabled = disabled_tools_set(store);
    let project_overrides = get_custom_tool_project_paths(store);
    let custom_icons: HashMap<String, Option<String>> = get_custom_tools(store)
        .into_iter()
        .map(|ct| (ct.key, ct.icon))
        .collect();
    let adapters = tool_adapters::all_tool_adapters(store);
    let installed: Vec<_> = adapters.iter().filter(|a| a.is_installed()).cloned().collect();
    let mut infos: Vec<ToolInfo> = adapters
        .into_iter()
        .map(|adapter| ToolInfo {
            read_by: scenario_service::read_by(&installed, &adapter),
            key: adapter.key.clone(),
            display_name: adapter.display_name.clone(),
            installed: adapter.is_installed(),
            skills_dir: adapter.skills_dir().to_string_lossy().to_string(),
            enabled: !disabled.contains(&adapter.key),
            is_custom: adapter.is_custom,
            has_path_override: adapter.has_path_override(),
            project_relative_skills_dir: {
                let project_dir = adapter.project_relative_skills_dir();
                if project_dir.is_empty() {
                    None
                } else {
                    Some(project_dir.to_string())
                }
            },
            // Only built-in adapters have a default project path to reset back to;
            // custom tools clear their path instead of resetting.
            has_project_path_override: !adapter.is_custom
                && project_overrides.contains_key(&adapter.key),
            category: adapter.category,
            icon: custom_icons.get(&adapter.key).cloned().flatten(),
            also_reads: adapter
                .also_reads()
                .iter()
                .map(|dir| dir.to_string_lossy().to_string())
                .collect(),
        })
        .collect();

    sort_tools(&mut infos, &get_tool_order(store));
    infos
}

pub fn migrate_legacy_tool_keys(store: &SkillStore) -> Result<(), AppError> {
    const OLD_KEY: &str = "clawdbot";
    const NEW_KEY: &str = "openclaw";
    const LEGACY_OMP_KEY: &str = "omp_agent";

    let mut changed = false;

    let mut disabled = get_disabled_tools(store);
    if disabled.iter().any(|k| k == OLD_KEY) {
        for key in &mut disabled {
            if key == OLD_KEY {
                *key = NEW_KEY.to_string();
            }
        }
        disabled.sort();
        disabled.dedup();
        set_disabled_tools(store, &disabled)?;
        changed = true;
    }

    let mut custom_paths = get_custom_tool_paths(store);
    let mut custom_paths_changed = false;
    if let Some(old_path) = custom_paths.remove(OLD_KEY) {
        custom_paths.entry(NEW_KEY.to_string()).or_insert(old_path);
        custom_paths_changed = true;
        changed = true;
    }

    let mut custom_project_paths = get_custom_tool_project_paths(store);
    let mut custom_project_paths_changed = false;

    let mut custom_tools = get_custom_tools(store);
    let mut legacy_omp_skills_dir = None;
    let mut legacy_omp_project_path = None;
    let original_custom_tool_count = custom_tools.len();
    custom_tools.retain(|custom| {
        if custom.key != LEGACY_OMP_KEY {
            return true;
        }
        if legacy_omp_skills_dir.is_none() {
            legacy_omp_skills_dir = Some(custom.skills_dir.clone());
        }
        if legacy_omp_project_path.is_none() {
            legacy_omp_project_path = custom.project_relative_skills_dir.clone();
        }
        false
    });
    let mut custom_tools_changed = custom_tools.len() != original_custom_tool_count;
    if custom_tools_changed {
        changed = true;
        if let Some(skills_dir) = legacy_omp_skills_dir {
            if !custom_paths.contains_key(LEGACY_OMP_KEY) {
                custom_paths.insert(LEGACY_OMP_KEY.to_string(), skills_dir);
                custom_paths_changed = true;
            }
        }
        if let Some(project_path) = legacy_omp_project_path {
            if !custom_project_paths.contains_key(LEGACY_OMP_KEY) {
                custom_project_paths.insert(LEGACY_OMP_KEY.to_string(), project_path);
                custom_project_paths_changed = true;
            }
        }
    }

    if custom_tools.iter().any(|c| c.key == OLD_KEY) {
        let has_new = custom_tools.iter().any(|c| c.key == NEW_KEY);
        let mut migrated = Vec::with_capacity(custom_tools.len());
        let mut seen_keys = std::collections::HashSet::new();
        for mut custom in custom_tools {
            if custom.key == OLD_KEY {
                if has_new {
                    continue;
                }
                custom.key = NEW_KEY.to_string();
            }
            if seen_keys.insert(custom.key.clone()) {
                migrated.push(custom);
            }
        }
        custom_tools = migrated;
        custom_tools_changed = true;
        changed = true;
    }

    for value in custom_paths.values_mut() {
        if let Ok(normalized) = normalize_skills_dir_input(value) {
            if *value != normalized {
                *value = normalized;
                custom_paths_changed = true;
                changed = true;
            }
        }
    }

    for custom in &mut custom_tools {
        if let Ok(normalized) = normalize_skills_dir_input(&custom.skills_dir) {
            if custom.skills_dir != normalized {
                custom.skills_dir = normalized;
                custom_tools_changed = true;
            }
        }
    }

    if custom_paths_changed {
        set_custom_tool_paths(store, &custom_paths)?;
    }
    if custom_project_paths_changed {
        set_custom_tool_project_paths(store, &custom_project_paths)?;
        changed = true;
    }
    if custom_tools_changed {
        set_custom_tools(store, &custom_tools)?;
    }

    if changed || store.has_tool_key_references(OLD_KEY).map_err(AppError::db)? {
        store
            .remap_tool_key_references(OLD_KEY, NEW_KEY)
            .map_err(AppError::db)?;
    }
    if changed {
        log::info!("Migrated legacy tool settings");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;


    fn sorted(tools: &[(&str, bool, bool)], saved: &[&str]) -> Vec<String> {
        let mut infos: Vec<ToolInfo> = tools
            .iter()
            .map(|(name, installed, enabled)| ToolInfo {
                key: name.to_lowercase(),
                display_name: name.to_string(),
                installed: *installed,
                skills_dir: String::new(),
                enabled: *enabled,
                is_custom: false,
                has_path_override: false,
                project_relative_skills_dir: None,
                has_project_path_override: false,
                category: ToolCategory::Coding,
                icon: None,
                also_reads: vec![],
                read_by: vec![],
            })
            .collect();
        let saved: Vec<String> = saved.iter().map(|key| key.to_string()).collect();
        sort_tools(&mut infos, &saved);
        infos.into_iter().map(|info| info.display_name).collect()
    }

    #[test]
    fn agents_in_use_come_first_then_all_go_by_name() {
        let tools = [
            ("Zed", true, true),
            ("Goose", true, false),
            ("Amp", false, true),
            ("iFlow", true, true),
            ("Codex", true, true),
        ];
        assert_eq!(sorted(&tools, &[]), ["Codex", "iFlow", "Zed", "Amp", "Goose"]);
    }

    #[test]
    fn a_dragged_order_only_moves_agents_in_use() {
        let tools = [
            ("Codex", true, true),
            ("Zed", true, true),
            ("Claude", true, true),
            ("Amp", false, true),
            ("Goose", true, false),
        ];
        // Goose and Amp were dragged up while in use; Claude was enabled later.
        assert_eq!(
            sorted(&tools, &["goose", "zed", "codex", "amp"]),
            ["Zed", "Codex", "Claude", "Amp", "Goose"]
        );
    }

    #[test]
    fn migrates_custom_omp_agent_to_builtin_overrides() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let legacy_skills = tmp.path().join("legacy-skills");
        let explicit_skills = tmp.path().join("explicit-skills");

        set_custom_tools(
            &store,
            &[
                CustomToolDef {
                    key: "omp_agent".to_string(),
                    display_name: "Legacy Custom OMP".to_string(),
                    skills_dir: legacy_skills.to_string_lossy().into_owned(),
                    project_relative_skills_dir: Some(".legacy/skills".to_string()),
                    category: ToolCategory::Lobster,
                    icon: None,
                },
                CustomToolDef {
                    key: "custom_agent".to_string(),
                    display_name: "Custom Agent".to_string(),
                    skills_dir: tmp.path().join("custom-skills").to_string_lossy().into_owned(),
                    project_relative_skills_dir: Some(".custom/skills".to_string()),
                    category: ToolCategory::Lobster,
                    icon: None,
                },
            ],
        )
        .unwrap();

        migrate_legacy_tool_keys(&store).unwrap();

        let customs = get_custom_tools(&store);
        assert!(!customs.iter().any(|custom| custom.key == "omp_agent"));
        assert!(customs.iter().any(|custom| custom.key == "custom_agent"));

        let custom_paths = get_custom_tool_paths(&store);
        assert_eq!(custom_paths.get("omp_agent"), Some(&legacy_skills.to_string_lossy().into_owned()));

        let project_paths = get_custom_tool_project_paths(&store);
        assert_eq!(project_paths.get("omp_agent"), Some(&".legacy/skills".to_string()));

        set_custom_tools(
            &store,
            &[CustomToolDef {
                key: "omp_agent".to_string(),
                display_name: "Legacy Custom OMP".to_string(),
                skills_dir: legacy_skills.to_string_lossy().into_owned(),
                project_relative_skills_dir: Some(".legacy/skills".to_string()),
                category: ToolCategory::Lobster,
                icon: None,
            }],
        )
        .unwrap();
        set_custom_tool_paths(
            &store,
            &HashMap::from([(
                "omp_agent".to_string(),
                explicit_skills.to_string_lossy().into_owned(),
            )]),
        )
        .unwrap();
        set_custom_tool_project_paths(
            &store,
            &HashMap::from([(
                "omp_agent".to_string(),
                ".explicit/skills".to_string(),
            )]),
        )
        .unwrap();

        migrate_legacy_tool_keys(&store).unwrap();

        let customs = get_custom_tools(&store);
        assert!(!customs.iter().any(|custom| custom.key == "omp_agent"));

        let custom_paths = get_custom_tool_paths(&store);
        assert_eq!(custom_paths.get("omp_agent"), Some(&explicit_skills.to_string_lossy().into_owned()));

        let project_paths = get_custom_tool_project_paths(&store);
        assert_eq!(project_paths.get("omp_agent"), Some(&".explicit/skills".to_string()));
    }
}
