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
use app_lib::core::{tool_adapters, tool_service};

pub use crate::changeset::Batch;
use crate::model::{
    Cell, DeployedCell, PresetRow, SkillRow, Snapshot, SyncModeLabel, TargetRow, Unavailable,
};
pub use crate::universal::DuplicateWarning;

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

    /// What the preset operation would do on each requested target, without
    /// writing. Same shape as [`Backend::preview`]: one batch per target,
    /// errors reported per batch.
    fn preset_preview(&self, req: &PresetRequest) -> Preview;

    /// Run the preset operation over all of its targets at once, the way the
    /// CLI's `presets deploy` and `projects deploy --preset` do: one refusal
    /// refuses the whole batch. `force_remove` agrees to the removals the
    /// preview marked unsafe (project mode).
    fn preset_execute(&self, req: &PresetRequest, force_remove: bool) -> Outcome;

    /// Move one copy of a project between its skills directory and the
    /// disabled one beside it (project mode only). The message of a refusal
    /// is the library's, shown as it is.
    fn set_skill_enabled(&self, request: &EnableRequest) -> Result<(), String>;

    /// What importing a skill that only exists in the workspace would do to
    /// the library, without writing (project mode only). The message of an
    /// error is the library's.
    fn plan_import(&self, request: &ImportRequest) -> Result<ImportPlan, String>;

    /// Import it: a new library skill, or the library copy overwritten when
    /// `force` agrees to it. Takes the library's lock.
    fn run_import(&self, request: &ImportRequest, force: bool) -> Result<ImportDone, String>;

    fn load_last_targets(&self) -> Vec<String>;
    fn save_last_targets(&self, target_ids: &[String]);
}

/// A skill that only exists in the workspace, to import into the library
/// through [`commands::projects::plan_project_import`] and
/// `import_project_skill_to_center_internal`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRequest {
    /// The directory group's key, which is an agent the API resolves.
    pub target_id: String,
    /// Where the copy sits inside its slot.
    pub relative_path: String,
}

/// What `commands::projects::ProjectImportAction` decided, without its
/// serialization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportAction {
    /// A new library skill.
    #[default]
    Create,
    /// The library copy has the same content: nothing to write.
    Unchanged,
    /// The library copy differs and would be replaced.
    Overwrite,
}

/// The dry run's answer for one import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    pub action: ImportAction,
    /// The name the library skill has or would have.
    pub name: String,
    /// The library copy, for `Unchanged` and `Overwrite`.
    pub central_path: Option<String>,
    /// `Overwrite` without `force`: the library's own refusal, which `F`
    /// overrides.
    pub refusal: Option<String>,
}

impl ImportPlan {
    /// Whether running the plan needs `force`.
    pub fn needs_force(&self) -> bool {
        self.refusal.is_some()
    }
}

/// What the import did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportDone {
    pub action: ImportAction,
    pub name: String,
    pub central_path: Option<String>,
}

/// A copy to enable or disable: [`commands::projects::toggle_project_skill_internal`]
/// under the name the API knows it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnableRequest {
    /// The directory group's key, which is an agent the API resolves.
    pub target_id: String,
    pub skill_id: String,
    /// Where the copy sits inside its slot.
    pub relative_path: String,
    pub enable: bool,
}

/// A preset operation on the selected targets. Presets do not go through the
/// changeset: the preview is made, and executed, straight away (M5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetRequest {
    pub preset_id: String,
    /// `true` deploys the preset, `false` undeploys it.
    pub deploy: bool,
    /// The selected target ids, in snapshot order.
    pub targets: Vec<String>,
}

/// What a dry run says about one target.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub batches: Vec<BatchPreview>,
}

