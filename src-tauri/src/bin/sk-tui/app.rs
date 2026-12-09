//! Input → state. Nothing here touches the terminal: [`App::on_key`] is the
//! only entry point for input and [`App::render`] hands the frame to `ui`.
//!
//! Writing to disk happens in exactly one place, [`App::run_job`], and only
//! through [`Backend::execute`] and [`Backend::preset_execute`]. The event
//! loop draws a frame, then runs the pending job, so the user sees "working…"
//! before a deployment blocks.

use std::cell::Cell;
use std::collections::BTreeSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

use crate::backend::{
    merged_keys, Backend, BatchPreview, DuplicateWarning, ExecutePlan, ModeInfo, Outcome,
    PresetRequest, Preview,
};
use crate::changeset::{Batch, Changeset};
use crate::i18n::{tr, Key, Lang};
use crate::model::{target_display_order, PresetRow, Snapshot, TargetRow, Unavailable};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Targets,
    Skills,
    /// Below the skills: the presets.
    Presets,
}

/// What a preview, and the execution that may follow it, is about. A preset
/// does not go through the changeset (M5), so the two travel side by side.
#[derive(Clone, Debug)]
pub enum Pending {
    /// The changeset, batched per target.
    Changeset(Vec<Batch>),
    /// A preset operation on the selected targets.
    Preset(PresetRequest),
}

impl Pending {
    /// The targets it still acts on.
    fn target_ids(&self) -> Vec<String> {
        match self {
            Pending::Changeset(batches) => batches
                .iter()
                .map(|batch| batch.target_id.clone())
                .collect(),
            Pending::Preset(request) => request.targets.clone(),
        }
    }

    /// The same with the targets in `skip` left out, or `None` when nothing
    /// is left.
    fn without_targets(&self, skip: &[String]) -> Option<Pending> {
        match self {
            Pending::Changeset(batches) => {
                let kept: Vec<Batch> = batches
                    .iter()
                    .filter(|batch| !skip.contains(&batch.target_id))
                    .cloned()
                    .collect();
                (!kept.is_empty()).then_some(Pending::Changeset(kept))
            }
            Pending::Preset(request) => {
                let mut request = request.clone();
                request.targets.retain(|id| !skip.contains(id));
                (!request.targets.is_empty()).then_some(Pending::Preset(request))
            }
        }
    }
}

#[derive(Debug)]
pub enum Modal {
    Help,
    /// "There are N pending changes — quit anyway?"
    ConfirmQuit,
    /// The dry-run plan, waiting for `Enter`, `s` or `Esc`.
    Preview {
        preview: Preview,
        /// What the preview was generated from, so a partial execution
        /// executes what the user was shown.
        pending: Pending,
        view: ScrollView,
    },
    /// Project mode: removals that could lose content, before they are forced.
    ConfirmForce {
        preview: Preview,
        pending: Pending,
        /// Targets whose unsafe removals are in question.
        targets: Vec<String>,
        view: ScrollView,
    },
    /// A job is about to run; the next frame shows it.
    Working,
    /// What the last execution did.
    Result {
        lines: Vec<String>,
    },
    /// The preset list as a popup: what `p` opens on a terminal too short
    /// for the pane.
    PresetPicker {
        view: ScrollView,
    },
    /// The members of a preset, and how they stand on the selected targets.
    PresetMembers {
        preset: PresetRow,
        view: ScrollView,
    },
}

/// Where the list of a scrolling popup is scrolled to, and how many rows it
/// showed last time. Popups travel through `Modal`, so these are cells.
#[derive(Debug, Default, Clone)]
pub struct ScrollView {
    pub line: Cell<usize>,
    pub page: Cell<usize>,
}

impl ScrollView {
    pub fn new() -> Self {
        Self {
            line: Cell::new(0),
            page: Cell::new(1),
        }
    }

    /// Scroll by `delta` lines for a scrolling key; says whether `code` was
    /// one.
    pub fn on_key(&self, code: KeyCode) -> bool {
        let page = self.page.get().max(1) as isize;
        let delta = match code {
            KeyCode::Up | KeyCode::Char('k') => -1,
            KeyCode::Down | KeyCode::Char('j') => 1,
            KeyCode::PageUp => -page,
            KeyCode::PageDown => page,
            _ => return false,
        };
        self.line.set(self.line.get().saturating_add_signed(delta));
        true
    }
}

/// One line at the bottom; the next key press clears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusMsg {
    pub text: String,
}

/// A blocking task the event loop runs between two frames.
#[derive(Debug)]
pub enum Job {
    ExecuteChangeset(ExecutePlan),
    /// One call over all of the request's targets, as the CLI does.
    ExecutePreset {
        request: PresetRequest,
        force: bool,
    },
}

pub struct App {
    backend: Box<dyn Backend>,
    pub snapshot: Snapshot,
    pub focus: Pane,
    /// Index into [`target_display_order`], not into `snapshot.targets`.
    pub target_cursor: usize,
    /// Index into `snapshot.skills`.
    pub skill_cursor: usize,
    /// Index into `snapshot.presets`.
    pub preset_cursor: usize,
    /// Target ids, in `snapshot.targets` order.
    pub selected_targets: Vec<String>,
    pub changeset: Changeset,
    pub modal: Option<Modal>,
    pub status: Option<StatusMsg>,
    pub lang: Lang,
    pub should_quit: bool,
    /// How many rows each pane showed last time, and where its list is
    /// scrolled to. `render` takes `&self`, so these are cells.
    pub targets_page: Cell<usize>,
    pub skills_page: Cell<usize>,
    pub presets_page: Cell<usize>,
    pub target_scroll: Cell<usize>,
    pub skill_scroll: Cell<usize>,
    pub preset_scroll: Cell<usize>,
    /// The terminal's height at the last frame. The loop draws before it
    /// reads a key, so `p` always knows whether the terminal is short; until
    /// a frame exists, "tall" is assumed.
    pub area_height: Cell<u16>,
    pending_job: Option<Job>,
}

impl App {
    pub fn new(backend: Box<dyn Backend>, lang: Lang) -> anyhow::Result<Self> {
        let snapshot = backend.snapshot()?;
        // What the user picked last time, as far as it is still selectable.
        let remembered = backend.load_last_targets();
        let mut selected_targets: Vec<String> = snapshot
            .targets
            .iter()
            .filter(|target| target.selectable && remembered.contains(&target.id))
            .map(|target| target.id.clone())
            .collect();
        if selected_targets.is_empty() {
            selected_targets = snapshot
                .targets
                .iter()
                .find(|target| target.selectable)
                .map(|target| vec![target.id.clone()])
                .unwrap_or_default();
        }
        Ok(Self {
            backend,
            snapshot,
            focus: Pane::Targets,
            target_cursor: 0,
            skill_cursor: 0,
            preset_cursor: 0,
            selected_targets,
            changeset: Changeset::default(),
            modal: None,
            status: None,
            lang,
            should_quit: false,
            targets_page: Cell::new(1),
            skills_page: Cell::new(1),
            presets_page: Cell::new(1),
            target_scroll: Cell::new(0),
            skill_scroll: Cell::new(0),
            preset_scroll: Cell::new(0),
            area_height: Cell::new(u16::MAX),
            pending_job: None,
        })
    }

