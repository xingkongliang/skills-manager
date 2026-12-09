//! Where the data comes from. `App` only ever talks to a [`Backend`], so the
//! state machine can be driven by a fake one in tests. Implementations call
//! `app_lib` and nothing else — the TUI never writes to the filesystem itself.

pub mod global;
pub mod project;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_lib::core::error::{AppError, ErrorKind};
use app_lib::core::skill_store::{ProjectRecord, SkillRecord, SkillStore};

pub use crate::changeset::Batch;
use crate::model::{
    Cell, DeployedCell, PresetRow, SkillRow, Snapshot, SyncModeLabel, TargetRow, Unavailable,
};

pub trait Backend {
    fn mode(&self) -> &ModeInfo;
    fn snapshot(&self) -> anyhow::Result<Snapshot>;

    /// What executing `batches` would do, without writing anything. Never
    /// fails as a whole: a batch that cannot be planned reports why in its own
    /// [`BatchPreview`], so the other batches still show their plan.
    fn preview(&self, batches: &[Batch]) -> Preview;

    /// Write the plan. Stops at the first error; what already happened is in
    /// [`Outcome::done`].
    fn execute(&self, plan: &ExecutePlan) -> Outcome;

    fn load_last_targets(&self) -> Vec<String>;
    fn save_last_targets(&self, target_ids: &[String]);
}

/// What a dry run says about one target.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub batches: Vec<BatchPreview>,
}

#[derive(Clone, Debug, Default)]
pub struct BatchPreview {
    pub target_id: String,
    pub target_label: String,
    /// How the new copies are expected to be written. A display estimate
    /// only: what actually lands is decided by the deployment code.
    pub write_mode: SyncModeLabel,
    /// `(skill, path)`
    pub creates: Vec<(String, PathBuf)>,
    pub already: Vec<String>,
    pub removes: Vec<PlannedRemoval>,
    pub not_deployed: Vec<String>,
    /// `(path, reason)`, from `AppError::TargetConflict`.
    pub conflicts: Vec<(PathBuf, String)>,
    pub error: Option<String>,
    pub notes: Vec<String>,
}

impl BatchPreview {
    pub fn is_blocked(&self) -> bool {
        !self.conflicts.is_empty() || self.error.is_some()
    }

