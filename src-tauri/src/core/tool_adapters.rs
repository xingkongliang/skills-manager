use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Vendors whose Windows state lives at `%LOCALAPPDATA%\<vendor>` rather than
/// `~/.<vendor>`. See [`ToolAdapter::data_local_candidate`].
const WINDOWS_DATA_LOCAL_VENDORS: &[&str] = &["hermes"];

/// Top-level grouping for sidebar/overview display. Does not affect skill
/// deployment, sync, or any other backend behavior — purely a UI taxonomy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolCategory {
    /// Coding agents (Claude Code, Cursor, Codex, etc.). The default.
    #[default]
    Coding,
    /// Lobster-class personal AI assistants (OpenClaw ecosystem, Hermes Agent).
    Lobster,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolAdapter {
    pub key: String,
    pub display_name: String,
    pub relative_skills_dir: String,
    pub relative_detect_dir: String,
    /// Further home-relative paths whose presence also marks the tool as installed,
    /// for tools whose variants leave different footprints (e.g. a CLI-only install).
    pub additional_detect_dirs: Vec<String>,
    /// Additional directories to scan for skills (e.g. plugin/marketplace dirs).
    /// These are only used for discovery, not for deployment.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_scan_dirs: Vec<String>,
    /// When set, overrides the computed skills_dir with this absolute path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_skills_dir: Option<String>,
    /// Whether this is a user-defined custom agent (not built-in).
    #[serde(default)]
    pub is_custom: bool,
    /// When true, scan the skills directory recursively for skill directories
    /// (directories containing SKILL.md) instead of treating immediate children as skills.
    /// Used by tools with nested category directories (e.g., Hermes Agent).
    #[serde(default)]
    pub recursive_scan: bool,
    /// Optional override for the project-level skills path. When `None`, the
    /// project-level path falls back to `relative_skills_dir`. Used by tools
    /// like OpenCode where the global path (`~/.config/opencode/skills`)
    /// differs from the project path (`.opencode/skills`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_relative_skills_dir: Option<String>,
    /// UI grouping. See [`ToolCategory`].
    #[serde(default)]
    pub category: ToolCategory,
}

/// Serializable custom tool definition stored in settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomToolDef {
    pub key: String,
    pub display_name: String,
    pub skills_dir: String,
    #[serde(default)]
    pub project_relative_skills_dir: Option<String>,
    #[serde(default)]
    pub category: ToolCategory,
    /// Key into the bundled agent icon set (see `src/lib/agentIcons.ts`),
    /// e.g. "cursor". `None` falls back to the generic globe icon.
    #[serde(default)]
    pub icon: Option<String>,
}

impl ToolAdapter {
    fn home() -> PathBuf {
        dirs::home_dir().expect("Cannot determine home directory")
    }

    fn candidate_paths(relative: &str) -> Vec<PathBuf> {
        // The platform data dir only matters on Windows; elsewhere it is
        // `~/.local/share`, where none of these tools live.
        let data_local_dir = if cfg!(windows) {
            dirs::data_local_dir()
        } else {
            None
        };
        Self::candidate_paths_in(
            relative,
            &Self::home(),
            dirs::config_dir().as_deref(),
            data_local_dir.as_deref(),
        )
    }

    /// Vendors that root their state at `%LOCALAPPDATA%\<vendor>` on Windows
    /// instead of `~/.<vendor>`. `~/.hermes` beside a real install is a legacy
    /// leftover, so the platform data dir has to win when both exist.
    fn data_local_candidate(relative: &str, data_local_dir: Option<&Path>) -> Option<PathBuf> {
        let data_local_dir = data_local_dir?;
        let mut parts = relative.splitn(2, '/');
        let vendor = parts.next()?.strip_prefix('.')?;
        let rest = parts.next().unwrap_or("");
        if !WINDOWS_DATA_LOCAL_VENDORS.contains(&vendor) {
            return None;
        }
        let base = data_local_dir.join(vendor);
        if rest.is_empty() {
            return Some(base);
        }
        Some(base.join(rest))
    }

    /// Pure form of [`Self::candidate_paths`] so the ordering rules can be
    /// tested without reading the environment.
    fn candidate_paths_in(
        relative: &str,
        home: &Path,
        config_dir: Option<&Path>,
        data_local_dir: Option<&Path>,
    ) -> Vec<PathBuf> {
        let mut candidates = Vec::new();

        if let Some(path) = Self::data_local_candidate(relative, data_local_dir) {
            candidates.push(path);
        }

        candidates.push(home.join(relative));

        if let Some(suffix) = relative.strip_prefix(".config/") {
            if let Some(config_dir) = config_dir {
                let config_path = config_dir.join(suffix);
                if !candidates.contains(&config_path) {
                    candidates.push(config_path);
                }
            }
        }

        candidates
    }

    fn select_existing_or_default(paths: &[PathBuf]) -> PathBuf {
        paths
            .iter()
            .find(|path| path.exists())
            .cloned()
            .unwrap_or_else(|| paths[0].clone())
    }

    pub fn skills_dir(&self) -> PathBuf {
        if let Some(ref abs) = self.override_skills_dir {
            return PathBuf::from(abs);
        }
        let candidates = Self::candidate_paths(&self.relative_skills_dir);
        Self::select_existing_or_default(&candidates)
    }

    /// Project-relative skills path used when scanning workspaces. Falls back
    /// to `relative_skills_dir` when no project-specific override is set.
    pub fn project_relative_skills_dir(&self) -> &str {
        self.project_relative_skills_dir
            .as_deref()
            .unwrap_or(&self.relative_skills_dir)
    }