    pub fn mode(&self) -> &ModeInfo {
        self.backend.mode()
    }

    pub fn render(&self, frame: &mut Frame<'_>) {
        ui::render(frame, self);
    }

    pub fn is_selected(&self, target_id: &str) -> bool {
        self.selected_targets.iter().any(|id| id == target_id)
    }

    pub fn current_target(&self) -> Option<&TargetRow> {
        let order = target_display_order(&self.snapshot.targets);
        let index = *order.get(self.target_cursor)?;
        self.snapshot.targets.get(index)
    }

    pub fn current_skill(&self) -> Option<&crate::model::SkillRow> {
        self.snapshot.skills.get(self.skill_cursor)
    }

    pub fn current_preset(&self) -> Option<&PresetRow> {
        self.snapshot.presets.get(self.preset_cursor)
    }

    /// The selected targets, as the changeset wants them.
    pub fn selected_target_rows(&self) -> Vec<&TargetRow> {
        self.selected_targets
            .iter()
            .filter_map(|id| self.snapshot.target(id))
            .collect()
    }

    /// Every input goes through here, and nothing here may panic: a failed
    /// reload ends up in the status line instead.
    pub fn on_key(&mut self, key: KeyEvent) {
        self.status = None;

        if self.modal.is_some() {
            self.on_modal_key(key);
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            // Ctrl-C quits; no other chord does anything, so a stray modifier
            // cannot move the cursor or quit by accident.
            if key.code == KeyCode::Char('c') {
                self.request_quit();
            }
            return;
        }

        match key.code {
            KeyCode::Tab => self.focus = next_pane(self.focus),
            KeyCode::BackTab => self.focus = previous_pane(self.focus),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-(self.page() as isize)),
            KeyCode::PageDown => self.move_cursor(self.page() as isize),
            KeyCode::Char('g') => self.set_cursor(0),
            KeyCode::Char('G') => self.set_cursor(usize::MAX),
            KeyCode::Char(' ') if self.focus == Pane::Targets => self.toggle_target(),
            KeyCode::Char('x') if self.focus == Pane::Targets => self.only_current_target(),
            KeyCode::Char(' ') if self.focus == Pane::Skills => self.toggle_skill(),
            // Presets are deployed and undone as a whole, straight to a
            // preview: there is nothing to tick first.
            KeyCode::Enter if self.focus == Pane::Presets => {
                self.preset_action(PresetAction::Deploy);
            }
            KeyCode::Char('d') if self.focus == Pane::Presets => {
                self.preset_action(PresetAction::Deploy);
            }
            KeyCode::Char('u') if self.focus == Pane::Presets => {
                self.preset_action(PresetAction::Undeploy);
            }
            KeyCode::Char('v') if self.focus == Pane::Presets => {
                self.preset_action(PresetAction::Members);
            }
            KeyCode::Char('a') => self.open_preview(),
            KeyCode::Char('c') => self.clear_changeset(),
            KeyCode::Char('p') => self.open_presets(),
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char('q') | KeyCode::Esc => self.request_quit(),
            _ => {}
        }
    }

    /// A job the event loop should run before the next frame.
    pub fn take_job(&mut self) -> Option<Job> {
        self.pending_job.take()
    }

    /// Run a blocking job. The frame that said "working…" has been drawn by
    /// the time this is called.
    pub fn run_job(&mut self, job: Job) {
        match job {
            Job::ExecuteChangeset(plan) => {
                let outcome = self.backend.execute(&plan);
                self.after_execute(outcome, |target, skill| {
                    plan.batches.iter().any(|batch| {
                        batch.target_id == target && batch.add.iter().any(|id| id == skill)
                    })
                });
            }
            Job::ExecutePreset { request, force } => {
                let outcome = self.backend.preset_execute(&request, force);
                self.after_execute(outcome, |_, _| request.deploy);
            }
        }
    }

    /// Reload, drop what took effect, remember the selection, and say what
    /// happened. The disk and the database decide what completed — not
    /// `Outcome::done`, because a refused global deployment still applied its
    /// other pairs.
    ///
    /// `was_add` tells a deployment from a removal for a completed pair.
    fn after_execute(&mut self, outcome: Outcome, was_add: impl Fn(&str, &str) -> bool) {
        let mut lines = Vec::new();

        let reload_error = match self.backend.snapshot() {
            Ok(snapshot) => {
                self.snapshot = snapshot;
                self.order_selection();
                self.clamp_cursors();
                self.changeset.reconcile(&self.snapshot);
                None
            }
            Err(err) => Some(format!("{err:#}")),
        };

        if !outcome.done.is_empty() {
            self.backend.save_last_targets(&self.selected_targets);
        }

        let mut adds = 0usize;
        let mut removes = 0usize;
        for (target, skill) in &outcome.done {
            if was_add(target, skill) {
                adds += 1;
            } else {
                removes += 1;
            }
        }
        lines.push(format!(
            "{}  +{adds}  −{removes}",
            tr(self.lang, Key::ResultDone)
        ));
        if let Some((target, message)) = &outcome.failed {
            // An empty target is a failure of the whole request, a preset's.
            if target.is_empty() {
                lines.push(message.clone());
            } else {
                let label = self
                    .snapshot
                    .target(target)
                    .map(|target| target.dir_label.clone())
                    .unwrap_or_else(|| target.clone());
                lines.push(format!("{label}: {message}"));
            }
        }
        if !outcome.preserved.is_empty() {
            lines.push(tr(self.lang, Key::ResultPreserved).to_string());
            lines.extend(outcome.preserved.iter().map(|path| format!("  {path}")));
        }
        if let Some(error) = reload_error {
            lines.push(error);
        }
        self.modal = Some(Modal::Result { lines });
    }

    fn on_modal_key(&mut self, key: KeyEvent) {
        // Ctrl-C is not a way out of a modal that is asking a question; the
        // answer has to be given with a key the modal understands.
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return;
        }
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::Help => {
                if matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
                ) {
                    self.modal = None;
                } else {
                    self.modal = Some(Modal::Help);
                }
            }
            Modal::ConfirmQuit => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => self.should_quit = true,
                _ => {}
            },
            Modal::Working => self.modal = Some(Modal::Working),
            Modal::Result { lines } => {
                if matches!(key.code, KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q')) {
                    self.modal = None;
                } else {
                    self.modal = Some(Modal::Result { lines });
                }
            }
            Modal::Preview {
                preview,
                pending,
                view,
            } => self.on_preview_key(key, preview, pending, view),
            Modal::ConfirmForce {
                preview,
                pending,
                targets,
                view,
            } => self.on_confirm_force_key(key, preview, pending, targets, view),
            Modal::PresetPicker { view } => self.on_picker_key(key, view),
            Modal::PresetMembers { preset, view } => self.on_members_key(key, preset, view),
        }
    }

    fn on_preview_key(
        &mut self,
        key: KeyEvent,
        preview: Preview,
        pending: Pending,
        view: ScrollView,
    ) {
        match key.code {
            KeyCode::Esc => return,
            // With nothing to dedupe this is no key at all: the plan stays.
            KeyCode::Char('D') if self.on_dedupe_key(&preview, &pending) => return,
            KeyCode::Enter => {
                if preview.batches.iter().any(|batch| batch.is_blocked()) {
                    // A blocked plan cannot be executed; `s` is the way to run
                    // the batches that are clear.
                    self.status = Some(StatusMsg {
                        text: tr(self.lang, Key::StatusPreviewBlocked).to_string(),
                    });
                } else {
                    self.confirm_or_execute(preview, pending, None);
                    return;
                }
            }
            // `s` means "skip the blocked targets", so it does nothing when
            // there are none: a stray key press must not start a deployment.
            KeyCode::Char('s') if preview.batches.iter().any(|batch| batch.is_blocked()) => {
                let blocked: Vec<String> = preview
                    .batches
                    .iter()
                    .filter(|batch| batch.is_blocked())
                    .map(|batch| batch.target_id.clone())
                    .collect();
                match pending.without_targets(&blocked) {
                    Some(clear) => {
                        self.confirm_or_execute(preview, clear, None);
                        return;
                    }
                    None => {
                        self.status = Some(StatusMsg {
                            text: tr(self.lang, Key::StatusNothingToExecute).to_string(),
                        })
                    }
                }
            }
            code => {
                view.on_key(code);
            }
        };
        self.modal = Some(Modal::Preview {
            preview,
            pending,
            view,
        });
    }

    /// `D` in a plan preview (global mode): every copy a reader of
    /// `~/.agents/skills` would load next to the universal copy is dropped
    /// from the changeset, or — where the same changeset was about to add it
    /// — no longer added. The preview is then made again. A preset does not
    /// go through the changeset, so its preview only shows the warnings.
    /// Says whether the key was acted on.
    fn on_dedupe_key(&mut self, preview: &Preview, pending: &Pending) -> bool {
        if !matches!(pending, Pending::Changeset(_)) {
            return false;
        }
        let duplicates: Vec<DuplicateWarning> = preview
            .batches
            .iter()
            .flat_map(BatchPreview::duplicates)
            .cloned()
            .collect();
        if duplicates.is_empty() {
            return false;
        }
        for warning in &duplicates {
            if let Some(row) = self
                .snapshot
                .skills
                .iter()
                .find(|skill| skill.id == warning.skill_id)
            {
                self.changeset.set_off(row, &warning.own_target_id);
            }
        }
        // Made from the changeset, so it shows the removals just added.
        self.open_preview();
        true
    }

    /// Unsafe removals need a second, explicit confirmation before anything
    /// is written — the same "confirm, then delete" the desktop app uses.
    fn confirm_or_execute(
        &mut self,
        preview: Preview,
        pending: Pending,
        force: Option<BTreeSet<String>>,
    ) {
        if force.is_none() {
            let targets = self.targets_with_unsafe_removals(&preview, &pending);
            if !targets.is_empty() {
                self.modal = Some(Modal::ConfirmForce {
                    preview,
                    pending,
                    targets,
                    view: ScrollView::new(),
                });
                return;
            }
        }
        self.start_execute(pending, force.unwrap_or_default());
    }

    /// The targets `pending` still acts on whose plan holds a removal that
    /// could lose content.
    fn targets_with_unsafe_removals(&self, preview: &Preview, pending: &Pending) -> Vec<String> {
        pending
            .target_ids()
            .into_iter()
            .filter(|id| {
                preview
                    .batches
                    .iter()
                    .any(|batch| &batch.target_id == id && !batch.unsafe_removals().is_empty())
            })
            .collect()
    }

    fn on_confirm_force_key(
        &mut self,
        key: KeyEvent,
        preview: Preview,
        pending: Pending,
        targets: Vec<String>,
        view: ScrollView,
    ) {
        match key.code {
            // Upper case on purpose: forcing a deletion must not be one
            // stray key press away.
            KeyCode::Char('F') => {
                let force: BTreeSet<String> = targets.iter().cloned().collect();
                self.start_execute(pending, force);
            }
            // With every target in question skipped there is nothing left to
            // run: back to the plan, which is what `Esc` does too.
            KeyCode::Char('s') => match skip_unsafe(&pending, &preview, &targets) {
                Some(kept) => self.start_execute(kept, BTreeSet::new()),
                None => {
                    self.status = Some(StatusMsg {
                        text: tr(self.lang, Key::StatusNothingToExecute).to_string(),
                    });
                    self.modal = Some(Modal::Preview {
                        preview,
                        pending,
                        view,
                    });
                }
            },
            // Back to the plan.
            KeyCode::Esc => {
                self.modal = Some(Modal::Preview {
                    preview,
                    pending,
                    view,
                })
            }
            code => {
                view.on_key(code);
                self.modal = Some(Modal::ConfirmForce {
                    preview,
                    pending,
                    targets,
                    view,
                });
            }
        }
    }

    /// The preset list as a popup. It shares the pane's cursor, so closing
    /// and reopening it keeps the place, and acts on the same keys.
    fn on_picker_key(&mut self, key: KeyEvent, view: ScrollView) {
        // A refusal only sets the status line, which the popup leaves visible:
        // the list stays open for another try.
        let picker = |view: &ScrollView| Modal::PresetPicker { view: view.clone() };
        let mut move_by: Option<isize> = None;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('p') => return,
            KeyCode::Up | KeyCode::Char('k') => move_by = Some(-1),
            KeyCode::Down | KeyCode::Char('j') => move_by = Some(1),
            KeyCode::PageUp => move_by = Some(-(view.page.get().max(1) as isize)),
            KeyCode::PageDown => move_by = Some(view.page.get().max(1) as isize),
            KeyCode::Char('g') => self.preset_cursor = 0,
            KeyCode::Char('G') => {
                self.preset_cursor = usize::MAX;
                self.clamp_preset_cursor();
            }
            KeyCode::Enter | KeyCode::Char('d') => {
                if !self.preset_action(PresetAction::Deploy) {
                    self.modal = Some(picker(&view));
                }
                return;
            }
            KeyCode::Char('u') => {
                if !self.preset_action(PresetAction::Undeploy) {
                    self.modal = Some(picker(&view));
                }
                return;
            }
            KeyCode::Char('v') => {
                if !self.preset_action(PresetAction::Members) {
                    self.modal = Some(picker(&view));
                }
                return;
            }
            _ => {}
        }
        if let Some(delta) = move_by {
            let len = self.snapshot.presets.len();
            self.preset_cursor = if len == 0 {
                0
            } else {
                (self.preset_cursor as isize + delta).clamp(0, len as isize - 1) as usize
            };
        }
        self.modal = Some(picker(&view));
    }

    fn on_members_key(&mut self, key: KeyEvent, preset: PresetRow, view: ScrollView) {
        match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => return,
            code => {
                view.on_key(code);
            }
        };
        self.modal = Some(Modal::PresetMembers { preset, view });
    }

    fn start_execute(&mut self, pending: Pending, force: BTreeSet<String>) {
        self.modal = Some(Modal::Working);
        self.pending_job = Some(match pending {
            Pending::Changeset(batches) => Job::ExecuteChangeset(ExecutePlan {
                batches,
                force_remove_targets: force,
            }),
            Pending::Preset(request) => Job::ExecutePreset {
                request,
                force: !force.is_empty(),
            },
        });
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    /// `p`: the pane on a terminal with room for it, its list as a popup on
    /// a short one.
    fn open_presets(&mut self) {
        if self.snapshot.presets.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusNoPresets).to_string(),
            });
            return;
        }
        if self.area_height.get() < ui::presets::SHORT_TERMINAL {
            self.modal = Some(Modal::PresetPicker {
                view: ScrollView::new(),
            });
        } else {
            self.focus = Pane::Presets;
        }
    }

    /// Act on the preset under the cursor. Returns whether a modal took
    /// over; a refusal only sets the status line.
    fn preset_action(&mut self, action: PresetAction) -> bool {
        let Some(preset) = self.current_preset().cloned() else {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusNoPresets).to_string(),
            });
            return false;
        };
        if action == PresetAction::Members {
            self.modal = Some(Modal::PresetMembers {
                preset,
                view: ScrollView::new(),
            });
            return true;
        }
        let deploy = action == PresetAction::Deploy;
        // Two kinds of operation do not mix: what is pending has to be
        // executed or dropped first.
        if !self.changeset.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusPresetNeedsEmptyChangeset).to_string(),
            });
            return false;
        }
        if self.selected_targets.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::SelectTargetsHint).to_string(),
            });
            return false;
        }
        if preset.skill_ids.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusPresetEmpty).to_string(),
            });
            return false;
        }
        // Deployment needs an agent to write to; a removal passes every
        // member of the directory (global mode), so that is what it needs.
        let keys = merged_keys(&self.selected_target_rows(), |target| {
            if deploy {
                &target.deploy_keys
            } else {
                &target.member_keys
            }
        });
        if keys.is_empty() {
            // An empty list would deploy to every installed agent.
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusPresetNoAgents).to_string(),
            });
            return false;
        }

        let request = PresetRequest {
            preset_id: preset.id,
            deploy,
            targets: self.selected_targets.clone(),
        };
        let preview = self.backend.preset_preview(&request);
        self.modal = Some(Modal::Preview {
            preview,
            pending: Pending::Preset(request),
            view: ScrollView::new(),
        });
        true
    }

    fn clamp_preset_cursor(&mut self) {
        let len = self.snapshot.presets.len();
        self.preset_cursor = if len == 0 {
            0
        } else {
            self.preset_cursor.min(len - 1)
        };
    }

    fn page(&self) -> usize {
        match self.focus {
            Pane::Targets => self.targets_page.get().max(1),
            Pane::Skills => self.skills_page.get().max(1),
            Pane::Presets => self.presets_page.get().max(1),
        }
    }

    fn pane_len(&self) -> usize {
        match self.focus {
            Pane::Targets => target_display_order(&self.snapshot.targets).len(),
            Pane::Skills => self.snapshot.skills.len(),
            Pane::Presets => self.snapshot.presets.len(),
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.pane_len();
        let current = match self.focus {
            Pane::Targets => self.target_cursor,
            Pane::Skills => self.skill_cursor,
            Pane::Presets => self.preset_cursor,
        };
        let next = if len == 0 {
            0
        } else {
            current.saturating_add_signed(delta).min(len - 1)
        };
        self.set_cursor(next);
    }

    fn set_cursor(&mut self, index: usize) {
        let len = self.pane_len();
        let index = if len == 0 { 0 } else { index.min(len - 1) };
        match self.focus {
            Pane::Targets => self.target_cursor = index,
            Pane::Skills => self.skill_cursor = index,
            Pane::Presets => self.preset_cursor = index,
        }
    }

    fn toggle_target(&mut self) {
        let Some(target) = self.current_target().cloned() else {
            return;
        };
        if !target.selectable {
            self.status = Some(unavailable_status(self.lang, &target));
            return;
        }
        if self.is_selected(&target.id) {
            self.selected_targets.retain(|id| *id != target.id);
        } else {
            self.selected_targets.push(target.id);
            self.order_selection();
        }
    }

    fn only_current_target(&mut self) {
        let Some(target) = self.current_target().cloned() else {
            return;
        };
        if !target.selectable {
            self.status = Some(unavailable_status(self.lang, &target));
            return;
        }
        self.selected_targets = vec![target.id];
    }

    fn toggle_skill(&mut self) {
        let Some(row) = self.current_skill().cloned() else {
            return;
        };
        if self.selected_targets.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::SelectTargetsHint).to_string(),
            });
            return;
        }
        // Cloned, because the changeset is borrowed mutably right after.
        let targets: Vec<TargetRow> = self.selected_target_rows().into_iter().cloned().collect();
        let targets: Vec<&TargetRow> = targets.iter().collect();
        self.changeset.toggle(&row, &targets);
    }

    fn clear_changeset(&mut self) {
        self.changeset.clear();
        self.status = Some(StatusMsg {
            text: tr(self.lang, Key::StatusChangesetCleared).to_string(),
        });
    }

    fn open_preview(&mut self) {
        let batches = self.changeset.batches(&self.snapshot);
        if batches.is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusNothingToExecute).to_string(),
            });
            return;
        }
        let preview = self.backend.preview(&batches);
        self.modal = Some(Modal::Preview {
            preview,
            pending: Pending::Changeset(batches),
            view: ScrollView::new(),
        });
    }

    /// Keep the selection in snapshot order, and drop ids the snapshot no
    /// longer has.
    fn order_selection(&mut self) {
        let chosen: Vec<&str> = self.selected_targets.iter().map(String::as_str).collect();
        self.selected_targets = self
            .snapshot
            .targets
            .iter()
            .filter(|target| chosen.contains(&target.id.as_str()))
            .map(|target| target.id.clone())
            .collect();
    }

    /// Refreshing needs no confirmation: what already took effect is dropped
    /// from the changeset, the rest stays pending.
    fn reload(&mut self) {
        match self.backend.snapshot() {
            Ok(snapshot) => {
                self.snapshot = snapshot;
                self.order_selection();
                self.clamp_cursors();
                self.changeset.reconcile(&self.snapshot);
                self.status = Some(StatusMsg {
                    text: tr(self.lang, Key::StatusReloaded).to_string(),
                });
            }
            // Errors from the library are shown as they are; they are not ours
            // to translate.
            Err(err) => {
                self.status = Some(StatusMsg {
                    text: format!("{err:#}"),
                });
            }
        }
    }

    fn request_quit(&mut self) {
        if self.changeset.is_empty() {
            self.should_quit = true;
            return;
        }
        // The modal itself shows the counts; nothing to add to the status line.
        self.modal = Some(Modal::ConfirmQuit);
    }

    fn clamp_cursors(&mut self) {
        let targets = target_display_order(&self.snapshot.targets).len();
        self.target_cursor = if targets == 0 {
            0
        } else {
            self.target_cursor.min(targets - 1)
        };
        let skills = self.snapshot.skills.len();
        self.skill_cursor = if skills == 0 {
            0
        } else {
            self.skill_cursor.min(skills - 1)
        };
        self.clamp_preset_cursor();
    }
}

