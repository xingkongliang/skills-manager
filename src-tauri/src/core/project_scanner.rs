use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{content_hash, skill_metadata};

/// Lightweight config describing where an agent keeps project-level skills.
#[derive(Debug, Clone)]
pub struct AgentSkillConfig {
    pub key: String,
    pub display_name: String,
    /// Relative path from project root to the skills directory (e.g. ".claude/skills").
    pub relative_skills_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSkillInfo {
    pub name: String,
    pub dir_name: String,
    #[serde(default)]
    pub relative_path: String,
    pub description: Option<String>,
    pub path: String,
    pub files: Vec<String>,
    pub enabled: bool,
    /// Agent key that owns this skill (e.g. "claude_code", "cursor").
    #[serde(default)]
    pub agent: String,
    /// Human-readable agent name (e.g. "Claude Code", "Cursor").
    #[serde(default)]
    pub agent_display_name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub in_center: bool,
    #[serde(default)]
    pub sync_status: String,
    #[serde(default)]
    pub center_skill_id: Option<String>,
    /// Set when the skill sits in a folder the agent also reads, such as the
    /// shared `~/.agents/skills`, rather than in its own (#696). Read-only.
    #[serde(default)]
    pub shared_from: Option<String>,
    #[serde(skip_serializing)]
    pub last_modified_at: Option<i64>,
    #[serde(skip_serializing)]
    pub content_hash: Option<String>,
}

/// What a skill directory held when this scan first read it, by its real path.
/// Links from several agents to one skill are common, and hashing reads every
/// file (#765).
type ScannedContent = HashMap<PathBuf, (String, Option<i64>)>;

/// Read skills from all configured agents' project-level skill directories.
pub fn read_project_skills(
    project_path: &Path,
    agent_configs: &[AgentSkillConfig],
) -> Vec<ProjectSkillInfo> {
    let mut skills = Vec::new();
    let mut scanned = ScannedContent::new();

    for config in agent_configs {
        let skills_dir = project_path.join(&config.relative_skills_dir);
        let disabled_dir = project_path.join(format!("{}-disabled", &config.relative_skills_dir));

        read_skills_from_dir(
            &skills_dir,
            true,
            &config.key,
            &config.display_name,
            &mut skills,
            &mut scanned,
            true,
        );
        read_skills_from_dir(
            &disabled_dir,
            false,
            &config.key,
            &config.display_name,
            &mut skills,
            &mut scanned,
            true,
        );
    }

    skills.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    skills
}

pub fn read_linked_workspace_skills(
    skills_root: &Path,
    disabled_root: Option<&Path>,
    agent_key: &str,
    agent_display_name: &str,
    recursive: bool,
) -> Vec<ProjectSkillInfo> {
    let mut skills = Vec::new();
    let mut scanned = ScannedContent::new();
    read_skills_from_dir(
        skills_root,
        true,
        agent_key,
        agent_display_name,
        &mut skills,
        &mut scanned,
        recursive,
    );
    if let Some(disabled_root) = disabled_root {
        read_skills_from_dir(
            disabled_root,
            false,
            agent_key,
            agent_display_name,
            &mut skills,
            &mut scanned,
            recursive,
        );
    }
    skills.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    skills
}

fn should_skip_dir(root: &Path, dir: &Path) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with('.') {
        return true;
    }

    // Ignore embedded plugin/cache bundle layouts such as:
    // <bundle>/<version>/skills/<skill>/SKILL.md
    // The workspace root itself may be named "skills", so only skip nested
    // container directories that introduce another "skills" subtree.
    dir != root && dir.join("skills").is_dir()
}

fn read_skills_from_dir(
    dir: &Path,
    enabled: bool,
    agent: &str,
    agent_display_name: &str,
    skills: &mut Vec<ProjectSkillInfo>,
    scanned: &mut ScannedContent,
    recursive: bool,
) {
    if !dir.is_dir() {
        return;
    }
    let mut visited = std::collections::HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(dir) {
        visited.insert(canon);
    }
    read_skills_from_dir_recursive(
        dir,
        dir,
        enabled,
        agent,
        agent_display_name,
        skills,
        scanned,
        &mut visited,
        recursive,
    );
}

