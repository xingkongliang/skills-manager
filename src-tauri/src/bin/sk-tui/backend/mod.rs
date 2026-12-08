//! Where the data comes from. `App` only ever talks to a [`Backend`], so the
//! state machine can be driven by a fake one in tests. Implementations call
//! `app_lib` and nothing else — the TUI never writes to the filesystem itself.

pub mod global;
pub mod project;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_lib::core::skill_store::{ProjectRecord, SkillRecord, SkillStore};

use crate::model::{
    Cell, DeployedCell, PresetRow, SkillRow, Snapshot, SyncModeLabel, TargetRow, Unavailable,
};

pub trait Backend {
    fn mode(&self) -> &ModeInfo;
    fn snapshot(&self) -> anyhow::Result<Snapshot>;
}

pub enum ModeInfo {
    Global {
        home: PathBuf,
    },
    Project {
        record: ProjectRecord,
        via_ancestor: bool,
    },
}

/// Build a backend for the mode `main` resolved.
pub fn for_mode(store: Arc<SkillStore>, mode: &ModeInfo) -> Box<dyn Backend> {
    match mode {
        ModeInfo::Global { home } => Box::new(global::GlobalBackend::new(store, home.clone())),
        ModeInfo::Project {
            record,
            via_ancestor,
        } => Box::new(project::ProjectBackend::new(
            store,
            record.clone(),
            *via_ancestor,
        )),
    }
}

pub(crate) fn sync_mode(store: &SkillStore) -> anyhow::Result<SyncModeLabel> {
    Ok(SyncModeLabel::from_setting(
        store.get_setting("sync_mode")?.as_deref(),
    ))
}

pub(crate) fn presets(store: &SkillStore) -> anyhow::Result<Vec<PresetRow>> {
    store
        .get_all_scenarios()?
        .into_iter()
        .map(|scenario| {
            Ok(PresetRow {
                skill_ids: store.get_skill_ids_for_scenario(&scenario.id)?,
                id: scenario.id,
                name: scenario.name,
            })
        })
        .collect()
}