impl Preview {
    /// The whole request failed before any target was planned: every batch
    /// says why, so the popup has something to show for each target.
    pub fn fail_all(&mut self, message: impl Into<String>) {
        let message = message.into();
        for batch in &mut self.batches {
            batch.conflicts.clear();
            batch.error = Some(message.clone());
        }
    }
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
    /// M6: what the popup words in the interface language, and what a key
    /// can act on (`D` acts on every [`Warning::Duplicate`]).
    pub warnings: Vec<Warning>,
    /// M4: what the popup words in the interface language and no key acts
    /// on. Structured for the same reason as [`BatchPreview::warnings`]: the
    /// backend does not know the interface language.
    pub notes: Vec<Note>,
}

/// A note the plan preview words in the interface language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// A removal in global mode: a copy that no longer matches the recorded
    /// deployment is not deleted.
    Preserved,
}

/// A note the plan preview shows in the interface language. Structured, not
/// worded: the backend does not know the language, and `D` acts on every
/// [`Warning::Duplicate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Project mode: the universal directory is written as links, although
    /// Antigravity, which reads it too, would load only copies (#653).
    UniversalLinks,
    /// Global mode: once the plan has run, the reader loads the skill from
    /// its own directory and from `~/.agents/skills`.
    Duplicate(DuplicateWarning),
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

    /// M6: the copies a reader of `~/.agents/skills` would load twice. What
    /// `D` in the preview acts on.
    pub fn duplicates(&self) -> Vec<&DuplicateWarning> {
        self.warnings
            .iter()
            .filter_map(|warning| match warning {
                Warning::Duplicate(warning) => Some(warning),
                Warning::UniversalLinks => None,
            })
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

/// A failed dry run lands on the batch it was made for: a refusal names the
/// paths in the way, anything else is the error itself.
pub(crate) fn record_error(preview: &mut BatchPreview, err: anyhow::Error) {
    match conflicts_of(&err) {
        Some(conflicts) => preview.conflicts.extend(conflicts),
        None => preview.error = Some(format!("{err:#}")),
    }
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

/// What a preset preview, or outcome, says when the selected targets have no
/// agent at all. The API is never asked with an empty agent list: it would
/// read that as every installed agent.
pub(crate) const NO_AGENTS: &str = "no selected target has an agent to deploy to";

/// What every project-mode deployment from sk-tui passes: `.agents/skills`
/// is deployable with none of its readers detected (M6). The option touches
/// that one directory only, so it goes with every call, unconditionally. The
/// CLI and the app keep the default through `deploy_to_project`.
pub(crate) const DEPLOY_OPTIONS: app_lib::commands::projects::ProjectDeployOptions =
    app_lib::commands::projects::ProjectDeployOptions {
        allow_undetected_universal_dir: true,
    };

/// What the panes and the preview call a target.
pub(crate) fn target_label(target: &TargetRow) -> String {
    format!(
        "{}  ({})",
        target.dir_label,
        target.member_names.join(" / ")
    )
}

/// The keys of several targets, merged without duplicates in first-seen
/// order. A preset operation is one call over all selected targets, so it
/// needs one key list where the changeset passes one per batch.
///
/// Never hand the result to the deployment API without checking it is not
/// empty: an empty `agents` means "every installed agent" there, which is
/// not what the user selected.
pub(crate) fn merged_keys<F>(targets: &[&TargetRow], pick: F) -> Vec<String>
where
    F: Fn(&TargetRow) -> &Vec<String>,
{
    let mut merged: Vec<String> = Vec::new();
    for target in targets {
        for key in pick(target) {
            if !merged.contains(key) {
                merged.push(key.clone());
            }
        }
    }
    merged
}

/// The rows of `ids` that the snapshot still has, in `ids` order.
pub(crate) fn resolve_targets<'a>(
    snapshot: Option<&'a Snapshot>,
    ids: &[String],
) -> Vec<Option<&'a TargetRow>> {
    ids.iter()
        .map(|id| snapshot.and_then(|snapshot| snapshot.target(id)))
        .collect()
}