    /// Returns all directories to scan for skills: the primary skills_dir plus any additional scan dirs.
    pub fn all_scan_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.skills_dir()];
        for c in self.additional_existing_scan_dirs() {
            if !dirs.contains(&c) {
                dirs.push(c);
            }
        }
        dirs
    }

    /// Returns the existing additional discovery roots for this adapter.
    pub fn additional_existing_scan_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        for rel in &self.additional_scan_dirs {
            let candidates = Self::candidate_paths(rel);
            for c in candidates {
                if c.exists() && !dirs.contains(&c) {
                    dirs.push(c);
                }
            }
        }
        dirs
    }

    /// The existing folders this agent reads besides its own (#696).
    pub fn also_reads(&self) -> Vec<PathBuf> {
        let real = |dir: &PathBuf| dunce::canonicalize(dir).unwrap_or_else(|_| dir.clone());
        let mut seen = vec![real(&self.skills_dir())];
        let mut dirs = self.additional_existing_scan_dirs();
        dirs.retain(|dir| {
            let dir = real(dir);
            let new = !seen.contains(&dir);
            seen.push(dir);
            new
        });
        dirs
    }

    pub fn is_installed(&self) -> bool {
        // Product decision: when users explicitly provide a skills path (override/custom),
        // we treat the tool as available so sync can proceed without probing vendor install state.
        if self.is_custom || self.override_skills_dir.is_some() {
            return true;
        }
        std::iter::once(&self.relative_detect_dir)
            .chain(&self.additional_detect_dirs)
            .flat_map(|rel| Self::candidate_paths(rel))
            .any(|path| path.exists())
    }

    /// Whether this adapter's skills_dir has been overridden from the default.
    pub fn has_path_override(&self) -> bool {
        self.override_skills_dir.is_some()
    }
}