fn read_skills_from_dir_recursive(
    root: &Path,
    current: &Path,
    enabled: bool,
    agent: &str,
    agent_display_name: &str,
    skills: &mut Vec<ProjectSkillInfo>,
    scanned: &mut ScannedContent,
    visited: &mut std::collections::HashSet<PathBuf>,
    recursive: bool,
) {
    let Ok(entries) = std::fs::read_dir(current) else {
        return;
    };

    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        if skill_metadata::is_valid_skill_dir(&path) {
            let dir_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let relative_path = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");

            let meta = skill_metadata::parse_skill_md(&path);
            let name = meta
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| dir_name.clone());

            let files = list_files(&path);

            // One recursive walk feeds both the content hash and the
            // last-modified time (#248). Previously this ran three separate
            // walks per skill: `hash_directory`, plus `latest_modified_millis`
            // which called `canonicalize()` on every node, so the workspace
            // scan cost scaled at ~3× the necessary syscalls per skill.
            let real_path = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let (content_hash, last_modified_at) = scanned
                .entry(real_path)
                .or_insert_with(|| {
                    let entries = content_hash::list_content_files(&path);
                    (
                        content_hash::hash_entries(&entries),
                        content_hash::latest_modified_ms(&entries),
                    )
                })
                .clone();

            skills.push(ProjectSkillInfo {
                name,
                dir_name: dir_name.clone(),
                relative_path,
                description: meta.description,
                path: path.to_string_lossy().to_string(),
                files,
                enabled,
                agent: agent.to_string(),
                agent_display_name: agent_display_name.to_string(),
                tags: Vec::new(),
                in_center: false,
                sync_status: "project_only".to_string(),
                center_skill_id: None,
                shared_from: None,
                last_modified_at,
                content_hash: Some(content_hash),
            });
            continue;
        }

        // Only check visited set before recursing into namespace dirs
        // to prevent symlink cycles. Skill dirs (above) are leaf nodes and
        // are allowed to alias the same canonical target.

        if !recursive || should_skip_dir(root, &path) {
            continue;
        }

        let canon = match std::fs::canonicalize(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        if !visited.insert(canon) {
            continue;
        }
        read_skills_from_dir_recursive(
            root,
            &path,
            enabled,
            agent,
            agent_display_name,
            skills,
            scanned,
            visited,
            recursive,
        );
    }
}

/// Scan a root directory for projects containing any agent's skills directory.
pub fn scan_projects_in_dir(
    root: &Path,
    max_depth: usize,
    agent_configs: &[AgentSkillConfig],
) -> Vec<String> {
    let mut results = Vec::new();
    scan_recursive(root, 0, max_depth, agent_configs, &mut results);
    results.sort();
    results
}

fn has_any_agent_skills(dir: &Path, agent_configs: &[AgentSkillConfig]) -> bool {
    agent_configs
        .iter()
        .any(|config| dir.join(&config.relative_skills_dir).is_dir())
}

fn scan_recursive(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    agent_configs: &[AgentSkillConfig],
    results: &mut Vec<String>,
) {
    if depth > max_depth {
        return;
    }

    if has_any_agent_skills(dir, agent_configs) {
        results.push(dir.to_string_lossy().to_string());
        return; // don't recurse into subdirectories of a matched project
    }

    if depth == max_depth {
        return;
    }

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            // Skip hidden directories and common non-project dirs
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with('.')
                || name == "node_modules"
                || name == "target"
                || name == "__pycache__"
            {
                continue;
            }
            scan_recursive(&path, depth + 1, max_depth, agent_configs, results);
        }
    }
}

