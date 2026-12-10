//! What one render pass shows: the targets a workspace (or the home
//! directory) can deploy to, the skills in the library, and how each copy
//! stands right now. The backends build this from `app_lib`; nothing in here
//! touches the filesystem or the database.

// The model is specified in full even though this read-only stage renders
// only part of it: M4 reads the deployment fields, M5 the presets, M6 the
// universal-directory flags, M7 the skill details.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use app_lib::core::sync_engine::{self, TargetState};
use app_lib::core::tool_adapters::ToolCategory;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncModeLabel {
    #[default]
    Symlink,
    Copy,
}

impl SyncModeLabel {
    /// The `sync_mode` setting: only `copy` asks for copies, everything else
    /// (including no setting at all) deploys links.
    pub fn from_setting(value: Option<&str>) -> Self {
        if value == Some("copy") {
            Self::Copy
        } else {
            Self::Symlink
        }
    }
}

/// Why a target cannot be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NotInstalled,
    Disabled,
    /// The global `~/.agents/skills`: no agent that has it as its own
    /// directory (by default Cline and Warp) is installed and enabled.
    UniversalNeedsOwner,
}

/// How a deployed copy sits on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Link,
    Copy,
    ForeignLink,
    Unknown,
}

impl LinkKind {
    /// `sync_engine` owns the Windows junction rules, so never `is_symlink`.
    pub fn classify(path: &Path, source: &Path) -> Self {
        match sync_engine::classify_target(path, Some(source)) {
            Ok(TargetState::LinkToSource) => Self::Link,
            Ok(TargetState::RealDir) => Self::Copy,
            Ok(TargetState::ForeignLink) => Self::ForeignLink,
            _ => Self::Unknown,
        }
    }

    /// The `mode` a deployment recorded, which is what global mode has.
    pub fn from_recorded_mode(mode: &str) -> Self {
        match mode {
            "symlink" => Self::Link,
            "copy" => Self::Copy,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub sync_mode: SyncModeLabel,
    pub targets: Vec<TargetRow>,
    /// Library skills, sorted by name, case-insensitively.
    pub skills: Vec<SkillRow>,
    /// Skills that live in the workspace but not in the library. Project mode
    /// only.
    pub project_only: Vec<ProjectOnlyRow>,
    /// Loaded for M5; nothing in M3 reads it.
    pub presets: Vec<PresetRow>,
    /// Where the library is, as the header shows it (`~` for the home
    /// directory), so the user can tell which library is in use.
    pub library_label: String,
}

impl Snapshot {
    pub fn target(&self, id: &str) -> Option<&TargetRow> {
        self.targets.iter().find(|target| target.id == id)
    }

    /// How many library skills have a copy in `target_id`.
    pub fn deployed_count(&self, target_id: &str) -> usize {
        self.skills
            .iter()
            .filter(|skill| skill.cells.get(target_id).is_some_and(Cell::is_deployed))
            .count()
    }
}

/// One physical skills directory and every agent that reads it.
#[derive(Clone, Debug)]
pub struct TargetRow {
    pub id: String,
    pub dir: PathBuf,
    /// What the pane shows instead of `dir`.
    pub dir_label: String,
    pub member_keys: Vec<String>,
    pub member_names: Vec<String>,
    /// Keys to pass to the deployment API.
    pub deploy_keys: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
    pub selectable: bool,
    pub unavailable: Option<Unavailable>,
    /// The shared `.agents/skills`, which several agents read: listed first.
    pub is_universal: bool,
    /// Global mode: the agents that read the universal directory besides one
    /// of their own. Empty for every other row, and in project mode.
    pub extra_readers: Vec<String>,
    pub category: ToolCategory,
}

#[derive(Clone, Debug)]
pub struct SkillRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub source_type: String,
    /// What `source_type` refers to: a URL, a path, a repository. `None` for
    /// a skill that was imported without one.
    pub source_ref: Option<String>,
    /// M4 derives the deployment directory name from this.
    pub central_path: PathBuf,
    /// Keyed by [`TargetRow::id`].
    pub cells: BTreeMap<String, Cell>,
}

#[derive(Clone, Debug)]
pub enum Cell {
    Absent,
    Deployed(DeployedCell),
}

impl Cell {
    pub fn is_deployed(&self) -> bool {
        matches!(self, Cell::Deployed(_))
    }