/// One batch per requested target, in request order, with nothing planned
/// yet. An id the snapshot no longer has becomes a batch that says so.
pub(crate) fn preset_batches<F>(
    targets: &[Option<&TargetRow>],
    ids: &[String],
    write_mode: F,
) -> Vec<BatchPreview>
where
    F: Fn(&TargetRow) -> SyncModeLabel,
{
    ids.iter()
        .zip(targets)
        .map(|(id, target)| match target {
            Some(target) => BatchPreview {
                target_id: target.id.clone(),
                target_label: target_label(target),
                write_mode: write_mode(target),
                ..BatchPreview::default()
            },
            None => BatchPreview {
                target_id: id.clone(),
                target_label: id.clone(),
                error: Some(format!("target not found: {id}")),
                ..BatchPreview::default()
            },
        })
        .collect()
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

#[derive(Clone, Debug)]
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
            source_ref: skill.source_ref.clone(),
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

/// Every agent as [`universal`](crate::universal) sees it: its adapter, and
/// whether the user disabled it.
pub(crate) fn agent_facts(store: &SkillStore) -> Vec<crate::universal::AgentFacts> {
    let disabled: std::collections::HashSet<String> = tool_service::get_disabled_tools(store)
        .into_iter()
        .collect();
    tool_adapters::all_tool_adapters(store)
        .into_iter()
        .map(|adapter| {
            let installed = adapter.is_installed();
            let skills_dir = adapter.skills_dir();
            let has_path_override = adapter.has_path_override();
            crate::universal::AgentFacts {
                installed,
                skills_dir,
                has_path_override,
                enabled: !disabled.contains(&adapter.key),
                key: adapter.key,
                display_name: adapter.display_name,
                relative_skills_dir: adapter.relative_skills_dir,
                additional_scan_dirs: adapter.additional_scan_dirs,
            }
        })
        .collect()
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

/// Where the library is, as the header shows it: `central_repo::skills_dir()`
/// with the home directory written as `~`. Read on every snapshot, since the
/// user can relocate the library in the desktop app while the TUI is open.
pub(crate) fn library_label() -> String {
    let dir = app_lib::core::central_repo::skills_dir();
    match dirs::home_dir() {
        Some(home) => home_label(&dir, &home),
        None => display_path(&dir),
    }
}

#[cfg(test)]
pub mod fake {
    //! A backend that answers from a snapshot the test wrote by hand.

    use super::*;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use crate::model::ProjectOnlyRow;

    /// How often the fake was asked to plan or run something, so a test can
    /// prove a guard refused before the backend was reached.
    #[derive(Default)]
    pub struct Calls {
        pub preview: std::cell::Cell<usize>,
        pub execute: std::cell::Cell<usize>,
        pub preset_preview: std::cell::Cell<usize>,
        pub preset_execute: std::cell::Cell<usize>,
        pub set_skill_enabled: std::cell::Cell<usize>,
        pub plan_import: std::cell::Cell<usize>,
        pub run_import: std::cell::Cell<usize>,
        /// What the fake's next plan answers.
        pub import_action: std::cell::Cell<ImportAction>,
    }

    pub struct FakeBackend {
        mode: ModeInfo,
        snapshot: Snapshot,
        calls: Rc<Calls>,
        broken: bool,
    }

    impl FakeBackend {
        pub fn boxed(mode: ModeInfo, snapshot: Snapshot) -> Box<dyn Backend> {
            Self::counted(mode, snapshot).0
        }

        /// The backend, and its call counters.
        pub fn counted(mode: ModeInfo, snapshot: Snapshot) -> (Box<dyn Backend>, Rc<Calls>) {
            let calls = Rc::new(Calls::default());
            (
                Box::new(Self {
                    mode,
                    snapshot,
                    calls: calls.clone(),
                    broken: false,
                }),
                calls,
            )
        }

        /// A backend whose snapshot cannot be read: a library that is not
        /// available when the app starts.
        pub fn broken(mode: ModeInfo) -> Box<dyn Backend> {
            Box::new(Self {
                mode,
                snapshot: Snapshot::default(),
                calls: Rc::new(Calls::default()),
                broken: true,
            })
        }
    }

    impl Backend for FakeBackend {
        fn mode(&self) -> &ModeInfo {
            &self.mode
        }

        fn snapshot(&self) -> anyhow::Result<Snapshot> {
            if self.broken {
                Err(anyhow::anyhow!("database is locked"))
            } else {
                Ok(self.snapshot.clone())
            }
        }

        fn preview(&self, batches: &[Batch]) -> Preview {
            self.calls.preview.set(self.calls.preview.get() + 1);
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
            self.calls.execute.set(self.calls.execute.get() + 1);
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

        /// One batch per requested target; every member is a create (deploy)
        /// or a removal (undeploy).
        fn preset_preview(&self, req: &PresetRequest) -> Preview {
            self.calls
                .preset_preview
                .set(self.calls.preset_preview.get() + 1);
            let preset = self.snapshot.presets.iter().find(|p| p.id == req.preset_id);
            let targets = resolve_targets(Some(&self.snapshot), &req.targets);
            let sync_mode = self.snapshot.sync_mode;
            let mut preview = Preview {
                batches: preset_batches(&targets, &req.targets, move |_| sync_mode),
            };
            for id in preset
                .map(|preset| preset.skill_ids.as_slice())
                .unwrap_or(&[])
            {
                let name = self
                    .snapshot
                    .skills
                    .iter()
                    .find(|skill| &skill.id == id)
                    .map(|skill| skill.name.clone())
                    .unwrap_or_else(|| id.clone());
                for batch in &mut preview.batches {
                    if req.deploy {
                        batch
                            .creates
                            .push((name.clone(), PathBuf::from(format!("/new/{id}"))));
                    } else {
                        batch.removes.push(PlannedRemoval {
                            skill_id: id.clone(),
                            skill: name.clone(),
                            path: PathBuf::from(format!("/old/{id}")),
                            sync_status: Some("in_sync".to_string()),
                            safe: true,
                        });
                    }
                }
            }
            preview
        }

        fn preset_execute(&self, req: &PresetRequest, _force_remove: bool) -> Outcome {
            self.calls
                .preset_execute
                .set(self.calls.preset_execute.get() + 1);
            let members = self
                .snapshot
                .presets
                .iter()
                .find(|preset| preset.id == req.preset_id)
                .map(|preset| preset.skill_ids.clone())
                .unwrap_or_default();
            Outcome {
                done: req
                    .targets
                    .iter()
                    .flat_map(|target| {
                        members
                            .iter()
                            .map(move |skill| (target.clone(), skill.clone()))
                    })
                    .collect(),
                failed: None,
                preserved: Vec::new(),
            }
        }

        fn set_skill_enabled(&self, _request: &EnableRequest) -> Result<(), String> {
            self.calls
                .set_skill_enabled
                .set(self.calls.set_skill_enabled.get() + 1);
            Ok(())
        }

        /// The row's own name as the library name; `Overwrite` comes with a
        /// refusal, as the library's dry run gives one.
        fn plan_import(&self, request: &ImportRequest) -> Result<ImportPlan, String> {
            self.calls.plan_import.set(self.calls.plan_import.get() + 1);
            let row = self
                .snapshot
                .project_only
                .iter()
                .find(|row| row.relative_path == request.relative_path);
            let name = row.map(|row| row.name.clone()).unwrap_or_default();
            let action = self.calls.import_action.get();
            Ok(ImportPlan {
                action,
                central_path: (action != ImportAction::Create).then(|| format!("/library/{name}")),
                refusal: (action == ImportAction::Overwrite)
                    .then(|| format!("Refusing to overwrite the library copy of \"{name}\"")),
                name,
            })
        }

        fn run_import(&self, request: &ImportRequest, _force: bool) -> Result<ImportDone, String> {
            self.calls.run_import.set(self.calls.run_import.get() + 1);
            let action = self.calls.import_action.get();
            Ok(ImportDone {
                action,
                name: request.relative_path.clone(),
                central_path: Some(format!("/library/{}", request.relative_path)),
            })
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
            relative_path: Some(path.rsplit('/').next().unwrap_or("skill").to_string()),
            sync_status: Some(sync_status.to_string()),
            enabled,
            link: crate::model::LinkKind::Link,
        })
    }

    pub fn preset(id: &str, name: &str, skill_ids: &[&str]) -> PresetRow {
        PresetRow {
            id: id.to_string(),
            name: name.to_string(),
            skill_ids: skill_ids.iter().map(|id| id.to_string()).collect(),
        }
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
                    source_ref: None,
                    central_path: PathBuf::from("/library/brainstorming"),
                    cells,
                },
                SkillRow {
                    id: "skill-code-review".to_string(),
                    name: "code-review".to_string(),
                    description: None,
                    tags: Vec::new(),
                    source_type: "local".to_string(),
                    source_ref: None,
                    central_path: PathBuf::from("/library/code-review"),
                    cells: half,
                },
            ],
            project_only: vec![ProjectOnlyRow {
                name: "my-local-skill".to_string(),
                description: Some("Only in this workspace".to_string()),
                tags: Vec::new(),
                relative_path: "my-local-skill".to_string(),
                target_id: "claude_code".to_string(),
                path: PathBuf::from("/home/me/code/foo/.claude/skills/my-local-skill"),
            }],
            presets: Vec::new(),
            library_label: "~/.skills-manager/skills".to_string(),
        }
    }

    /// The snapshot with two presets: `p1` holds both library skills, `p2`
    /// code-review and a skill the library no longer has.
    pub fn preset_snapshot() -> Snapshot {
        let mut snapshot = snapshot();
        snapshot.presets = vec![
            preset(
                "p1",
                "Web Dev",
                &["skill-brainstorming", "skill-code-review"],
            ),
            preset("p2", "Data", &["skill-code-review", "skill-gone"]),
        ];
        snapshot
    }

    /// An app over `snapshot`, with its call counters.
    pub fn counted_with(
        lang: crate::i18n::Lang,
        snapshot: Snapshot,
    ) -> (crate::app::App, Rc<Calls>) {
        counted_in_mode(
            &ModeInfo::Project {
                record: project_record("foo"),
                via_ancestor: true,
            },
            lang,
            snapshot,
        )
    }

    /// The same in an explicit mode.
    pub fn counted_in_mode(
        mode: &ModeInfo,
        lang: crate::i18n::Lang,
        snapshot: Snapshot,
    ) -> (crate::app::App, Rc<Calls>) {
        let (backend, calls) = FakeBackend::counted(mode.clone(), snapshot);
        (started(backend, lang), calls)
    }

    /// An app whose first frame was drawn and whose first snapshot was read,
    /// as it is once the event loop has started: what a test wants to send
    /// keys to. Works over a real backend too.
    pub fn started(backend: Box<dyn Backend>, lang: crate::i18n::Lang) -> crate::app::App {
        let mut app = crate::app::App::new(backend, lang).expect("no snapshot read yet");
        if let Some(job) = app.take_job() {
            app.run_job(job);
        }
        app
    }

    /// An app with the two presets of [`preset_snapshot`].
    pub fn preset_app(lang: crate::i18n::Lang) -> crate::app::App {
        counted_with(lang, preset_snapshot()).0
    }

    pub fn app(lang: crate::i18n::Lang) -> crate::app::App {
        let mode = ModeInfo::Project {
            record: project_record("foo"),
            via_ancestor: true,
        };
        started(FakeBackend::boxed(mode, snapshot()), lang)
    }
}