fn list_files(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_file() {
                if let Some(name) = path.file_name() {
                    files.push(name.to_string_lossy().to_string());
                }
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::{read_linked_workspace_skills, read_project_skills, AgentSkillConfig};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn reads_nested_project_skills_recursively() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join(".hermes").join("skills");
        let nested_skill = root.join("research").join("web-search");
        fs::create_dir_all(&nested_skill).unwrap();
        fs::write(
            nested_skill.join("SKILL.md"),
            "---\nname: Web Search\ndescription: Nested skill\n---\n",
        )
        .unwrap();

        let configs = vec![AgentSkillConfig {
            key: "hermes".to_string(),
            display_name: "Hermes".to_string(),
            relative_skills_dir: ".hermes/skills".to_string(),
        }];

        let skills = read_project_skills(tmp.path(), &configs);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].dir_name, "web-search");
        assert_eq!(skills[0].relative_path, "research/web-search");
        assert_eq!(skills[0].name, "Web Search");
    }

    /// Links to one skill share its hash. A copy of the same name is a skill of
    /// its own, edits and all.
    #[cfg(unix)]
    #[test]
    fn linked_skills_share_a_hash_and_an_edited_copy_keeps_its_own() {
        let tmp = tempdir().unwrap();
        let library = tmp.path().join("library").join("demo");
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join("SKILL.md"), "# Library").unwrap();
        let project = tmp.path().join("project");
        let configs: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|key| AgentSkillConfig {
                key: key.to_string(),
                display_name: key.to_string(),
                relative_skills_dir: format!(".{key}/skills"),
            })
            .collect();
        for config in &configs {
            fs::create_dir_all(project.join(&config.relative_skills_dir)).unwrap();
        }
        for key in ["a", "c"] {
            let link = project.join(format!(".{key}/skills/demo"));
            std::os::unix::fs::symlink(&library, link).unwrap();
        }
        let copy = project.join(".b/skills/demo");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("SKILL.md"), "# Edited").unwrap();

        let files_read = || super::content_hash::FILES_READ.with(|count| count.get());
        let before = files_read();
        let skills = read_project_skills(&project, &configs);
        assert_eq!(files_read() - before, 2, "one library file, one edited copy");

        let hash = |dir: &std::path::Path| Some(super::content_hash::hash_directory(dir).unwrap());
        let mut found: Vec<_> = skills
            .into_iter()
            .map(|skill| (skill.agent, skill.content_hash))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("a".to_string(), hash(&library)),
                ("b".to_string(), hash(&copy)),
                ("c".to_string(), hash(&library)),
            ]
        );
    }

    #[test]
    fn prefers_skill_dir_over_namespace_parent_dir() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join(".hermes").join("skills");
        let namespace = root.join("research");
        let nested_skill = namespace.join("web-search");
        fs::create_dir_all(&nested_skill).unwrap();
        fs::write(namespace.join("notes.txt"), "namespace").unwrap();
        fs::write(nested_skill.join("SKILL.md"), "# Nested").unwrap();

        let configs = vec![AgentSkillConfig {
            key: "hermes".to_string(),
            display_name: "Hermes".to_string(),
            relative_skills_dir: ".hermes/skills".to_string(),
        }];

        let skills = read_project_skills(tmp.path(), &configs);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].relative_path, "research/web-search");
    }

    #[test]
    fn linked_workspace_skips_hidden_dirs_and_embedded_bundle_skills() {
        let tmp = tempdir().unwrap();
        let skills_root = tmp.path().join("skills");
        let disabled_root = tmp.path().join("skills-disabled");

        let top_level_skill = skills_root.join("understand");
        fs::create_dir_all(&top_level_skill).unwrap();
        fs::write(
            top_level_skill.join("SKILL.md"),
            "---\nname: understand\n---\n",
        )
        .unwrap();

        let hidden_skill = skills_root
            .join(".claude")
            .join("skills")
            .join("hidden-skill");
        fs::create_dir_all(&hidden_skill).unwrap();
        fs::write(
            hidden_skill.join("SKILL.md"),
            "---\nname: hidden-skill\n---\n",
        )
        .unwrap();

        let embedded_enabled = skills_root
            .join("understand-anything")
            .join("understand-anything")
            .join("311f2ad1aca5")
            .join("skills")
            .join("understand");
        fs::create_dir_all(&embedded_enabled).unwrap();
        fs::write(
            embedded_enabled.join("SKILL.md"),
            "---\nname: understand\n---\n",
        )
        .unwrap();

        let disabled_skill = disabled_root.join("understand-diff");
        fs::create_dir_all(&disabled_skill).unwrap();
        fs::write(
            disabled_skill.join("SKILL.md"),
            "---\nname: understand-diff\n---\n",
        )
        .unwrap();

        let embedded_disabled = disabled_root
            .join("claude-plugins-official")
            .join("superpowers")
            .join("5.0.7")
            .join("skills")
            .join("brainstorming");
        fs::create_dir_all(&embedded_disabled).unwrap();
        fs::write(
            embedded_disabled.join("SKILL.md"),
            "---\nname: brainstorming\n---\n",
        )
        .unwrap();

        let skills = read_linked_workspace_skills(
            &skills_root,
            Some(&disabled_root),
            "linked",
            "Linked",
            true,
        );

        let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, vec!["understand", "understand-diff"]);
        assert_eq!(
            skills
                .iter()
                .filter(|skill| skill.name == "understand")
                .count(),
            1
        );
        assert!(skills
            .iter()
            .any(|skill| skill.name == "understand" && skill.enabled));
        assert!(skills
            .iter()
            .any(|skill| skill.name == "understand-diff" && !skill.enabled));
    }

    #[test]
    fn linked_workspace_flat_scan_ignores_nested_skills() {
        let tmp = tempdir().unwrap();
        let skills_root = tmp.path().join("skills");

        let top_level_skill = skills_root.join("codex-tool");
        fs::create_dir_all(&top_level_skill).unwrap();
        fs::write(
            top_level_skill.join("SKILL.md"),
            "---\nname: codex-tool\n---\n",
        )
        .unwrap();

        let nested_skill = skills_root.join("vendor").join("nested-tool");
        fs::create_dir_all(&nested_skill).unwrap();
        fs::write(
            nested_skill.join("SKILL.md"),
            "---\nname: nested-tool\n---\n",
        )
        .unwrap();

        let skills = read_linked_workspace_skills(&skills_root, None, "codex", "Codex", false);

        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "codex-tool");
    }
}