    pub fn deployed_mut(&mut self) -> Option<&mut DeployedCell> {
        match self {
            Cell::Deployed(cell) => Some(cell),
            Cell::Absent => None,
        }
    }

    pub fn deployed(&self) -> Option<&DeployedCell> {
        match self {
            Cell::Deployed(cell) => Some(cell),
            Cell::Absent => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeployedCell {
    pub path: PathBuf,
    /// Project mode: where the copy sits inside its slot, which is what the
    /// enable and disable API is keyed by. `None` for a home copy.
    pub relative_path: Option<String>,
    /// Project mode only: `in_sync`, `project_newer`, `center_newer`,
    /// `diverged`. Global mode has nothing to compare against.
    pub sync_status: Option<String>,
    /// Project mode: `false` when the copy sits in the `*-disabled` slot.
    pub enabled: bool,
    pub link: LinkKind,
}

#[derive(Clone, Debug)]
pub struct PresetRow {
    pub id: String,
    pub name: String,
    /// In the preset's own order. May name skills the library no longer has.
    pub skill_ids: Vec<String>,
}

impl PresetRow {
    /// `(deployed, total)`: how many of the preset's skills every one of
    /// `targets` already has, going by the snapshot alone — a pending change
    /// is not a deployment. With no targets, nothing counts as deployed.
    pub fn coverage(&self, snapshot: &Snapshot, targets: &[String]) -> (usize, usize) {
        let deployed = if targets.is_empty() {
            0
        } else {
            self.skill_ids
                .iter()
                .filter(|id| {
                    snapshot.skills.iter().any(|skill| {
                        &skill.id == *id
                            && targets.iter().all(|target| {
                                skill.cells.get(target).is_some_and(Cell::is_deployed)
                            })
                    })
                })
                .count()
        };
        (deployed, self.skill_ids.len())
    }
}

#[derive(Clone, Debug)]
pub struct ProjectOnlyRow {
    pub name: String,
    /// From the copy's own `SKILL.md`, as the scanner read it: the search
    /// and the tag filter apply to these rows as to the library's.
    pub description: Option<String>,
    pub tags: Vec<String>,
    /// Where the copy sits inside its slot: what the import API is keyed by.
    pub relative_path: String,
    pub target_id: String,
    pub path: PathBuf,
}

/// The order the Targets pane lists rows in: the usable ones first, the
/// unavailable ones after, the universal directory ahead of the others in
/// its group; everything else keeps the snapshot order. Indices into
/// `targets`; the cursor and the pane both work on this order.
pub fn target_display_order(targets: &[TargetRow]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..targets.len()).collect();
    // A stable sort: selectable rows first, nothing else moves.
    order.sort_by_key(|&index| (!targets[index].selectable, !targets[index].is_universal));
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;

    #[test]
    fn coverage_counts_a_skill_only_when_every_selected_target_has_it() {
        let snapshot = fake::snapshot();
        // brainstorming is on claude_code only; code-review likewise; kiro has nothing.
        let preset = PresetRow {
            skill_ids: vec![
                "skill-brainstorming".to_string(),
                "skill-code-review".to_string(),
                "skill-gone".to_string(),
            ],
            ..fake::preset("p", "P", &[])
        };

        assert_eq!(
            preset.coverage(&snapshot, &["claude_code".to_string()]),
            (2, 3),
            "two of the three members are on claude_code; the third is gone from the library"
        );
        assert_eq!(
            preset.coverage(&snapshot, &["claude_code".to_string(), "kiro".to_string()]),
            (0, 3),
            "a skill missing on any selected target does not count"
        );
        assert_eq!(preset.coverage(&snapshot, &[]), (0, 3));
    }

    /// The universal directory leads its group, selectable or not, and the
    /// rest keeps the snapshot order.
    #[test]
    fn the_universal_directory_is_listed_first_in_its_group() {
        let mut snapshot = fake::snapshot();
        snapshot.targets.insert(
            1,
            TargetRow {
                is_universal: true,
                ..fake::target("antigravity", ".agents/skills", true)
            },
        );
        snapshot
            .targets
            .push(fake::target("kiro2", ".kiro/skills", false));
        snapshot.targets[3].is_universal = true;

        let ids: Vec<String> = target_display_order(&snapshot.targets)
            .into_iter()
            .map(|index| snapshot.targets[index].id.clone())
            .collect();

        assert_eq!(
            ids,
            ["antigravity", "claude_code", "kiro2", "kiro"].map(String::from)
        );
    }
}