fn next_pane(pane: Pane) -> Pane {
    match pane {
        Pane::Targets => Pane::Skills,
        Pane::Skills => Pane::Presets,
        Pane::Presets => Pane::Targets,
    }
}

fn previous_pane(pane: Pane) -> Pane {
    match pane {
        Pane::Targets => Pane::Presets,
        Pane::Skills => Pane::Targets,
        Pane::Presets => Pane::Skills,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresetAction {
    Deploy,
    Undeploy,
    Members,
}

/// What is left of `pending` when the copies in question are left alone: the
/// changeset drops the unsafe skills, a preset skips the whole target, since
/// it is deployed and undone as one.
fn skip_unsafe(pending: &Pending, preview: &Preview, targets: &[String]) -> Option<Pending> {
    match pending {
        Pending::Preset(_) => pending.without_targets(targets),
        Pending::Changeset(batches) => {
            let mut kept = Vec::new();
            for mut batch in batches.clone() {
                let unsafe_ids: Vec<String> = preview
                    .batches
                    .iter()
                    .filter(|p| p.target_id == batch.target_id)
                    .flat_map(|p| p.unsafe_removals())
                    .map(|removal| removal.skill_id.clone())
                    .collect();
                batch.remove.retain(|id| !unsafe_ids.contains(id));
                if !batch.add.is_empty() || !batch.remove.is_empty() {
                    kept.push(batch);
                }
            }
            (!kept.is_empty()).then_some(Pending::Changeset(kept))
        }
    }
}

fn unavailable_status(lang: Lang, target: &TargetRow) -> StatusMsg {
    let text = match target.unavailable {
        Some(Unavailable::UniversalNeedsOwner) => ui::universal_needs_owner(lang, target),
        Some(Unavailable::Disabled) => tr(lang, Key::StatusTargetDisabled).to_string(),
        _ => tr(lang, Key::StatusTargetNotInstalled).to_string(),
    };
    StatusMsg { text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;
    use crate::backend::{BatchPreview, Outcome, PlannedRemoval};
    use std::path::PathBuf;
    use std::rc::Rc;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn app() -> App {
        fake::app(Lang::Zh)
    }

    #[test]
    fn the_first_selectable_target_starts_selected() {
        let app = app();

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        assert_eq!(app.focus, Pane::Targets);
        assert_eq!(
            app.current_target().map(|t| t.id.clone()),
            Some("claude_code".to_string())
        );
    }

    #[test]
    fn tab_cycles_the_focus_through_the_three_panes() {
        let mut app = app();

        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.focus, Pane::Skills);
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.focus, Pane::Presets);
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.focus, Pane::Targets);

        app.on_key(key(KeyCode::BackTab));
        assert_eq!(app.focus, Pane::Presets);
        app.on_key(key(KeyCode::BackTab));
        assert_eq!(app.focus, Pane::Skills);
    }

    #[test]
    fn the_cursor_moves_within_the_focused_pane_only() {
        let mut app = app();

        app.on_key(key(KeyCode::Down));
        assert_eq!(app.target_cursor, 1);
        assert_eq!(app.skill_cursor, 0);

        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.target_cursor, 1, "the last row stays put");

        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.skill_cursor, 1);
        assert_eq!(app.target_cursor, 1);

        app.on_key(key(KeyCode::Char('g')));
        assert_eq!(app.skill_cursor, 0);
        app.on_key(key(KeyCode::Char('G')));
        assert_eq!(app.skill_cursor, 1);
    }

    #[test]
    fn space_toggles_the_target_under_the_cursor() {
        let mut app = app();

        app.on_key(key(KeyCode::Char(' ')));
        assert!(app.selected_targets.is_empty());

        app.on_key(key(KeyCode::Char(' ')));
        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
    }

    #[test]
    fn an_unavailable_target_refuses_space_and_says_why() {
        let mut app = app();
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.current_target().map(|t| t.id.clone()),
            Some("kiro".to_string())
        );

        app.on_key(key(KeyCode::Char(' ')));

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        let status = app.status.expect("the status line explains the refusal");
        assert!(status.text.contains("未安装"), "{}", status.text);
    }

    #[test]
    fn x_selects_the_current_target_and_nothing_else() {
        let mut app = app();
        app.selected_targets = vec!["claude_code".to_string(), "kiro".to_string()];

        app.on_key(key(KeyCode::Char('x')));

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
    }

    #[test]
    fn x_on_an_unavailable_target_changes_nothing() {
        let mut app = app();
        app.on_key(key(KeyCode::Down));

        app.on_key(key(KeyCode::Char('x')));

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        assert!(app.status.is_some());
    }

    #[test]
    fn space_in_the_skills_pane_toggles_the_current_skill() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        // code-review is only on claude_code, so the first toggle adds kiro…
        // except kiro is not selectable; the toggle therefore removes.
        app.on_key(key(KeyCode::Down));

        app.on_key(key(KeyCode::Char(' ')));

        assert!(!app.changeset.is_empty());
    }

    #[test]
    fn space_in_the_skills_pane_without_a_selection_asks_for_one() {
        let mut app = app();
        app.selected_targets.clear();
        app.on_key(key(KeyCode::Tab));

        app.on_key(key(KeyCode::Char(' ')));

        assert!(app.changeset.is_empty());
        assert!(app.status.is_some());
    }

    #[test]
    fn c_clears_the_changeset() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        assert!(!app.changeset.is_empty());

        app.on_key(key(KeyCode::Char('c')));

        assert!(app.changeset.is_empty());
    }

    #[test]
    fn a_with_an_empty_changeset_writes_nothing() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('a')));

        assert!(app.modal.is_none());
        assert!(app.status.is_some());
    }

    #[test]
    fn a_opens_the_preview_of_the_changeset() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));

        app.on_key(key(KeyCode::Char('a')));

        let (_, pending) = preview_of(&app);
        assert!(matches!(pending, Pending::Changeset(_)));
    }

    #[test]
    fn enter_in_the_preview_queues_the_execution_instead_of_running_it() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('a')));

        app.on_key(key(KeyCode::Enter));

        assert!(matches!(app.modal, Some(Modal::Working)));
        assert!(matches!(app.take_job(), Some(Job::ExecuteChangeset(_))));
    }

    #[test]
    fn esc_in_the_preview_returns_without_executing() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('a')));

        app.on_key(key(KeyCode::Esc));

        assert!(app.modal.is_none());
        assert!(app.take_job().is_none());
    }

    #[test]
    fn q_esc_and_ctrl_c_ask_first_when_changes_are_pending() {
        for quit in [
            key(KeyCode::Char('q')),
            key(KeyCode::Esc),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut app = app();
            app.on_key(key(KeyCode::Tab));
            app.on_key(key(KeyCode::Char(' ')));

            app.on_key(quit);

            assert!(!app.should_quit, "{quit:?} asks first");
            assert!(matches!(app.modal, Some(Modal::ConfirmQuit)), "{quit:?}");
        }
    }

    #[test]
    fn answering_no_to_the_quit_question_keeps_the_changes() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('q')));

        app.on_key(key(KeyCode::Char('n')));

        assert!(!app.should_quit);
        assert!(app.modal.is_none());
        assert!(!app.changeset.is_empty());
    }

    #[test]
    fn q_esc_and_ctrl_c_quit_when_nothing_is_pending() {
        for quit in [
            key(KeyCode::Char('q')),
            key(KeyCode::Esc),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut app = app();
            app.on_key(quit);
            assert!(app.should_quit, "{quit:?}");
        }
    }

    #[test]
    fn r_reloads_and_reports_it() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('r')));

        assert!(app.status.is_some());
        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
    }

    #[test]
    fn the_help_modal_swallows_keys_until_it_is_closed() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('?')));
        assert!(matches!(app.modal, Some(Modal::Help)));

        app.on_key(key(KeyCode::Down));
        assert_eq!(app.target_cursor, 0, "nothing moves behind the modal");

        app.on_key(key(KeyCode::Esc));
        assert!(app.modal.is_none());
        assert!(!app.should_quit, "Esc closed the modal, it did not quit");
    }

    #[test]
    fn a_status_message_lives_for_one_key_press() {
        let mut app = app();
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Char(' ')));
        assert!(app.status.is_some());

        app.on_key(key(KeyCode::Down));

        assert_eq!(app.status, None);
    }

    // ── M5: presets ─────────────────────────────────────────────────────────

    fn app_with_presets() -> App {
        fake::preset_app(Lang::Zh)
    }

    /// The preview that is open, and what it is about.
    fn preview_of(app: &App) -> (&Preview, &Pending) {
        match &app.modal {
            Some(Modal::Preview {
                preview, pending, ..
            }) => (preview, pending),
            other => panic!("no preview open: {other:?}"),
        }
    }

    /// The request of a preset preview.
    fn preset_request(pending: &Pending) -> &PresetRequest {
        match pending {
            Pending::Preset(request) => request,
            Pending::Changeset(_) => panic!("not a preset preview"),
        }
    }

    /// The preset `id` under the cursor of the Presets pane.
    fn focus_preset(app: &mut App, id: &str) {
        app.preset_cursor = app
            .snapshot
            .presets
            .iter()
            .position(|preset| preset.id == id)
            .unwrap();
        app.focus = Pane::Presets;
    }

    /// A counted app whose only preset holds brainstorming.
    fn counted_with_preset() -> (App, Rc<fake::Calls>) {
        let mut snapshot = fake::snapshot();
        snapshot.presets = vec![fake::preset("p1", "Web Dev", &["skill-brainstorming"])];
        fake::counted_with(Lang::Zh, snapshot)
    }

    #[test]
    fn p_focuses_the_presets_pane_when_the_terminal_has_room() {
        let mut app = app_with_presets();
        app.area_height.set(30);

        app.on_key(key(KeyCode::Char('p')));

        assert_eq!(app.focus, Pane::Presets);
        assert!(app.modal.is_none());
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.preset_cursor, 1);
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.preset_cursor, 1, "the last preset stays put");
    }

    #[test]
    fn p_opens_the_list_as_a_popup_on_a_short_terminal() {
        let mut app = app_with_presets();
        app.area_height.set(29);

        app.on_key(key(KeyCode::Char('p')));

        assert!(
            matches!(app.modal, Some(Modal::PresetPicker { .. })),
            "{:?}",
            app.modal
        );
        assert_eq!(app.focus, Pane::Targets, "the pane is not focused");

        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.preset_cursor, 1);
        assert!(matches!(app.modal, Some(Modal::PresetPicker { .. })));

        app.on_key(key(KeyCode::Esc));
        assert!(app.modal.is_none());
        assert_eq!(app.preset_cursor, 1, "the place is kept");
    }

    #[test]
    fn p_without_presets_says_so() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('p')));

        assert_eq!(app.focus, Pane::Targets);
        let status = app.status.expect("a status");
        assert!(status.text.contains("没有 preset"), "{status:?}");
    }

    #[test]
    fn d_opens_the_deploy_preview_of_the_current_preset() {
        let mut app = app_with_presets();

        focus_preset(&mut app, "p1");
        app.on_key(key(KeyCode::Char('d')));

        let (preview, pending) = preview_of(&app);
        let request = preset_request(pending);
        assert!(request.deploy);
        assert_eq!(request.preset_id, "p1");
        assert_eq!(request.targets, vec!["claude_code".to_string()]);
        assert_eq!(preview.batches.len(), 1);
        assert_eq!(preview.batches[0].creates.len(), 2);
        assert!(
            app.changeset.is_empty(),
            "a preset never touches the changeset"
        );
    }

    #[test]
    fn enter_is_another_way_to_deploy() {
        let mut app = app_with_presets();
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Enter));

        assert!(preset_request(preview_of(&app).1).deploy);
    }

    #[test]
    fn u_opens_the_undeploy_preview() {
        let mut app = app_with_presets();
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Char('u')));

        let (preview, pending) = preview_of(&app);
        assert!(!preset_request(pending).deploy);
        assert_eq!(preview.batches[0].removes.len(), 2);
    }

    #[test]
    fn v_shows_the_members_without_a_preview() {
        let mut app = app_with_presets();
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Char('v')));

        match &app.modal {
            Some(Modal::PresetMembers { preset, .. }) => {
                assert_eq!(preset.name, "Web Dev");
                assert_eq!(preset.skill_ids.len(), 2);
            }
            other => panic!("no members popup: {other:?}"),
        }
        assert!(app.take_job().is_none());
        app.on_key(key(KeyCode::Esc));
        assert!(app.modal.is_none());
    }

    #[test]
    fn v_works_even_with_pending_changes() {
        let mut app = app_with_presets();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        assert!(!app.changeset.is_empty());

        focus_preset(&mut app, "p1");
        app.on_key(key(KeyCode::Char('v')));

        assert!(matches!(app.modal, Some(Modal::PresetMembers { .. })));
    }

    #[test]
    fn enter_in_the_preset_preview_queues_one_preset_execution() {
        let mut app = app_with_presets();
        focus_preset(&mut app, "p1");
        app.on_key(key(KeyCode::Char('d')));

        app.on_key(key(KeyCode::Enter));

        assert!(matches!(app.modal, Some(Modal::Working)));
        match app.take_job().expect("Enter queues the execution") {
            Job::ExecutePreset { request, force } => {
                assert_eq!(request.preset_id, "p1");
                assert!(request.deploy);
                assert!(!force);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_preset_execution_ends_in_a_result_and_leaves_the_changeset_alone() {
        let (mut app, calls) = counted_with_preset();
        focus_preset(&mut app, "p1");
        app.on_key(key(KeyCode::Char('d')));
        app.on_key(key(KeyCode::Enter));
        let job = app.take_job().expect("Enter queues the execution");

        app.run_job(job);

        assert_eq!(calls.preset_preview.get(), 1);
        assert_eq!(calls.preset_execute.get(), 1);
        assert_eq!(calls.execute.get(), 0, "the changeset was not executed");
        assert!(app.changeset.is_empty());
        match &app.modal {
            Some(Modal::Result { lines }) => {
                assert_eq!(lines, &["已完成  +1  −0".to_string()], "{lines:?}");
            }
            other => panic!("{other:?}"),
        }

        // An undeploy of the same preset counts a removal.
        app.on_key(key(KeyCode::Enter));
        app.on_key(key(KeyCode::Char('u')));
        app.on_key(key(KeyCode::Enter));
        let job = app.take_job().expect("Enter queues the undeploy");

        app.run_job(job);

        match &app.modal {
            Some(Modal::Result { lines }) => assert_eq!(lines[0], "已完成  +0  −1"),
            other => panic!("{other:?}"),
        }
    }

    /// R5: a pending changeset and a preset operation do not mix, and the
    /// backend is never asked.
    #[test]
    fn a_pending_changeset_refuses_a_preset_operation_before_the_backend() {
        for pressed in [KeyCode::Char('d'), KeyCode::Char('u'), KeyCode::Enter] {
            let (mut app, calls) = counted_with_preset();
            app.on_key(key(KeyCode::Tab));
            app.on_key(key(KeyCode::Char(' ')));
            assert!(!app.changeset.is_empty());
            focus_preset(&mut app, "p1");

            app.on_key(key(pressed));

            assert!(app.modal.is_none(), "{pressed:?} opens no preview");
            let status = app.status.expect("{pressed:?} says why");
            assert!(status.text.contains("请先执行"), "{status:?}");
            assert_eq!(calls.preset_preview.get(), 0);
            assert_eq!(calls.preset_execute.get(), 0);
            assert!(!app.changeset.is_empty(), "the pending changes stay");
        }
    }

    #[test]
    fn a_pending_changeset_refuses_d_from_the_picker_too() {
        let (mut app, calls) = counted_with_preset();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.area_height.set(24);
        app.focus = Pane::Targets;
        app.on_key(key(KeyCode::Char('p')));

        app.on_key(key(KeyCode::Char('d')));

        assert!(matches!(app.modal, Some(Modal::PresetPicker { .. })));
        let status = app.status.expect("the status line, below the popup");
        assert!(status.text.contains("请先执行"), "{status:?}");
        assert_eq!(calls.preset_preview.get(), 0);
    }

    #[test]
    fn d_from_the_picker_opens_the_preview_of_the_preset_under_the_cursor() {
        let mut app = app_with_presets();
        app.area_height.set(24);
        app.on_key(key(KeyCode::Char('p')));
        app.on_key(key(KeyCode::Char('j')));

        app.on_key(key(KeyCode::Char('d')));

        let request = preset_request(preview_of(&app).1);
        assert_eq!(request.preset_id, "p2");
        assert!(request.deploy);
    }

    /// R6: targets without an agent to deploy to are refused before the
    /// backend, which would otherwise deploy to every installed agent.
    #[test]
    fn selected_targets_without_deploy_keys_are_refused_before_the_backend() {
        let (mut app, calls) = counted_with_preset();
        for target in &mut app.snapshot.targets {
            target.deploy_keys.clear();
        }
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Char('d')));

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert!(status.text.contains("没有可用的 agent"), "{status:?}");
        assert_eq!(calls.preset_preview.get(), 0);
        assert_eq!(calls.preset_execute.get(), 0);
    }

    #[test]
    fn without_a_selected_target_a_preset_is_refused() {
        let (mut app, calls) = counted_with_preset();
        app.selected_targets.clear();
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Char('d')));

        assert!(app.modal.is_none());
        assert!(app.status.is_some());
        assert_eq!(calls.preset_preview.get(), 0);
    }

    #[test]
    fn an_empty_preset_is_refused() {
        let (mut app, calls) = counted_with_preset();
        app.snapshot.presets[0].skill_ids.clear();
        focus_preset(&mut app, "p1");

        app.on_key(key(KeyCode::Char('d')));

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert!(status.text.contains("preset 为空"), "{status:?}");
        assert_eq!(calls.preset_preview.get(), 0);
    }

    #[test]
    fn enter_on_a_blocked_preset_preview_writes_nothing_and_s_runs_the_rest() {
        let mut app = app_with_presets();
        app.modal = Some(Modal::Preview {
            preview: Preview {
                batches: vec![
                    BatchPreview {
                        target_id: "claude_code".to_string(),
                        creates: vec![("brainstorming".to_string(), PathBuf::from("/new/b"))],
                        ..BatchPreview::default()
                    },
                    BatchPreview {
                        target_id: "kiro".to_string(),
                        conflicts: vec![(PathBuf::from("/new/x"), "in the way".to_string())],
                        ..BatchPreview::default()
                    },
                ],
            },
            pending: Pending::Preset(PresetRequest {
                preset_id: "p1".to_string(),
                deploy: true,
                targets: vec!["claude_code".to_string(), "kiro".to_string()],
            }),
            view: ScrollView::new(),
        });

        app.on_key(key(KeyCode::Enter));
        assert!(app.take_job().is_none(), "Enter on a blocked plan");
        assert!(app.status.is_some());

        app.on_key(key(KeyCode::Char('s')));
        match app.take_job().expect("s queues the clear target") {
            Job::ExecutePreset { request, force } => {
                assert_eq!(request.targets, vec!["claude_code".to_string()]);
                assert!(request.deploy);
                assert!(!force);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unsafe_preset_removal_asks_first_and_s_skips_the_whole_target() {
        let mut app = app_with_presets();
        let open_undeploy_preview = |app: &mut App| {
            app.modal = Some(Modal::Preview {
                preview: Preview {
                    batches: vec![BatchPreview {
                        target_id: "claude_code".to_string(),
                        removes: vec![PlannedRemoval {
                            skill_id: "skill-brainstorming".to_string(),
                            skill: "brainstorming".to_string(),
                            path: PathBuf::from("/old/b"),
                            sync_status: Some("diverged".to_string()),
                            safe: false,
                        }],
                        ..BatchPreview::default()
                    }],
                },
                pending: Pending::Preset(PresetRequest {
                    preset_id: "p1".to_string(),
                    deploy: false,
                    targets: vec!["claude_code".to_string()],
                }),
                view: ScrollView::new(),
            });
        };

        open_undeploy_preview(&mut app);
        app.on_key(key(KeyCode::Enter));
        assert!(
            matches!(app.modal, Some(Modal::ConfirmForce { .. })),
            "{:?}",
            app.modal
        );
        assert!(app.take_job().is_none());

        // Only one target, and its removal is the unsafe one: skipping leaves
        // nothing to execute, so it is back to the plan.
        app.on_key(key(KeyCode::Char('s')));
        assert!(app.take_job().is_none());
        assert!(app.status.is_some());
        assert!(matches!(app.modal, Some(Modal::Preview { .. })));

        open_undeploy_preview(&mut app);
        app.on_key(key(KeyCode::Enter));
        app.on_key(key(KeyCode::Char('F')));
        match app.take_job().expect("F forces") {
            Job::ExecutePreset { request, force } => {
                assert_eq!(request.targets, vec!["claude_code".to_string()]);
                assert!(force);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn s_in_the_second_confirmation_skips_only_the_targets_in_question() {
        let mut app = app_with_presets();
        app.modal = Some(Modal::ConfirmForce {
            preview: Preview::default(),
            pending: Pending::Preset(PresetRequest {
                preset_id: "p1".to_string(),
                deploy: false,
                targets: vec!["claude_code".to_string(), "kiro".to_string()],
            }),
            targets: vec!["kiro".to_string()],
            view: ScrollView::new(),
        });

        app.on_key(key(KeyCode::Char('s')));

        match app.take_job().expect("s queues the rest") {
            Job::ExecutePreset { request, force } => {
                assert_eq!(request.targets, vec!["claude_code".to_string()]);
                assert!(!force);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn esc_in_the_second_confirmation_goes_back_to_the_preview() {
        let mut app = app_with_presets();
        app.modal = Some(Modal::ConfirmForce {
            preview: Preview::default(),
            pending: Pending::Preset(PresetRequest {
                preset_id: "p1".to_string(),
                deploy: true,
                targets: vec!["claude_code".to_string()],
            }),
            targets: Vec::new(),
            view: ScrollView::new(),
        });

        app.on_key(key(KeyCode::Esc));

        assert!(matches!(app.modal, Some(Modal::Preview { .. })));
        assert!(app.take_job().is_none());
    }

    /// A preset backend reports a failure for the whole request with no
    /// target: the message stands on its own, and preserved paths follow.
    #[test]
    fn a_whole_request_failure_prints_its_message_without_a_target() {
        let mut app = app();
        let outcome = Outcome {
            done: Vec::new(),
            failed: Some((String::new(), "Refusing to deploy: 1 of 2".to_string())),
            preserved: vec!["/home/me/.agents/skills/demo".to_string()],
        };

        app.after_execute(outcome, |_, _| true);

        match &app.modal {
            Some(Modal::Result { lines }) => assert_eq!(
                lines,
                &[
                    "已完成  +0  −0".to_string(),
                    "Refusing to deploy: 1 of 2".to_string(),
                    "以下路径与部署记录不一致，已保留：".to_string(),
                    "  /home/me/.agents/skills/demo".to_string(),
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    // ── M6: the universal directory ─────────────────────────────────────────

    use crate::backend::Warning;
    use crate::changeset::Op;
    use crate::universal::DuplicateWarning;

    /// The fake snapshot with `.claude/skills` as the universal directory,
    /// selectable although no reader is detected: what project mode reports.
    fn app_with_universal() -> App {
        let mut snapshot = fake::snapshot();
        let target = &mut snapshot.targets[0];
        target.is_universal = true;
        target.installed = false;
        fake::counted_with(Lang::Zh, snapshot).0
    }

    #[test]
    fn a_universal_row_without_a_detected_reader_is_selected_like_any_other() {
        let mut app = app_with_universal();
        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        assert_eq!(app.current_target().map(|t| t.installed), Some(false));

        app.on_key(key(KeyCode::Char('x')));

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        assert_eq!(app.status, None, "nothing to refuse");
    }

    /// Global mode without an owner: Space says which agents would make the
    /// directory usable, in the status line as on the row.
    #[test]
    fn space_on_the_universal_row_without_an_owner_names_the_agents_it_needs() {
        let mut snapshot = fake::snapshot();
        let kiro = &mut snapshot.targets[1];
        kiro.is_universal = true;
        kiro.member_names = vec!["Cline".to_string(), "Warp".to_string()];
        kiro.unavailable = Some(Unavailable::UniversalNeedsOwner);
        let mut app = fake::counted_with(Lang::Zh, snapshot).0;
        app.on_key(key(KeyCode::Down));
        assert_eq!(
            app.current_target().map(|t| t.id.clone()),
            Some("kiro".to_string())
        );

        app.on_key(key(KeyCode::Char(' ')));

        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        let status = app.status.expect("the refusal");
        assert!(status.text.contains("Cline 或 Warp"), "{}", status.text);
    }

    fn duplicate(skill: &str, own: &str) -> Warning {
        Warning::Duplicate(DuplicateWarning {
            skill_id: skill.to_string(),
            reader_key: "codex".to_string(),
            reader_name: "Codex".to_string(),
            own_target_id: own.to_string(),
        })
    }

    /// A plan preview over the changeset, with `warnings` on its one batch.
    fn changeset_preview(warnings: Vec<Warning>) -> Modal {
        Modal::Preview {
            preview: Preview {
                batches: vec![BatchPreview {
                    target_id: "claude_code".to_string(),
                    warnings,
                    ..BatchPreview::default()
                }],
            },
            pending: Pending::Changeset(vec![crate::changeset::Batch {
                target_id: "claude_code".to_string(),
                deploy_keys: vec!["claude_code".to_string()],
                member_keys: vec!["claude_code".to_string()],
                add: vec!["skill-brainstorming".to_string()],
                remove: Vec::new(),
            }]),
            view: ScrollView::new(),
        }
    }

    /// `D`: every duplicate is dropped from the changeset — a deployed copy
    /// gets a `Remove`, a copy the changeset was about to add is no longer
    /// added — and the preview is made again from the result. Nothing runs.
    #[test]
    fn d_in_a_changeset_preview_drops_every_duplicate_and_replans() {
        let (mut app, calls) = counted_with_preset();
        let kiro = app.snapshot.targets[1].clone();
        let brainstorming = app.snapshot.skills[0].clone();
        app.changeset.toggle(&brainstorming, &[&kiro]);
        assert_eq!(
            app.changeset.pending("kiro", "skill-brainstorming"),
            Some(Op::Add)
        );
        app.modal = Some(changeset_preview(vec![
            duplicate("skill-code-review", "claude_code"),
            duplicate("skill-brainstorming", "kiro"),
        ]));

        app.on_key(key(KeyCode::Char('D')));

        assert_eq!(
            app.changeset.pending("claude_code", "skill-code-review"),
            Some(Op::Remove),
            "a deployed copy is removed"
        );
        assert_eq!(
            app.changeset.pending("kiro", "skill-brainstorming"),
            None,
            "a copy that was only pending an Add is simply not added"
        );
        assert_eq!(calls.preview.get(), 1, "made again from the changeset");
        assert_eq!(calls.execute.get(), 0);
        assert!(
            app.take_job().is_none(),
            "D changes the plan, it does not run it"
        );
        let (_, pending) = preview_of(&app);
        let Pending::Changeset(batches) = pending else {
            panic!("a changeset preview")
        };
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].remove, vec!["skill-code-review".to_string()]);
    }

    /// A preset does not go through the changeset: its preview shows the
    /// warnings, and `D` is no key there.
    #[test]
    fn d_in_a_preset_preview_changes_nothing() {
        let (mut app, calls) = counted_with_preset();
        focus_preset(&mut app, "p1");
        app.on_key(key(KeyCode::Char('d')));
        if let Some(Modal::Preview { preview, .. }) = &mut app.modal {
            preview.batches[0]
                .warnings
                .push(duplicate("skill-brainstorming", "claude_code"));
        }
        let before = format!("{:?}", app.modal);

        app.on_key(key(KeyCode::Char('D')));

        assert!(app.changeset.is_empty());
        assert_eq!(calls.preset_preview.get(), 1, "not made again");
        assert_eq!(calls.preview.get(), 0, "and not as a changeset either");
        assert_eq!(
            format!("{:?}", app.modal),
            before,
            "the same plan is still showing"
        );
        assert!(app.take_job().is_none());
    }

    /// With nothing to dedupe, `D` is no key at all.
    #[test]
    fn d_without_duplicates_leaves_the_plan_alone() {
        let (mut app, calls) = counted_with_preset();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('a')));
        let before = app.changeset.counts();

        app.on_key(key(KeyCode::Char('D')));

        assert_eq!(app.changeset.counts(), before);
        assert_eq!(calls.preview.get(), 1, "not made again");
        assert!(matches!(app.modal, Some(Modal::Preview { .. })));
        assert!(app.take_job().is_none());
        // Still only the Antigravity kind of warning: nothing `D` acts on.
        let mut app = app_with_universal();
        app.modal = Some(changeset_preview(vec![Warning::UniversalLinks]));
        app.on_key(key(KeyCode::Char('D')));
        assert!(matches!(app.modal, Some(Modal::Preview { .. })));
        assert!(app.take_job().is_none());
    }
}