pub fn default_tool_adapters() -> Vec<ToolAdapter> {
    vec![
        ToolAdapter {
            key: "cursor".into(),
            display_name: "Grok Build".into(),
            relative_skills_dir: ".cursor/skills".into(),
            relative_detect_dir: ".cursor".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "claude_code".into(),
            display_name: "Claude Code".into(),
            relative_skills_dir: ".claude/skills".into(),
            relative_detect_dir: ".claude".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // oh-my-pi (omp) reads native skills from asymmetric paths: the
            // user-level scan is `~/.omp/agent/skills` (the active profile's
            // agent dir), while the project-level scan walks up for
            // `<repo>/.omp/skills` (no `agent` segment). See the `native`
            // provider in oh-my-pi `discovery/builtin.ts`.
            key: "omp_agent".into(),
            display_name: "OMP Agent".into(),
            relative_skills_dir: ".omp/agent/skills".into(),
            relative_detect_dir: ".omp/agent".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".omp/skills".into()),
        },
        ToolAdapter {
            // Codex CLI reads user-level skills from `~/.codex/skills/` and
            // project-level skills from `<repo>/.codex/skills/`. The shared
            // `~/.agents/skills` location is kept as a discovery fallback so
            // skills synced there by other adapters (or by older skills-manager
            // versions that deployed Codex there by mistake) still surface in
            // the Codex tab.
            //
            // Note: `AGENT_SKILLS_PATH` (openai/codex#13074) is a proposed
            // env var that would let Codex load from `<custom>/.agents/skills`;
            // until it ships, `.codex/skills` is the only path Codex CLI
            // actually reads.
            key: "codex".into(),
            display_name: "Codex".into(),
            relative_skills_dir: ".codex/skills".into(),
            relative_detect_dir: ".codex".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // Grok reads user-level skills from `~/.grok/skills/` and
            // project-level skills from `<repo>/.grok/skills/`.
            // See https://docs.x.ai/build/features/skills-plugins-marketplaces
            key: "grok".into(),
            display_name: "Grok Build CLI".into(),
            relative_skills_dir: ".grok/skills".into(),
            relative_detect_dir: ".grok".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // OpenCode also reads `~/.agents/skills`, and the folder of that
            // name in a project (https://opencode.ai/docs/skills/). Discovery
            // only: deployments land in its own folder.
            key: "opencode".into(),
            display_name: "OpenCode".into(),
            relative_skills_dir: ".config/opencode/skills".into(),
            relative_detect_dir: ".config/opencode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".opencode/skills".into()),
        },
        ToolAdapter {
            // Antigravity (App / CLI / IDE) reads user-level skills from
            // `~/.gemini/config/skills/` and workspace skills from
            // `<workspace>/.agents/skills/`. `~/.gemini/antigravity/` is only
            // the runtime appDataDir (brain/, scratch/, builtin/); the global
            // skills there are legacy and no longer deployed to.
            // See https://antigravity.google/docs/skills
            key: "antigravity".into(),
            display_name: "Antigravity".into(),
            relative_skills_dir: ".gemini/config/skills".into(),
            relative_detect_dir: ".gemini/antigravity".into(),
            additional_detect_dirs: vec![".gemini/antigravity-cli".into()],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".agents/skills".into()),
        },
        ToolAdapter {
            key: "amp".into(),
            display_name: "Amp".into(),
            relative_skills_dir: ".config/agents/skills".into(),
            relative_detect_dir: ".config/agents".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "kilo_code".into(),
            display_name: "Kilo Code".into(),
            relative_skills_dir: ".kilocode/skills".into(),
            relative_detect_dir: ".kilocode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "roo_code".into(),
            display_name: "Roo Code".into(),
            relative_skills_dir: ".roo/skills".into(),
            relative_detect_dir: ".roo".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "goose".into(),
            display_name: "Goose".into(),
            relative_skills_dir: ".config/goose/skills".into(),
            relative_detect_dir: ".config/goose".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "gemini_cli".into(),
            display_name: "Gemini CLI".into(),
            relative_skills_dir: ".gemini/skills".into(),
            relative_detect_dir: ".gemini".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "github_copilot".into(),
            display_name: "GitHub Copilot".into(),
            relative_skills_dir: ".copilot/skills".into(),
            relative_detect_dir: ".copilot".into(),
            additional_detect_dirs: vec![],
            // GitHub Copilot now reads skills from the unified `~/.agents/skills` location too.
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "openclaw".into(),
            display_name: "OpenClaw".into(),
            relative_skills_dir: ".openclaw/skills".into(),
            relative_detect_dir: ".openclaw".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "droid".into(),
            display_name: "Droid".into(),
            relative_skills_dir: ".factory/skills".into(),
            relative_detect_dir: ".factory".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "windsurf".into(),
            display_name: "Windsurf".into(),
            relative_skills_dir: ".codeium/windsurf/skills".into(),
            relative_detect_dir: ".codeium/windsurf".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "trae".into(),
            display_name: "TRAE IDE".into(),
            relative_skills_dir: ".trae/skills".into(),
            relative_detect_dir: ".trae".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "cline".into(),
            display_name: "Cline".into(),
            relative_skills_dir: ".agents/skills".into(),
            relative_detect_dir: ".cline".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "deepagents".into(),
            display_name: "Deep Agents".into(),
            relative_skills_dir: ".deepagents/agent/skills".into(),
            relative_detect_dir: ".deepagents".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "firebender".into(),
            display_name: "Firebender".into(),
            relative_skills_dir: ".firebender/skills".into(),
            relative_detect_dir: ".firebender".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "kimi".into(),
            display_name: "Kimi Code CLI".into(),
            relative_skills_dir: ".kimi-code/skills".into(),
            relative_detect_dir: ".kimi-code".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".kimi-code/skills".into()),
        },
        ToolAdapter {
            key: "replit".into(),
            display_name: "Replit".into(),
            relative_skills_dir: ".config/agents/skills".into(),
            relative_detect_dir: ".replit".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "warp".into(),
            display_name: "Warp".into(),
            relative_skills_dir: ".agents/skills".into(),
            relative_detect_dir: ".warp".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "augment".into(),
            display_name: "Augment".into(),
            relative_skills_dir: ".augment/skills".into(),
            relative_detect_dir: ".augment".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "bob".into(),
            display_name: "IBM Bob".into(),
            relative_skills_dir: ".bob/skills".into(),
            relative_detect_dir: ".bob".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "codebuddy".into(),
            display_name: "CodeBuddy".into(),
            relative_skills_dir: ".codebuddy/skills".into(),
            relative_detect_dir: ".codebuddy".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "command_code".into(),
            display_name: "Command Code".into(),
            relative_skills_dir: ".commandcode/skills".into(),
            relative_detect_dir: ".commandcode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "continue".into(),
            display_name: "Continue".into(),
            relative_skills_dir: ".continue/skills".into(),
            relative_detect_dir: ".continue".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "cortex".into(),
            display_name: "Cortex Code".into(),
            relative_skills_dir: ".snowflake/cortex/skills".into(),
            relative_detect_dir: ".snowflake/cortex".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "crush".into(),
            display_name: "Crush".into(),
            relative_skills_dir: ".config/crush/skills".into(),
            relative_detect_dir: ".config/crush".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "iflow".into(),
            display_name: "iFlow CLI".into(),
            relative_skills_dir: ".iflow/skills".into(),
            relative_detect_dir: ".iflow".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "junie".into(),
            display_name: "Junie".into(),
            relative_skills_dir: ".junie/skills".into(),
            relative_detect_dir: ".junie".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "kiro".into(),
            display_name: "Kiro CLI".into(),
            relative_skills_dir: ".kiro/skills".into(),
            relative_detect_dir: ".kiro".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "kode".into(),
            display_name: "Kode".into(),
            relative_skills_dir: ".kode/skills".into(),
            relative_detect_dir: ".kode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "mcpjam".into(),
            display_name: "MCPJam".into(),
            relative_skills_dir: ".mcpjam/skills".into(),
            relative_detect_dir: ".mcpjam".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "mistral_vibe".into(),
            display_name: "Mistral Vibe".into(),
            relative_skills_dir: ".vibe/skills".into(),
            relative_detect_dir: ".vibe".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "mux".into(),
            display_name: "Mux".into(),
            relative_skills_dir: ".mux/skills".into(),
            relative_detect_dir: ".mux".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "neovate".into(),
            display_name: "Neovate".into(),
            relative_skills_dir: ".neovate/skills".into(),
            relative_detect_dir: ".neovate".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "openhands".into(),
            display_name: "OpenHands".into(),
            relative_skills_dir: ".openhands/skills".into(),
            relative_detect_dir: ".openhands".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // Pi loads user-level skills from `~/.pi/agent/skills/` (note the
            // `agent` segment) and project-level skills from `<repo>/.pi/skills/`
            // (no `agent` segment) — the same split as its oh-my-pi fork above.
            // `~/.agents/skills` is a second user-level root Pi reads, kept here
            // as a discovery fallback so skills deployed there for Codex/Copilot
            // still surface in the Pi tab. See pi-coding-agent `docs/skills.md`.
            key: "pi".into(),
            display_name: "Pi".into(),
            relative_skills_dir: ".pi/agent/skills".into(),
            relative_detect_dir: ".pi/agent".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".pi/skills".into()),
        },
        ToolAdapter {
            key: "pochi".into(),
            display_name: "Pochi".into(),
            relative_skills_dir: ".pochi/skills".into(),
            relative_detect_dir: ".pochi".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "qoder".into(),
            display_name: "Qoder".into(),
            relative_skills_dir: ".qoder/skills".into(),
            relative_detect_dir: ".qoder".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "qwen_code".into(),
            display_name: "Qwen Code".into(),
            relative_skills_dir: ".qwen/skills".into(),
            relative_detect_dir: ".qwen".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "trae_cn".into(),
            display_name: "TRAE CN".into(),
            relative_skills_dir: ".trae-cn/skills".into(),
            relative_detect_dir: ".trae-cn".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            // https://docs.trae.cn/solo_skills: project skills are read from
            // `.trae/skills`; only the global directory is `~/.trae-cn/skills`.
            project_relative_skills_dir: Some(".trae/skills".into()),
        },
        ToolAdapter {
            key: "zencoder".into(),
            display_name: "Zencoder".into(),
            relative_skills_dir: ".zencoder/skills".into(),
            relative_detect_dir: ".zencoder".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "rovo".into(),
            display_name: "Rovo CLI".into(),
            relative_skills_dir: ".rovo/skills".into(),
            relative_detect_dir: ".rovo".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            // Only personal skills are documented. Allow an explicit project override.
            project_relative_skills_dir: Some(String::new()),
        },
        ToolAdapter {
            key: "zcode".into(),
            display_name: "ZCode".into(),
            relative_skills_dir: ".zcode/skills".into(),
            relative_detect_dir: ".zcode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // 华为 CodeArts Doer (CodeArts 智能体). User-level skills live in
            // `~/.codeartsdoer/skills`; every workspace keeps its own
            // `.codeartsdoer/skills` folder (next to a `ProjectSkillStatus.txt`
            // marker) — that project folder is what scans/discovery look for.
            key: "codeartsdoer".into(),
            display_name: "CodeArts Doer".into(),
            relative_skills_dir: ".codeartsdoer/skills".into(),
            relative_detect_dir: ".codeartsdoer".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".codeartsdoer/skills".into()),
        },
        ToolAdapter {
            key: "adal".into(),
            display_name: "AdaL".into(),
            relative_skills_dir: ".adal/skills".into(),
            relative_detect_dir: ".adal".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "hermes".into(),
            display_name: "Hermes Agent".into(),
            relative_skills_dir: ".hermes/skills".into(),
            relative_detect_dir: ".hermes".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: true,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "qclaw".into(),
            display_name: "QClaw".into(),
            relative_skills_dir: ".qclaw/skills".into(),
            relative_detect_dir: ".qclaw".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "easyclaw".into(),
            display_name: "EasyClaw".into(),
            relative_skills_dir: ".easyclaw/skills".into(),
            relative_detect_dir: ".easyclaw".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            key: "autoclaw".into(),
            display_name: "AutoClaw".into(),
            relative_skills_dir: ".openclaw-autoclaw/skills".into(),
            relative_detect_dir: ".openclaw-autoclaw".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // WorkBuddy ships two editions with separate data directories, and
            // the directory name *is* the edition: the app reports `overseas`
            // when its config directory contains `workbuddy-ai` and `cn`
            // otherwise. This adapter is the domestic edition, whose user
            // skills live under `~/.workbuddy/` — still the path its
            // Chinese-language documentation describes. The overseas edition
            // is `workbuddy_overseas` below.
            //
            // `skills-marketplace/` is a different thing: a vendor cache that
            // `BuiltinSkillMarketplaceUpdater` wipes and re-extracts wholesale
            // on every marketplace version bump, so anything deployed under it
            // is destroyed on the next update.
            key: "workbuddy".into(),
            display_name: "WorkBuddy".into(),
            relative_skills_dir: ".workbuddy/skills".into(),
            relative_detect_dir: ".workbuddy".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // The overseas edition keeps its data directory in
            // `~/.workbuddy-ai/` and reads user skills from `skills/` beneath
            // it. Deploying to the domestic path instead fails silently: the
            // app reports nothing and the skill never loads (#587).
            //
            // `~/.workbuddy/` also exists on these machines — the app keeps
            // writing its device id and logs there — so the domestic adapter
            // above still reports as detected. The path shown for each agent is
            // what tells the two apart.
            key: "workbuddy_overseas".into(),
            display_name: "WorkBuddy AI".into(),
            relative_skills_dir: ".workbuddy-ai/skills".into(),
            relative_detect_dir: ".workbuddy-ai".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Lobster,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // DeepSeek Harness resolves its home as `$DSH_HOME` or `~/.dsh`
            // (`packages/util/home-paths/src/index.ts`) and scans `skills`
            // beneath it, so the deploy target is `~/.dsh/skills`.
            //
            // It also reads the shared `~/.agents/skills` root (`$DSH_AGENTS_HOME`
            // or `~/.agents`) — discovery only, like Codex and Copilot, so a
            // deployment lands in its own directory and cannot be mistaken for
            // another agent's.
            //
            // Project roots are `<project>/.dsh/skills` and
            // `<project>/.agents/skills`; the former is the higher-ranked of the
            // two and matches the global path, so no project override is needed.
            // Verified against `packages/skill/skill-filesystem/src/index.ts`
            // rather than the README alone.
            key: "deepseek_harness".into(),
            display_name: "DeepSeek Harness".into(),
            relative_skills_dir: ".dsh/skills".into(),
            relative_detect_dir: ".dsh".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // The GitLab Duo CLI (launched as `glab duo cli`) resolves its
            // config home to `%APPDATA%\GitLab\duo` on Windows,
            // `$GLAB_CONFIG_DIR` or `$XDG_CONFIG_HOME/gitlab/duo` when either
            // is set (GLAB_CONFIG_DIR wins), and `~/.gitlab/duo` otherwise --
            // then scans `skills` beneath it.
            //
            // Adapters resolve paths from the home directory and read no env
            // vars, so `~/.gitlab/duo/skills` is right on Linux and macOS at
            // their defaults and nowhere else. THREE cases need a manual path
            // override, Windows included: there the real location is
            // `%APPDATA%\GitLab\duo`, not `%USERPROFILE%\.gitlab\duo`, so
            // `is_installed()` finds nothing and Duo shows as not installed.
            // Covering that properly needs per-platform adapter paths, which
            // no adapter has today -- tracked separately, do not bolt a
            // GitLab-shaped special case into `candidate_paths`.
            //
            // Duo also reads the shared `~/.agents/skills` root -- the location
            // `glab skills install --global` writes to. Discovery only, like
            // Codex and Copilot, so a deployment lands in Duo's own directory
            // and cannot be mistaken for another agent's. This one *is* right
            // on all three platforms: the shared root is `%USERPROFILE%\.agents\skills`
            // on Windows, which is what resolving from the home dir already gives.
            //
            // Its project-level roots are `<repo>/.agents/skills` and
            // `<repo>/skills`. The bare `skills` variant would claim any
            // unrelated directory of that name in a workspace, so the project
            // target is the spec-compliant `.agents/skills`.
            //
            // Paths verified by reading the `AgentSkillsResolver` in the
            // bundled Duo CLI binary, not the documentation.
            key: "gitlab_duo".into(),
            display_name: "GitLab Duo".into(),
            relative_skills_dir: ".gitlab/duo/skills".into(),
            relative_detect_dir: ".gitlab/duo".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: Some(".agents/skills".into()),
        },
        ToolAdapter {
            // MiniMax Code is an Electron GUI over a bundled local runtime
            // (v3.1.4). Its own skill roots are `~/.minimax/skills` at user
            // level and `<repo>/.minimax/skills` at workspace level — the same
            // relative path, so no project override is needed.
            //
            // One place the two models disagree. The runtime scans
            // `.minimax/skills` in the directory it opened and in every ancestor
            // up to the git root; this app writes into each registered project's
            // own root. They agree when the project root is the repo MiniMax
            // opens. If the app's project is a *subdirectory* of that repo, the
            // runtime started at the repo root never walks down into it.
            //
            // Two directories next to the native root are deliberately not
            // scanned. `~/.minimax/.builtin-skills` is re-seeded from the
            // skills bundled with the app on every start, so anything deployed
            // there would be managed and then silently overwritten.
            // `~/.mavis` is the pre-rename data dir; the app keeps it as a
            // compatibility symlink to `~/.minimax`, so scanning it would list
            // every skill twice.
            //
            // The runtime also reads the shared `~/.agents/skills` root when
            // `skills.external` is on (the default), and warns when one skill
            // appears under two roots. It is listed for discovery only, like
            // `codex`, `github_copilot`, `pi`, `deepseek_harness` and
            // `gitlab_duo`; deployments still land in `.minimax/skills`. The
            // two other compatibility roots it reads, `~/.claude/skills` and
            // `~/.codex/skills`, stay out: those are other agents' private
            // roots, not a shared one.
            //
            // Detection is the data dir, like every other adapter, which means
            // "the app has been launched once", not "the app is installed".
            // Windows needs no platform branch: the macOS and Windows builds
            // share the data-dir code (`os.homedir()/.minimax`, no `%APPDATA%`),
            // so the Windows root is `%USERPROFILE%\.minimax\skills`.
            //
            // Paths verified by reading the bundled runtime's skill-root
            // resolver in both the macOS and the Windows 3.1.4 builds, not the
            // documentation.
            key: "minimax_code".into(),
            display_name: "MiniMax Code".into(),
            relative_skills_dir: ".minimax/skills".into(),
            relative_detect_dir: ".minimax".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![".agents/skills".into()],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
        ToolAdapter {
            // Freebuff CLI (`npm install -g freebuff`) loads skills from both
            // the shared `.agents/skills` root and the Claude-compatible
            // `.claude/skills` root, globally (`~/.agents/skills`,
            // `~/.claude/skills`) and per project (`<repo>/.agents/skills`,
            // `<repo>/.claude/skills`). `.agents/skills` wins on a name clash
            // and is the cross-agent standard, so that is the deploy target
            // for both levels; `.claude/skills` is Claude Code's private root
            // and is not scanned here. See Freebuff's `sdk/src/skills/load-skills.ts`.
            //
            // Detection keys off the CLI config dir
            // (`~/.config/manicode`, or `FREEBUFF_CONFIG_DIR`), which the CLI
            // resolves from the home directory on every platform — no
            // `%APPDATA%` branch. See Freebuff's `cli/src/utils/config-dir.ts`.
            key: "freebuff".into(),
            display_name: "Freebuff".into(),
            relative_skills_dir: ".agents/skills".into(),
            relative_detect_dir: ".config/manicode".into(),
            additional_detect_dirs: vec![],
            additional_scan_dirs: vec![],
            override_skills_dir: None,
            category: ToolCategory::Coding,
            is_custom: false,
            recursive_scan: false,
            project_relative_skills_dir: None,
        },
    ]
}