    /// The removals that could lose content the library does not have.
    pub fn unsafe_removals(&self) -> Vec<&PlannedRemoval> {
        self.removes
            .iter()
            .filter(|removal| !removal.safe)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct PlannedRemoval {
    pub skill_id: String,
    pub skill: String,
    pub path: PathBuf,
    pub sync_status: Option<String>,
    pub safe: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ExecutePlan {
    /// Already without what the user chose to skip.
    pub batches: Vec<Batch>,
    /// Targets whose unsafe removals the user explicitly agreed to force.
    /// Project mode only.
    pub force_remove_targets: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// `(target id, skill id)` pairs that completed.
    pub done: Vec<(String, String)>,
    pub failed: Option<(String, String)>,
    /// Paths a global undeploy deliberately left in place, because what sits
    /// there is no longer the deployment we recorded.
    pub preserved: Vec<String>,
}

/// The refused paths of a `TargetConflict` error, if that is what `err` is.
pub(crate) fn conflicts_of(err: &anyhow::Error) -> Option<Vec<(PathBuf, String)>> {
    let app_error = err.downcast_ref::<AppError>()?;
    if app_error.kind != ErrorKind::TargetConflict {
        return None;
    }
    let details = app_error.details.as_ref()?;
    Some(
        details
            .conflicts
            .iter()
            .map(|conflict| (PathBuf::from(&conflict.path), conflict.reason.clone()))
            .collect(),
    )
}

/// How a global target's copies are written, for the preview's `[link]` /
/// `[copy]` mark. Any member that gets copies makes the whole directory a
/// copy directory, which is what the shared-directory logic ends up writing.
pub(crate) fn global_write_mode(
    member_keys: &[String],
    configured_mode: Option<&str>,
) -> SyncModeLabel {
    let copy = member_keys.iter().any(|key| {
        app_lib::core::sync_engine::sync_mode_for_tool(key, configured_mode)
            == app_lib::core::sync_engine::SyncMode::Copy
    });
    if copy {
        SyncModeLabel::Copy
    } else {
        SyncModeLabel::Symlink
    }
}

/// The project's own rule, restated: Antigravity does not load a project
/// skill that links outside the workspace, so a directory it reads is written
/// as copies. `commands::projects::project_sync_mode` is private and stays
/// that way; this is only what the preview shows.
pub(crate) fn project_write_mode(
    member_keys: &[String],
    configured_mode: Option<&str>,
    infos: &[app_lib::core::tool_service::ToolInfo],
) -> SyncModeLabel {
    let antigravity_usable = infos.iter().any(|info| {
        info.key == app_lib::core::sync_engine::ANTIGRAVITY && info.installed && info.enabled
    });
    if antigravity_usable
        && member_keys
            .iter()
            .any(|key| key == app_lib::core::sync_engine::ANTIGRAVITY)
    {
        return SyncModeLabel::Copy;
    }
    SyncModeLabel::from_setting(configured_mode)
}

pub(crate) fn settings_key(mode: &ModeInfo) -> String {
    match mode {
        ModeInfo::Global { .. } => "tui_last_used_global_targets".to_string(),
        // The same key the desktop app reads, so both remember one selection.
        ModeInfo::Project { record, .. } => {
            format!("project_last_used_export_agents:{}", record.id)
        }
    }
}

pub(crate) fn load_last_targets(store: &SkillStore, key: &str) -> Vec<String> {
    store
        .get_setting(key)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
        .unwrap_or_default()
}

pub(crate) fn save_last_targets(store: &SkillStore, key: &str, target_ids: &[String]) {
    if let Ok(value) = serde_json::to_string(target_ids) {
        // Remembering the selection is a convenience; failing to do so must
        // not stop the deployment that just succeeded.
        let _ = store.set_setting(key, &value);
    }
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

        fn preview(&self, batches: &[Batch]) -> Preview {
            Preview {
                batches: batches
                    .iter()
                    .map(|batch| {
                        let target = self
                            .snapshot
                            .targets
                            .iter()
                            .find(|target| target.id == batch.target_id);
                        BatchPreview {
                            target_id: batch.target_id.clone(),
                            target_label: target
                                .map(|target| target.dir_label.clone())
                                .unwrap_or_default(),
                            write_mode: self.snapshot.sync_mode,
                            creates: batch
                                .add
                                .iter()
                                .map(|id| (id.clone(), PathBuf::from(format!("/new/{id}"))))
                                .collect(),
                            removes: batch
                                .remove
                                .iter()
                                .map(|id| PlannedRemoval {
                                    skill_id: id.clone(),
                                    skill: id.clone(),
                                    path: PathBuf::from(format!("/old/{id}")),
                                    sync_status: Some("in_sync".to_string()),
                                    safe: true,
                                })
                                .collect(),
                            ..BatchPreview::default()
                        }
                    })
                    .collect(),
            }
        }

        fn execute(&self, plan: &ExecutePlan) -> Outcome {
            let mut done = Vec::new();
            for batch in &plan.batches {
                done.extend(
                    batch
                        .remove
                        .iter()
                        .chain(batch.add.iter())
                        .map(|id| (batch.target_id.clone(), id.clone())),
                );
            }
            Outcome {
                done,
                failed: None,
                preserved: Vec::new(),
            }
        }

        fn load_last_targets(&self) -> Vec<String> {
            Vec::new()
        }

        fn save_last_targets(&self, _target_ids: &[String]) {}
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

    pub fn target(id: &str, dir_label: &str, selectable: bool) -> TargetRow {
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