/// One row per library skill, sorted by name, with a cell for every target.
/// `deployed` answers "is this skill in that target, and how does it stand".
pub(crate) fn library_rows<F>(
    library: &[SkillRecord],
    tags: &HashMap<String, Vec<String>>,
    targets: &[TargetRow],
    mut deployed: F,
) -> Vec<SkillRow>
where
    F: FnMut(&SkillRecord, &TargetRow) -> Option<DeployedCell>,
{
    let mut rows: Vec<SkillRow> = library
        .iter()
        .map(|skill| SkillRow {
            id: skill.id.clone(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            tags: tags.get(&skill.id).cloned().unwrap_or_default(),
            source_type: skill.source_type.clone(),
            central_path: PathBuf::from(&skill.central_path),
            cells: targets
                .iter()
                .map(|target| {
                    let cell = match deployed(skill, target) {
                        Some(cell) => Cell::Deployed(cell),
                        None => Cell::Absent,
                    };
                    (target.id.clone(), cell)
                })
                .collect(),
        })
        .collect();
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

pub(crate) fn unavailable(installed: bool, enabled: bool) -> Option<Unavailable> {
    if !installed {
        Some(Unavailable::NotInstalled)
    } else if !enabled {
        Some(Unavailable::Disabled)
    } else {
        None
    }
}

/// Paths as the panes show them: forward slashes, so a label reads the same
/// on every platform.
pub(crate) fn display_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// A path with the home directory written as `~`.
pub(crate) fn home_label(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", display_path(rest)),
        Err(_) => display_path(path),
    }
}

#[cfg(test)]
pub mod fake {
    //! A backend that answers from a snapshot the test wrote by hand.

    use super::*;
    use std::collections::BTreeMap;

    use crate::model::ProjectOnlyRow;

    pub struct FakeBackend {
        mode: ModeInfo,
        snapshot: Snapshot,
    }

    impl FakeBackend {
        pub fn boxed(mode: ModeInfo, snapshot: Snapshot) -> Box<dyn Backend> {
            Box::new(Self { mode, snapshot })
        }
    }

    impl Backend for FakeBackend {
        fn mode(&self) -> &ModeInfo {
            &self.mode
        }

        fn snapshot(&self) -> anyhow::Result<Snapshot> {
            Ok(self.snapshot.clone())
        }
    }

    pub fn project_record(name: &str) -> ProjectRecord {
        ProjectRecord {
            id: format!("id-{name}"),
            name: name.to_string(),
            path: format!("/home/me/code/{name}"),
            workspace_type: "project".to_string(),
            linked_agent_key: None,
            linked_agent_name: None,
            disabled_path: None,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn target(id: &str, dir_label: &str, selectable: bool) -> TargetRow {
        TargetRow {
            id: id.to_string(),
            dir: PathBuf::from(format!("/home/me/code/foo/{dir_label}")),
            dir_label: dir_label.to_string(),
            member_keys: vec![id.to_string()],
            member_names: vec![format!("Agent {id}")],
            deploy_keys: vec![id.to_string()],
            installed: selectable,
            enabled: selectable,
            selectable,
            unavailable: if selectable {
                None
            } else {
                Some(Unavailable::NotInstalled)
            },
            is_universal: false,
            extra_readers: Vec::new(),
            category: app_lib::core::tool_adapters::ToolCategory::Coding,
        }
    }

    fn deployed(path: &str, sync_status: &str, enabled: bool) -> Cell {
        Cell::Deployed(DeployedCell {
            path: PathBuf::from(path),
            sync_status: Some(sync_status.to_string()),
            enabled,
            link: crate::model::LinkKind::Link,
        })
    }

    /// Two targets — `.claude/skills` is usable, `.kiro/skills` is not
    /// installed — and two library skills, one of them only half deployed and
    /// out of sync.
    pub fn snapshot() -> Snapshot {
        let targets = vec![
            target("claude_code", ".claude/skills", true),
            target("kiro", ".kiro/skills", false),
        ];
        let mut cells = BTreeMap::new();
        cells.insert(
            "claude_code".to_string(),
            deployed(
                "/home/me/code/foo/.claude/skills/brainstorming",
                "in_sync",
                true,
            ),
        );
        let mut half = BTreeMap::new();
        half.insert(
            "claude_code".to_string(),
            deployed(
                "/home/me/code/foo/.claude/skills/code-review",
                "project_newer",
                true,
            ),
        );
        half.insert("kiro".to_string(), Cell::Absent);

        Snapshot {
            sync_mode: SyncModeLabel::Symlink,
            targets,
            skills: vec![
                SkillRow {
                    id: "skill-brainstorming".to_string(),
                    name: "brainstorming".to_string(),
                    description: None,
                    tags: Vec::new(),
                    source_type: "local".to_string(),
                    central_path: PathBuf::from("/library/brainstorming"),
                    cells,
                },
                SkillRow {
                    id: "skill-code-review".to_string(),
                    name: "code-review".to_string(),
                    description: None,
                    tags: Vec::new(),
                    source_type: "local".to_string(),
                    central_path: PathBuf::from("/library/code-review"),
                    cells: half,
                },
            ],
            project_only: vec![ProjectOnlyRow {
                name: "my-local-skill".to_string(),
                relative_path: "my-local-skill".to_string(),
                target_id: "claude_code".to_string(),
                path: PathBuf::from("/home/me/code/foo/.claude/skills/my-local-skill"),
            }],
            presets: Vec::new(),
        }
    }

    pub fn app(lang: crate::i18n::Lang) -> crate::app::App {
        let mode = ModeInfo::Project {
            record: project_record("foo"),
            via_ancestor: true,
        };
        crate::app::App::new(FakeBackend::boxed(mode, snapshot()), lang).expect("fake snapshot")
    }
}