/// Read custom tool path overrides from store.
pub fn custom_tool_paths(store: &crate::core::skill_store::SkillStore) -> HashMap<String, String> {
    store
        .get_setting("custom_tool_paths")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

/// Read per-tool project-relative skills path overrides for built-in adapters.
/// Maps tool key -> project-relative path (e.g. `.cursor/skills`). Custom tools
/// store their project path inside [`CustomToolDef`] instead.
pub fn custom_tool_project_paths(
    store: &crate::core::skill_store::SkillStore,
) -> HashMap<String, String> {
    store
        .get_setting("custom_tool_project_paths")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

/// Read user-defined custom tools from store.
pub fn custom_tools(store: &crate::core::skill_store::SkillStore) -> Vec<CustomToolDef> {
    store
        .get_setting("custom_tools")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

fn apply_builtin_path_overrides(
    adapter: &mut ToolAdapter,
    overrides: &HashMap<String, String>,
    project_overrides: &HashMap<String, String>,
) {
    if let Some(path) = overrides.get(&adapter.key) {
        adapter.override_skills_dir = Some(path.clone());
    }

    if let Some(project_path) = project_overrides.get(&adapter.key) {
        adapter.project_relative_skills_dir = Some(project_path.clone());
    }
}

fn custom_tool_adapter(ct: CustomToolDef) -> ToolAdapter {
    ToolAdapter {
        key: ct.key,
        display_name: ct.display_name,
        relative_skills_dir: ct.project_relative_skills_dir.unwrap_or_default(),
        relative_detect_dir: String::new(),
        additional_detect_dirs: vec![],
        additional_scan_dirs: vec![],
        override_skills_dir: Some(ct.skills_dir),
        category: ct.category,
        is_custom: true,
        recursive_scan: false,
        project_relative_skills_dir: None,
    }
}

/// Returns all tool adapters: built-in (with path overrides applied) + custom tools.
pub fn all_tool_adapters(store: &crate::core::skill_store::SkillStore) -> Vec<ToolAdapter> {
    let overrides = custom_tool_paths(store);
    let project_overrides = custom_tool_project_paths(store);
    let customs = custom_tools(store);

    let mut adapters: Vec<ToolAdapter> = default_tool_adapters()
        .into_iter()
        .map(|mut adapter| {
            apply_builtin_path_overrides(&mut adapter, &overrides, &project_overrides);
            adapter
        })
        .collect();

    for custom in customs {
        if adapters.iter().any(|adapter| adapter.key == custom.key) {
            continue;
        }
        adapters.push(custom_tool_adapter(custom));
    }

    adapters
}

#[allow(dead_code)]
pub fn find_adapter(key: &str) -> Option<ToolAdapter> {
    default_tool_adapters().into_iter().find(|a| a.key == key)
}

/// Find an adapter by key, considering custom tools and path overrides.
pub fn find_adapter_with_store(
    store: &crate::core::skill_store::SkillStore,
    key: &str,
) -> Option<ToolAdapter> {
    let overrides = custom_tool_paths(store);
    let project_overrides = custom_tool_project_paths(store);
    let customs = custom_tools(store);

    if let Some(mut adapter) = default_tool_adapters().into_iter().find(|a| a.key == key) {
        apply_builtin_path_overrides(&mut adapter, &overrides, &project_overrides);
        return Some(adapter);
    }

    customs
        .into_iter()
        .find(|ct| ct.key == key)
        .map(custom_tool_adapter)
}

/// Returns adapters that are installed and not in the disabled list.
pub fn enabled_installed_adapters(
    store: &crate::core::skill_store::SkillStore,
) -> Vec<ToolAdapter> {
    let disabled: Vec<String> = store
        .get_setting("disabled_tools")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    all_tool_adapters(store)
        .into_iter()
        .filter(|a| a.is_installed() && !disabled.contains(&a.key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        CustomToolDef, ToolAdapter, ToolCategory, all_tool_adapters, default_tool_adapters,
        find_adapter_with_store,
    };
    use crate::core::skill_store::SkillStore;
    use std::path::PathBuf;

    use tempfile::tempdir;

    #[test]
    fn hermes_prefers_windows_data_dir_over_legacy_home_dir() {
        let home = PathBuf::from("home");
        let data_local = PathBuf::from("local-app-data");

        let paths =
            ToolAdapter::candidate_paths_in(".hermes/skills", &home, None, Some(&data_local));
        assert_eq!(paths[0], data_local.join("hermes").join("skills"));
        assert!(paths.contains(&home.join(".hermes/skills")));

        // The detect dir has no trailing segment and must resolve too, or the
        // agent reads as not installed on a machine that only has the platform
        // dir.
        let detect = ToolAdapter::candidate_paths_in(".hermes", &home, None, Some(&data_local));
        assert_eq!(detect[0], data_local.join("hermes"));

        // Non-Windows callers pass `None` and keep the home-relative path only.
        let posix = ToolAdapter::candidate_paths_in(".hermes/skills", &home, None, None);
        assert_eq!(posix, vec![home.join(".hermes/skills")]);
    }

    #[test]
    fn data_local_mapping_leaves_home_based_agents_alone() {
        let data_local = PathBuf::from("local-app-data");

        assert_eq!(
            ToolAdapter::data_local_candidate(".claude/skills", Some(&data_local)),
            None
        );
        assert_eq!(
            ToolAdapter::data_local_candidate(".openclaw/skills", Some(&data_local)),
            None
        );
    }

    #[test]
    fn antigravity_uses_current_default_skills_path() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "antigravity")
            .expect("antigravity adapter should exist");

        // https://antigravity.google/docs/skills: global skills live in
        // `~/.gemini/config/skills`, workspace skills in `.agents/skills`.
        assert_eq!(adapter.relative_skills_dir, ".gemini/config/skills");
        assert_eq!(adapter.project_relative_skills_dir(), ".agents/skills");
        // Detection keys off the appDataDir the App/IDE create, or the
        // `antigravity-cli` dir a CLI-only (`agy`) install creates instead.
        assert_eq!(adapter.relative_detect_dir, ".gemini/antigravity");
        assert_eq!(adapter.additional_detect_dirs, [".gemini/antigravity-cli"]);
    }

    /// A tool counts as installed when any of its detect dirs exists, so a
    /// CLI-only Antigravity install (no `~/.gemini/antigravity`) is still found.
    #[test]
    fn is_installed_checks_additional_detect_dirs() {
        let home = tempdir().unwrap();
        let present = home.path().join("cli-footprint");
        std::fs::create_dir_all(&present).unwrap();

        let mut adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "antigravity")
            .expect("antigravity adapter should exist");
        // Absolute paths make `home.join(..)` resolve to the tempdir.
        adapter.relative_detect_dir = home.path().join("missing").to_string_lossy().into_owned();
        adapter.additional_detect_dirs = vec![];
        assert!(!adapter.is_installed());

        adapter.additional_detect_dirs = vec![present.to_string_lossy().into_owned()];
        assert!(adapter.is_installed());
    }

    #[test]
    fn trae_cn_uses_expected_default_paths() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "trae_cn")
            .expect("trae_cn adapter should exist");

        assert_eq!(adapter.relative_skills_dir, ".trae-cn/skills");
        assert_eq!(adapter.relative_detect_dir, ".trae-cn");
        assert_eq!(
            adapter.project_relative_skills_dir.as_deref(),
            Some(".trae/skills")
        );
        assert_eq!(adapter.project_relative_skills_dir(), ".trae/skills");
    }

    #[test]
    fn workbuddy_editions_use_their_own_skill_paths() {
        let adapters = default_tool_adapters();
        let domestic = adapters
            .iter()
            .find(|adapter| adapter.key == "workbuddy")
            .expect("workbuddy adapter should exist");
        let overseas = adapters
            .iter()
            .find(|adapter| adapter.key == "workbuddy_overseas")
            .expect("workbuddy_overseas adapter should exist");

        assert_eq!(domestic.relative_skills_dir, ".workbuddy/skills");
        assert_eq!(domestic.relative_detect_dir, ".workbuddy");
        assert_eq!(overseas.relative_skills_dir, ".workbuddy-ai/skills");
        assert_eq!(overseas.relative_detect_dir, ".workbuddy-ai");
    }

    #[test]
    fn claude_code_does_not_scan_plugin_marketplaces_by_default() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "claude_code")
            .expect("claude_code adapter should exist");

        assert!(adapter.additional_scan_dirs.is_empty());
    }

    #[test]
    fn omp_agent_uses_expected_default_paths() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "omp_agent")
            .expect("omp_agent adapter should exist");

        assert_eq!(adapter.display_name, "OMP Agent");
        assert_eq!(adapter.relative_skills_dir, ".omp/agent/skills");
        assert_eq!(adapter.relative_detect_dir, ".omp/agent");
        assert!(adapter.additional_scan_dirs.is_empty());
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert!(!adapter.is_custom);
        assert!(!adapter.recursive_scan);
        assert_eq!(
            adapter.project_relative_skills_dir.as_deref(),
            Some(".omp/skills")
        );
        assert_eq!(adapter.project_relative_skills_dir(), ".omp/skills");
    }

    #[test]
    fn minimax_code_deploys_to_its_data_dir_and_discovers_the_shared_root() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "minimax_code")
            .expect("minimax_code adapter should exist");

        assert_eq!(adapter.display_name, "MiniMax Code");
        assert_eq!(adapter.relative_skills_dir, ".minimax/skills");
        assert_eq!(adapter.relative_detect_dir, ".minimax");
        assert!(!adapter.recursive_scan);
        // MiniMax Code reads `<repo>/.minimax/skills` natively — the same
        // relative path as its user-level root — so no project override is
        // needed, and the fallback yields exactly that path. (The adapter's
        // comment above names the one case where this differs from what the
        // runtime scans.)
        assert_eq!(adapter.project_relative_skills_dir, None);
        assert_eq!(adapter.project_relative_skills_dir(), ".minimax/skills");
        // Shared root: discovery only, never a deploy target.
        assert!(adapter
            .additional_scan_dirs
            .contains(&".agents/skills".to_string()));
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert!(!adapter.is_custom);
    }

    #[test]
    fn freebuff_uses_the_shared_agents_skills_root() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "freebuff")
            .expect("freebuff adapter should exist");

        assert_eq!(adapter.display_name, "Freebuff");
        // Freebuff CLI reads `~/.agents/skills` and `<repo>/.agents/skills`.
        assert_eq!(adapter.relative_skills_dir, ".agents/skills");
        assert_eq!(adapter.project_relative_skills_dir(), ".agents/skills");
        assert_eq!(adapter.relative_detect_dir, ".config/manicode");
        assert!(!adapter.recursive_scan);
        // `.claude/skills` is Claude Code's own root, not scanned here.
        assert!(adapter.additional_scan_dirs.is_empty());
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert!(!adapter.is_custom);
    }

    #[test]
    fn custom_omp_agent_collision_keeps_builtin_adapter() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("test.db")).unwrap();
        let custom_skills = tmp.path().join("custom-skills");
        let custom_project_path = ".custom/skills";
        let custom_tools = vec![
            CustomToolDef {
                key: "omp_agent".to_string(),
                display_name: "Legacy Custom OMP".to_string(),
                skills_dir: tmp.path().join("legacy-skills").to_string_lossy().into_owned(),
                project_relative_skills_dir: Some(".legacy/skills".to_string()),
                category: ToolCategory::Lobster,
                icon: None,
            },
            CustomToolDef {
                key: "custom_agent".to_string(),
                display_name: "Custom Agent".to_string(),
                skills_dir: custom_skills.to_string_lossy().into_owned(),
                project_relative_skills_dir: Some(custom_project_path.to_string()),
                category: ToolCategory::Lobster,
                icon: None,
            },
        ];
        store
            .set_setting("custom_tools", &serde_json::to_string(&custom_tools).unwrap())
            .unwrap();

        let adapters = all_tool_adapters(&store);
        let matching_adapters: Vec<_> = adapters
            .iter()
            .filter(|adapter| adapter.key == "omp_agent")
            .collect();
        assert_eq!(matching_adapters.len(), 1);

        let adapter = matching_adapters[0];
        assert_eq!(adapter.display_name, "OMP Agent");
        assert!(!adapter.is_custom);
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert_eq!(adapter.relative_skills_dir, ".omp/agent/skills");
        assert_eq!(adapter.relative_detect_dir, ".omp/agent");
        assert_eq!(adapter.project_relative_skills_dir(), ".omp/skills");

        let custom_adapter = adapters
            .iter()
            .find(|adapter| adapter.key == "custom_agent")
            .unwrap();
        assert_eq!(custom_adapter.display_name, "Custom Agent");
        assert!(custom_adapter.is_custom);
        assert_eq!(custom_adapter.category, ToolCategory::Lobster);
        assert_eq!(custom_adapter.skills_dir(), custom_skills);
        assert_eq!(custom_adapter.project_relative_skills_dir(), custom_project_path);

        let found = find_adapter_with_store(&store, "omp_agent").unwrap();
        assert_eq!(found.display_name, "OMP Agent");
        assert!(!found.is_custom);
        assert_eq!(found.category, ToolCategory::Coding);
        assert_eq!(found.relative_skills_dir, ".omp/agent/skills");
        assert_eq!(found.relative_detect_dir, ".omp/agent");
        assert_eq!(found.project_relative_skills_dir(), ".omp/skills");
    }

    /// Paths verified against the harness source rather than its README:
    /// `packages/util/home-paths/src/index.ts` for the home, and
    /// `packages/skill/skill-filesystem/src/index.ts` for the root list.
    #[test]
    fn deepseek_harness_deploys_to_its_own_home_and_discovers_the_shared_root() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "deepseek_harness")
            .expect("deepseek_harness adapter should exist");

        assert_eq!(adapter.relative_skills_dir, ".dsh/skills");
        assert_eq!(adapter.relative_detect_dir, ".dsh");
        // The project root it ranks highest is `<project>/.dsh/skills`, which
        // matches the global path, so it needs no override.
        assert_eq!(adapter.project_relative_skills_dir(), ".dsh/skills");
        // Shared root: discovery only, never a deploy target.
        assert!(adapter
            .additional_scan_dirs
            .contains(&".agents/skills".to_string()));
        assert!(!adapter.is_custom);
        assert_eq!(adapter.category, ToolCategory::Coding);
    }

    /// Paths verified against the `AgentSkillsResolver` in the bundled Duo CLI
    /// binary rather than the GitLab docs: the config home is
    /// `$XDG_CONFIG_HOME/gitlab/duo` or `~/.gitlab/duo`, global skills sit in
    /// `skills` beneath it, and `~/.agents/skills` is a second global root.
    #[test]
    fn gitlab_duo_deploys_to_its_config_home_and_discovers_the_shared_root() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "gitlab_duo")
            .expect("gitlab_duo adapter should exist");

        assert_eq!(adapter.display_name, "GitLab Duo");
        assert_eq!(adapter.relative_skills_dir, ".gitlab/duo/skills");
        assert_eq!(adapter.relative_detect_dir, ".gitlab/duo");
        // Duo's other project root is a bare `<repo>/skills`, which would claim
        // any unrelated directory of that name, so the project target is the
        // spec-compliant one and differs from the global path.
        assert_eq!(adapter.project_relative_skills_dir(), ".agents/skills");
        // Shared root: discovery only, never a deploy target.
        assert!(adapter
            .additional_scan_dirs
            .contains(&".agents/skills".to_string()));
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert!(!adapter.is_custom);
        assert!(!adapter.recursive_scan);
    }

    #[test]
    fn opencode_uses_distinct_project_and_global_skill_paths() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "opencode")
            .expect("opencode adapter should exist");

        // Global path under home: ~/.config/opencode/skills
        assert_eq!(adapter.relative_skills_dir, ".config/opencode/skills");
        // Project path under workspace: .opencode/skills
        assert_eq!(adapter.project_relative_skills_dir(), ".opencode/skills");
    }

    #[test]
    fn rovo_uses_native_skills_directory() {
        let adapter = super::find_adapter("rovo").expect("Rovo CLI adapter should exist");
        assert_eq!(adapter.display_name, "Rovo CLI");
        assert_eq!(adapter.relative_detect_dir, ".rovo");
        assert_eq!(adapter.relative_skills_dir, ".rovo/skills");
        assert!(adapter.additional_scan_dirs.is_empty());
        assert_eq!(adapter.category, ToolCategory::Coding);
    }

    #[test]
    fn zcode_uses_expected_default_paths() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "zcode")
            .expect("zcode adapter should exist");

        assert_eq!(adapter.display_name, "ZCode");
        assert_eq!(adapter.relative_skills_dir, ".zcode/skills");
        assert_eq!(adapter.relative_detect_dir, ".zcode");
        assert_eq!(adapter.project_relative_skills_dir(), ".zcode/skills");
        assert_eq!(adapter.category, ToolCategory::Coding);
        assert!(!adapter.is_custom);
        assert!(!adapter.recursive_scan);
        assert!(adapter.additional_scan_dirs.is_empty());
    }

    #[test]
    fn codeartsdoer_uses_workspace_skills_dir() {
        let adapter = default_tool_adapters()
            .into_iter()
            .find(|adapter| adapter.key == "codeartsdoer")
            .expect("codeartsdoer adapter should exist");
        assert_eq!(adapter.display_name, "CodeArts Doer");
        assert_eq!(adapter.relative_skills_dir, ".codeartsdoer/skills");
        assert_eq!(adapter.relative_detect_dir, ".codeartsdoer");
        assert_eq!(adapter.project_relative_skills_dir(), ".codeartsdoer/skills");
        assert!(!adapter.recursive_scan);
    }
}
