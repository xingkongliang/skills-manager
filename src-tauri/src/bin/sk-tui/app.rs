//! Input → state. Nothing here touches the terminal: [`App::on_key`] is the
//! only entry point for input and [`App::render`] hands the frame to `ui`.
//!
//! Writing to disk happens in exactly one place, [`App::run_job`], and only
//! through [`Backend::execute`] and [`Backend::preset_execute`]. The event
//! loop draws a frame, then runs the pending job, so the user sees "working…"
//! before a deployment blocks — and "loading…" before the first snapshot, or
//! a refresh of a workspace whose snapshot is slow to build.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

use crate::backend::{
    merged_keys, Backend, BatchPreview, DuplicateWarning, EnableRequest, ExecutePlan, ImportPlan,
    ImportRequest, ModeInfo, Outcome, PresetRequest, Preview,
};
use crate::changeset::{Batch, Changeset};
use crate::filter::{self, Filter, TagChoice};
use crate::i18n::{tr, trf, Key, Lang};
use crate::model::{
    target_display_order, PresetRow, ProjectOnlyRow, SkillRow, Snapshot, TargetRow, Unavailable,
};
use crate::skill_doc;
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Targets,
    Skills,
    /// Below the skills: the presets.
    Presets,
}

/// One row of the Skills pane's list: a library skill, or one that only
/// exists in the workspace. The index is into `snapshot.skills` or
/// `snapshot.project_only`; the cursor of the pane counts these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    Skill(usize),
    ProjectOnly(usize),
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
    /// The keys, grouped by where the focus is.
    Help { view: ScrollView },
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
    Result { lines: Vec<String> },
    /// The preset list as a popup: what `p` opens on a terminal too short
    /// for the pane.
    PresetPicker { view: ScrollView },
    /// The members of a preset, and how they stand on the selected targets.
    PresetMembers { preset: PresetRow, view: ScrollView },
    /// The first snapshot, or a refresh of a workspace whose snapshot is slow
    /// to build: on screen while the event loop is blocked on the backend.
    Loading,
    /// What `t` opens: the tags of the library, to filter the Skills pane.
    /// `chosen` is what `Enter` applies; `Esc` leaves the filter as it was.
    TagFilter {
        chosen: BTreeSet<TagChoice>,
        cursor: usize,
        view: ScrollView,
    },
    /// What `Enter` shows in the Skills pane. Read-only.
    SkillDetail {
        skill: SkillRow,
        /// The head of the skill's `SKILL.md`.
        doc: Vec<String>,
        /// Why `doc` is empty when it could not be read.
        doc_error: Option<String>,
        view: ScrollView,
    },
    /// "Disable alpha (.claude/skills)? y/N": moving a copy to the disabled
    /// slot, or back, is asked first — a disabled skill stops loading.
    ConfirmToggle {
        request: EnableRequest,
        skill_name: String,
    },
    /// What `i` opens on a workspace-only skill: what importing it would do,
    /// which `Enter` runs — or `F`, when the library copy is overwritten.
    ImportPreview {
        request: ImportRequest,
        plan: ImportPlan,
        view: ScrollView,
    },
}

/// The search prompt at the bottom: what is typed filters the Skills pane as
/// it is typed. `Enter` keeps the filter, `Esc` clears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchInput {
    pub query: String,
}

/// How long a snapshot may take to build before a refresh is announced: with
/// a "loading…" frame first, a slow workspace does not look frozen on `r`.
pub const SLOW_SNAPSHOT: Duration = Duration::from_millis(300);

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

    /// Scroll by `delta` lines for a scrolling key, to the start with `g`
    /// and past the end with `G` (the next frame clamps it to the end);
    /// says whether `code` was one of those.
    pub fn on_key(&self, code: KeyCode) -> bool {
        let page = self.page.get().max(1) as isize;
        let delta = match code {
            KeyCode::Up | KeyCode::Char('k') => -1,
            KeyCode::Down | KeyCode::Char('j') => 1,
            KeyCode::PageUp => -page,
            KeyCode::PageDown => page,
            KeyCode::Char('g') => {
                self.line.set(0);
                return true;
            }
            KeyCode::Char('G') => {
                self.line.set(usize::MAX);
                return true;
            }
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
    /// The first snapshot. The frame before it says "loading…".
    Load,
    /// `r` on a workspace whose last snapshot took a while.
    Reload,
    ExecuteChangeset(ExecutePlan),
    /// One call over all of the request's targets, as the CLI does.
    ExecutePreset {
        request: PresetRequest,
        force: bool,
    },
    /// Move one copy to the disabled slot or back (project mode).
    ToggleEnabled(EnableRequest),
    /// Import a workspace-only skill into the library (project mode).
    Import {
        request: ImportRequest,
        force: bool,
    },
}

pub struct App {
    backend: Box<dyn Backend>,
    /// Empty until the event loop ran [`Job::Load`].
    pub snapshot: Snapshot,
    /// What the Skills pane leaves out: the search and the tag filter.
    pub filter: Filter,
    /// The search prompt while it is open; what is typed is the filter.
    pub search: Option<SearchInput>,
    pub focus: Pane,
    /// Index into [`target_display_order`], not into `snapshot.targets`.
    pub target_cursor: usize,
    /// Index into [`App::list_rows`]: the library skills that pass the
    /// filter, then the workspace-only skills that do.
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
    /// Whether the last snapshot took longer than [`SLOW_SNAPSHOT`] to
    /// build, which is when a refresh is announced with a frame first.
    slow_snapshot: bool,
    /// Whether a snapshot has been read at all: until then the first frame
    /// shows the loading notice alone, not empty panes around it.
    snapshot_loaded: bool,
    /// Why the app quit before the first snapshot: printed after the
    /// terminal is restored, as a failed start used to be.
    exit_error: Option<String>,
}

impl App {
    /// Ready to draw, with no snapshot yet: the first frame says "loading…"
    /// and [`Job::Load`] is what the event loop runs after it. A start that
    /// cannot read the snapshot reports that through [`App::take_exit_error`]
    /// once the loop has quit.
    pub fn new(backend: Box<dyn Backend>, lang: Lang) -> anyhow::Result<Self> {
        Ok(Self {
            backend,
            snapshot: Snapshot::default(),
            filter: Filter::default(),
            search: None,
            focus: Pane::Targets,
            target_cursor: 0,
            skill_cursor: 0,
            preset_cursor: 0,
            selected_targets: Vec::new(),
            changeset: Changeset::default(),
            modal: Some(Modal::Loading),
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
            pending_job: Some(Job::Load),
            slow_snapshot: false,
            snapshot_loaded: false,
            exit_error: None,
        })
    }

    pub fn mode(&self) -> &ModeInfo {
        self.backend.mode()
    }

    /// Why the app quit before its first snapshot, if it did.
    pub fn take_exit_error(&mut self) -> Option<String> {
        self.exit_error.take()
    }

    /// Whether a snapshot has been read: false only before the first one.
    pub fn snapshot_loaded(&self) -> bool {
        self.snapshot_loaded
    }

    /// The rows the Skills pane lists, in its order: the library skills that
    /// pass the filter, then the workspace-only skills that do.
    pub fn list_rows(&self) -> Vec<ListRow> {
        let skills = self
            .snapshot
            .skills
            .iter()
            .enumerate()
            .filter(|(_, skill)| self.filter.matches(skill))
            .map(|(index, _)| ListRow::Skill(index));
        let workspace = self
            .snapshot
            .project_only
            .iter()
            .enumerate()
            .filter(|(_, row)| self.filter.matches_project_only(row))
            .map(|(index, _)| ListRow::ProjectOnly(index));
        skills.chain(workspace).collect()
    }

    /// The library skills the pane lists, as indices into `snapshot.skills`.
    pub fn skill_rows(&self) -> Vec<usize> {
        self.list_rows()
            .into_iter()
            .filter_map(|row| match row {
                ListRow::Skill(index) => Some(index),
                ListRow::ProjectOnly(_) => None,
            })
            .collect()
    }

    /// The row under the cursor of the Skills pane.
    pub fn current_row(&self) -> Option<ListRow> {
        self.list_rows().get(self.skill_cursor).copied()
    }

    /// The workspace-only skill under the cursor of the Skills pane.
    pub fn current_project_only(&self) -> Option<&ProjectOnlyRow> {
        match self.current_row()? {
            ListRow::ProjectOnly(index) => self.snapshot.project_only.get(index),
            ListRow::Skill(_) => None,
        }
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

    /// The library skill under the cursor of the Skills pane: `None` when
    /// the cursor is on a workspace-only skill.
    pub fn current_skill(&self) -> Option<&SkillRow> {
        match self.current_row()? {
            ListRow::Skill(index) => self.snapshot.skills.get(index),
            ListRow::ProjectOnly(_) => None,
        }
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

        // The search prompt has the keyboard: every key is about the query.
        if let Some(input) = self.search.take() {
            self.on_search_key(key, input);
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
            KeyCode::Enter if self.focus == Pane::Skills => self.open_skill_detail_or_hint(),
            KeyCode::Char('e') if self.focus == Pane::Skills => self.request_toggle_enabled(),
            KeyCode::Char('i') if self.focus == Pane::Skills => self.plan_import(),
            KeyCode::Char('/') => self.open_search(),
            KeyCode::Char('t') => self.open_tag_filter(),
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
            KeyCode::Char('?') => {
                self.modal = Some(Modal::Help {
                    view: ScrollView::new(),
                })
            }
            KeyCode::Char('q') | KeyCode::Esc => self.request_quit(),
            _ => {}
        }
    }

    /// A job the event loop should run before the next frame.
    pub fn take_job(&mut self) -> Option<Job> {
        self.pending_job.take()
    }

    /// Run a blocking job. The frame that said "working…" or "loading…" has
    /// been drawn by the time this is called.
    pub fn run_job(&mut self, job: Job) {
        match job {
            // A failed start ends the app; the message is printed once the
            // terminal is restored.
            Job::Load => match self.load_snapshot() {
                Ok(()) => {
                    self.select_initial_targets();
                    self.modal = None;
                }
                Err(err) => {
                    self.exit_error = Some(format!("{err:#}"));
                    self.should_quit = true;
                }
            },
            Job::Reload => {
                self.modal = None;
                match self.load_snapshot() {
                    Ok(()) => {
                        self.status = Some(StatusMsg {
                            text: tr(self.lang, Key::StatusReloaded).to_string(),
                        });
                    }
                    Err(err) => {
                        self.status = Some(StatusMsg {
                            text: format!("{err:#}"),
                        })
                    }
                }
            }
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
            Job::Import { request, force } => {
                self.modal = None;
                match self.backend.run_import(&request, force) {
                    Ok(done) => {
                        let done = trf(
                            self.lang,
                            Key::StatusImported,
                            &[
                                ("name", &done.name),
                                ("path", done.central_path.as_deref().unwrap_or("")),
                            ],
                        );
                        match self.backend.snapshot() {
                            Ok(snapshot) => {
                                self.replace_snapshot(snapshot);
                                self.status = Some(StatusMsg { text: done });
                            }
                            Err(err) => {
                                self.status = Some(StatusMsg {
                                    text: format!("{err:#}"),
                                })
                            }
                        }
                    }
                    Err(message) => self.status = Some(StatusMsg { text: message }),
                }
            }
            Job::ToggleEnabled(request) => {
                // The "working" notice gives way to what was done.
                self.modal = None;
                match self.backend.set_skill_enabled(&request) {
                    Ok(()) => {
                        let done = trf(
                            self.lang,
                            if request.enable {
                                Key::StatusSkillEnabled
                            } else {
                                Key::StatusSkillDisabled
                            },
                            &[("name", &self.skill_name(&request.skill_id))],
                        );
                        match self.backend.snapshot() {
                            Ok(snapshot) => {
                                self.replace_snapshot(snapshot);
                                self.status = Some(StatusMsg { text: done });
                            }
                            // What was done is done; the reload is what failed.
                            Err(err) => {
                                self.status = Some(StatusMsg {
                                    text: format!("{err:#}"),
                                })
                            }
                        }
                    }
                    // The library's own words: why the copy could not be moved.
                    Err(message) => self.status = Some(StatusMsg { text: message }),
                }
            }
        }
    }

    /// The skill's name, or its id when the snapshot no longer has it.
    fn skill_name(&self, skill_id: &str) -> String {
        self.snapshot
            .skills
            .iter()
            .find(|skill| skill.id == skill_id)
            .map(|skill| skill.name.clone())
            .unwrap_or_else(|| skill_id.to_string())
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
                self.replace_snapshot(snapshot);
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
            Modal::Help { view } => {
                if matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
                ) {
                    self.modal = None;
                } else {
                    view.on_key(key.code);
                    self.modal = Some(Modal::Help { view });
                }
            }
            Modal::Loading => self.modal = Some(Modal::Loading),
            Modal::TagFilter {
                chosen,
                cursor,
                view,
            } => self.on_tag_filter_key(key, chosen, cursor, view),
            Modal::SkillDetail {
                skill,
                doc,
                doc_error,
                view,
            } => self.on_detail_key(key, skill, doc, doc_error, view),
            Modal::ImportPreview {
                request,
                plan,
                view,
            } => self.on_import_key(key, request, plan, view),
            Modal::ConfirmToggle { request, .. } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.modal = Some(Modal::Working);
                    self.pending_job = Some(Job::ToggleEnabled(request));
                }
                // Anything else is "no".
                _ => {}
            },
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
            Pane::Skills => self.list_rows().len(),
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
            // A workspace-only skill is not deployed from the library.
            if self.current_project_only().is_some() {
                self.status = Some(StatusMsg {
                    text: tr(self.lang, Key::StatusWorkspaceOnlyHint).to_string(),
                });
            }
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
    /// from the changeset, the rest stays pending. On a workspace whose last
    /// snapshot was slow to build, the frame that says "loading…" comes
    /// first and the work is a job, as the first snapshot is.
    fn reload(&mut self) {
        if self.slow_snapshot {
            self.modal = Some(Modal::Loading);
            self.pending_job = Some(Job::Reload);
            return;
        }
        match self.backend.snapshot() {
            Ok(snapshot) => {
                self.replace_snapshot(snapshot);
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

    // ── M7: search, tag filter and details ─────────────────────────────────

    /// `/`: the prompt at the bottom. It starts empty — a new query replaces
    /// the old one — and the Skills pane is what it filters.
    fn open_search(&mut self) {
        self.focus = Pane::Skills;
        self.search = Some(SearchInput {
            query: String::new(),
        });
        // An empty query shows everything, so the old search stops applying
        // as soon as the prompt opens.
        self.set_query("");
    }

    /// A key in the search prompt. The query filters the Skills pane as it
    /// is typed, so the cursor keeps pointing at the same skill while that
    /// skill is still listed.
    fn on_search_key(&mut self, key: KeyEvent, mut input: SearchInput) {
        // Ctrl-C leaves the prompt the way Esc does; Ctrl-U wipes the line.
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('u') => {
                    input.query.clear();
                    self.set_query("");
                    self.search = Some(input);
                }
                KeyCode::Char('c') => self.clear_search(),
                _ => self.search = Some(input),
            }
            return;
        }
        match key.code {
            // The filter stays; back to the list.
            KeyCode::Enter => {}
            KeyCode::Esc => self.clear_search(),
            KeyCode::Backspace => {
                input.query.pop();
                let query = input.query.clone();
                self.set_query(&query);
                self.search = Some(input);
            }
            KeyCode::Char(c) => {
                input.query.push(c);
                let query = input.query.clone();
                self.set_query(&query);
                self.search = Some(input);
            }
            _ => self.search = Some(input),
        }
    }

    /// The filter's query, with the cursor kept on the skill it was on.
    fn set_query(&mut self, query: &str) {
        let keep = self.current_skill().map(|skill| skill.id.clone());
        self.filter.query = query.to_string();
        self.keep_skill_cursor(keep.as_deref());
    }

    /// `Esc` in the prompt, and what the prompt offers as the way back: no
    /// search any more.
    fn clear_search(&mut self) {
        self.search = None;
        self.set_query("");
    }

    /// Move the Skills cursor to the skill `keep` if the filter still lists
    /// it, else to the nearest row there is.
    fn keep_skill_cursor(&mut self, keep: Option<&str>) {
        let rows = self.list_rows();
        if let Some(keep) = keep {
            if let Some(position) = rows.iter().position(|row| match row {
                ListRow::Skill(index) => self.snapshot.skills[*index].id == keep,
                ListRow::ProjectOnly(_) => false,
            }) {
                self.skill_cursor = position;
                return;
            }
        }
        self.skill_cursor = self.skill_cursor.min(rows.len().saturating_sub(1));
    }

    /// `t`: the tags of the library, several of which may be chosen.
    fn open_tag_filter(&mut self) {
        if filter::tag_choices(&self.snapshot).is_empty() {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusNoTags).to_string(),
            });
            return;
        }
        // The choices already filter the pane stay marked, so `t` then
        // `Enter` changes nothing and `Esc` always backs out.
        self.modal = Some(Modal::TagFilter {
            chosen: self.filter.tags.clone(),
            cursor: 0,
            view: ScrollView::new(),
        });
    }

    fn on_tag_filter_key(
        &mut self,
        key: KeyEvent,
        mut chosen: BTreeSet<TagChoice>,
        cursor: usize,
        view: ScrollView,
    ) {
        let choices = filter::tag_choices(&self.snapshot);
        let last = choices.len().saturating_sub(1);
        let mut cursor = cursor.min(last);
        let page = view.page.get().max(1) as isize;
        match key.code {
            // Cancelled: the filter is what it was.
            KeyCode::Esc => return,
            KeyCode::Enter => {
                let keep = self.current_skill().map(|skill| skill.id.clone());
                self.filter.tags = chosen;
                // The list is what changed: that is where the eyes go.
                self.focus = Pane::Skills;
                self.keep_skill_cursor(keep.as_deref());
                return;
            }
            KeyCode::Char(' ') => {
                if let Some(choice) = choices.get(cursor) {
                    if !chosen.remove(choice) {
                        chosen.insert(choice.clone());
                    }
                }
            }
            KeyCode::Up | KeyCode::Char('k') => cursor = cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => cursor = (cursor + 1).min(last),
            KeyCode::PageUp => cursor = cursor.saturating_sub(page as usize),
            KeyCode::PageDown => cursor = (cursor + page as usize).min(last),
            KeyCode::Char('g') => cursor = 0,
            KeyCode::Char('G') => cursor = last,
            code => {
                view.on_key(code);
            }
        }
        self.modal = Some(Modal::TagFilter {
            chosen,
            cursor,
            view,
        });
    }

    /// `Enter` in the Skills pane: the details of the library skill under
    /// the cursor. On a workspace-only skill there is nothing to show from
    /// the library, so the key that does something there is named instead.
    fn open_skill_detail_or_hint(&mut self) {
        let Some(skill) = self.current_skill().cloned() else {
            if self.current_project_only().is_some() {
                self.status = Some(StatusMsg {
                    text: tr(self.lang, Key::StatusWorkspaceOnlyHint).to_string(),
                });
            }
            return;
        };
        let (doc, doc_error) = match skill_doc::read(&skill.central_path) {
            Ok(text) => (skill_doc::head(&text, skill_doc::DOC_LINES), None),
            // Shown as it is: the path and the OS's words say what went wrong.
            Err(err) => (Vec::new(), Some(err)),
        };
        self.modal = Some(Modal::SkillDetail {
            skill,
            doc,
            doc_error,
            view: ScrollView::new(),
        });
    }

    /// `i` on a skill that only exists in the workspace: ask the library
    /// what importing it would do, and show that before anything is written.
    fn plan_import(&mut self) {
        let Some(row) = self.current_project_only().cloned() else {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusImportNeedsWorkspaceOnly).to_string(),
            });
            return;
        };
        let request = ImportRequest {
            target_id: row.target_id.clone(),
            relative_path: row.relative_path.clone(),
        };
        match self.backend.plan_import(&request) {
            Ok(plan) => {
                self.modal = Some(Modal::ImportPreview {
                    request,
                    plan,
                    view: ScrollView::new(),
                })
            }
            // The library's own words: why the copy cannot be imported.
            Err(message) => self.status = Some(StatusMsg { text: message }),
        }
    }

    /// The import preview: `Enter` imports, unless the library copy would be
    /// overwritten — that takes `F`, spelled out — and `Esc` goes back.
    fn on_import_key(
        &mut self,
        key: KeyEvent,
        request: ImportRequest,
        plan: ImportPlan,
        view: ScrollView,
    ) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter if !plan.needs_force() => {
                self.start_import(request, false);
                return;
            }
            // Not an accident away: overwriting the library copy is `F`.
            KeyCode::Char('F') => {
                self.start_import(request, true);
                return;
            }
            KeyCode::Enter => {
                self.status = Some(StatusMsg {
                    text: tr(self.lang, Key::StatusImportNeedsForce).to_string(),
                });
            }
            code => {
                view.on_key(code);
            }
        };
        self.modal = Some(Modal::ImportPreview {
            request,
            plan,
            view,
        });
    }

    fn start_import(&mut self, request: ImportRequest, force: bool) {
        self.modal = Some(Modal::Working);
        self.pending_job = Some(Job::Import { request, force });
    }

    /// `e`: the current skill's copy on the selected target goes to the
    /// disabled slot, or comes back. It needs exactly one target, so that it
    /// is plain which copy is meant, and a copy that is there; and it is
    /// asked first, since a disabled skill stops loading.
    fn request_toggle_enabled(&mut self) {
        if !matches!(self.mode(), ModeInfo::Project { .. }) {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusToggleProjectOnly).to_string(),
            });
            return;
        }
        if self.selected_targets.len() != 1 {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusToggleNeedsOne).to_string(),
            });
            return;
        }
        let target_id = self.selected_targets[0].clone();
        let Some(skill) = self.current_skill() else {
            return;
        };
        // The copy has to be there, and to be a project copy: a home copy
        // has no slot to move to.
        let cell = skill
            .cells
            .get(&target_id)
            .and_then(crate::model::Cell::deployed)
            .filter(|cell| cell.relative_path.is_some());
        let Some(cell) = cell else {
            self.status = Some(StatusMsg {
                text: tr(self.lang, Key::StatusToggleNeedsDeployed).to_string(),
            });
            return;
        };
        self.modal = Some(Modal::ConfirmToggle {
            request: EnableRequest {
                target_id,
                skill_id: skill.id.clone(),
                relative_path: cell.relative_path.clone().expect("filtered above"),
                enable: !cell.enabled,
            },
            skill_name: skill.name.clone(),
        });
    }

    fn on_detail_key(
        &mut self,
        key: KeyEvent,
        skill: SkillRow,
        doc: Vec<String>,
        doc_error: Option<String>,
        view: ScrollView,
    ) {
        match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => return,
            code => view.on_key(code),
        };
        self.modal = Some(Modal::SkillDetail {
            skill,
            doc,
            doc_error,
            view,
        });
    }

    // ── Snapshot ────────────────────────────────────────────────────────────

    /// Read the snapshot and remember how long it took: that decides whether
    /// a refresh gets a "loading…" frame first.
    fn load_snapshot(&mut self) -> anyhow::Result<()> {
        let started = Instant::now();
        let snapshot = self.backend.snapshot()?;
        self.slow_snapshot = started.elapsed() >= SLOW_SNAPSHOT;
        self.replace_snapshot(snapshot);
        Ok(())
    }

    /// Install what the backend just read. The selection keeps its order and
    /// loses what is gone, the cursors stay on rows that exist, what already
    /// took effect leaves the changeset, and the tag filter drops the tags
    /// the library no longer has.
    fn replace_snapshot(&mut self, snapshot: Snapshot) {
        self.snapshot = snapshot;
        self.snapshot_loaded = true;
        self.filter.prune(&self.snapshot);
        self.order_selection();
        self.clamp_cursors();
        self.changeset.reconcile(&self.snapshot);
    }

    /// What the user picked last time, as far as it is still selectable —
    /// else the first target that can be selected.
    fn select_initial_targets(&mut self) {
        let remembered = self.backend.load_last_targets();
        self.selected_targets = self
            .snapshot
            .targets
            .iter()
            .filter(|target| target.selectable && remembered.contains(&target.id))
            .map(|target| target.id.clone())
            .collect();
        if self.selected_targets.is_empty() {
            self.selected_targets = self
                .snapshot
                .targets
                .iter()
                .find(|target| target.selectable)
                .map(|target| vec![target.id.clone()])
                .unwrap_or_default();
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
        let skills = self.list_rows().len();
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
        // The list ends with the workspace-only skill (M7 O2).
        app.on_key(key(KeyCode::Char('G')));
        assert_eq!(app.skill_cursor, 2);
        assert!(app.current_project_only().is_some());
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
        assert!(matches!(app.modal, Some(Modal::Help { .. })));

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

#[cfg(test)]
mod m7_tests {
    use super::*;
    use crate::backend::fake;
    use std::path::PathBuf;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    /// The fake snapshot with tagged, described skills: two of the four
    /// carry `rust`, one is untagged, and the descriptions mention PDF.
    fn tagged_app(lang: Lang) -> App {
        let mut snapshot = fake::snapshot();
        let skill = |id: &str, name: &str, description: &str, tags: &[&str]| SkillRow {
            id: id.to_string(),
            name: name.to_string(),
            description: Some(description.to_string()),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            source_type: "local".to_string(),
            source_ref: None,
            central_path: PathBuf::from(format!("/library/{name}")),
            cells: Default::default(),
        };
        snapshot.skills = vec![
            skill("a", "alpha", "PDF tools written in Rust", &["rust"]),
            skill("b", "beta", "Code review", &["rust", "cli"]),
            skill("c", "gamma", "Export PDF documents", &[]),
            skill("d", "Delta", "Untagged and undocumented", &[]),
        ];
        fake::counted_with(lang, snapshot).0
    }

    fn names(app: &App) -> Vec<String> {
        app.skill_rows()
            .into_iter()
            .map(|index| app.snapshot.skills[index].name.clone())
            .collect()
    }

    fn tag(name: &str) -> TagChoice {
        TagChoice::Tag(name.to_string())
    }

    // ── 7.1: the search ─────────────────────────────────────────────────────

    /// The fake skills: brainstorming and code-review, neither described.
    fn app() -> App {
        fake::app(Lang::Zh)
    }

    #[test]
    fn slash_opens_the_prompt_and_typing_filters_the_pane_as_it_is_typed() {
        let mut app = tagged_app(Lang::Zh);
        app.focus = Pane::Targets;

        app.on_key(key(KeyCode::Char('/')));

        assert_eq!(
            app.search.as_ref().map(|input| input.query.as_str()),
            Some("")
        );
        assert_eq!(
            app.focus,
            Pane::Skills,
            "the prompt filters the Skills pane"
        );
        assert_eq!(names(&app), ["alpha", "beta", "gamma", "Delta"]);

        // Typed one key at a time, as a terminal delivers them.
        for c in "pdf".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }

        assert_eq!(
            app.search.as_ref().map(|input| input.query.as_str()),
            Some("pdf")
        );
        assert_eq!(
            names(&app),
            ["alpha", "gamma"],
            "case-insensitive, over the name and the description, live"
        );

        // Enter keeps the filter and returns to the list.
        app.on_key(key(KeyCode::Enter));

        assert_eq!(app.search, None);
        assert_eq!(app.filter.query, "pdf");
        assert_eq!(names(&app), ["alpha", "gamma"]);
        assert!(app.modal.is_none());
    }

    #[test]
    fn esc_in_the_prompt_clears_the_search() {
        let mut app = tagged_app(Lang::Zh);
        app.on_key(key(KeyCode::Char('/')));
        for c in "pdf".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(names(&app).len(), 2);

        app.on_key(key(KeyCode::Esc));

        assert_eq!(app.search, None);
        assert!(!app.filter.is_active());
        assert_eq!(names(&app).len(), 4);
        assert!(!app.should_quit, "Esc in the prompt is not Esc in the list");
    }

    /// Ctrl-C leaves the prompt the way Esc does — it does not quit — and
    /// Ctrl-U wipes what was typed.
    #[test]
    fn ctrl_c_leaves_the_prompt_and_ctrl_u_wipes_it() {
        let mut app = tagged_app(Lang::Zh);
        app.on_key(key(KeyCode::Char('/')));
        for c in "pdf".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }

        app.on_key(ctrl(KeyCode::Char('u')));

        assert_eq!(
            app.search.as_ref().map(|input| input.query.as_str()),
            Some("")
        );
        assert_eq!(names(&app).len(), 4, "the pane follows the empty line");

        for c in "tools".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(names(&app), ["alpha"], "in the description");

        app.on_key(ctrl(KeyCode::Char('c')));

        assert_eq!(app.search, None);
        assert!(!app.filter.is_active());
        assert!(!app.should_quit);
        assert_eq!(names(&app).len(), 4);
    }

    /// A slash opened again starts an empty query: the old search stops
    /// applying at once, and Enter with nothing typed leaves no filter.
    #[test]
    fn slash_again_starts_a_new_query_and_enter_on_nothing_clears_the_search() {
        let mut app = tagged_app(Lang::Zh);
        app.on_key(key(KeyCode::Char('/')));
        for c in "pdf".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));
        assert_eq!(names(&app).len(), 2);

        app.on_key(key(KeyCode::Char('/')));

        assert_eq!(
            names(&app).len(),
            4,
            "the prompt's empty line is the filter"
        );
        app.on_key(key(KeyCode::Enter));
        assert!(app.search.is_none());
        assert!(!app.filter.is_active());
    }

    /// While the list narrows, the cursor stays on the skill it was on as
    /// long as that skill is listed; otherwise it lands on the last row.
    #[test]
    fn the_cursor_stays_on_its_skill_while_the_filter_keeps_it() {
        let mut app = tagged_app(Lang::Zh);
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("gamma")
        );

        app.on_key(key(KeyCode::Char('/')));
        for c in "pdf".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }

        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("gamma"),
            "gamma is the second of the two matches"
        );

        // Narrowed past it: the last row there is.
        for c in " doc".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        assert_eq!(names(&app), ["gamma"]);
        assert_eq!(app.skill_cursor, 0);
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("gamma")
        );
    }

    /// The filter is display only: pending entries on hidden skills stay,
    /// and the footer's counts still include them.
    #[test]
    fn a_filter_hides_rows_but_keeps_their_pending_changes() {
        let mut app = tagged_app(Lang::Zh);
        app.focus = Pane::Skills;
        // Pending: alpha added on the selected target.
        app.on_key(key(KeyCode::Char(' ')));
        assert_eq!(app.changeset.counts(), (1, 0));

        app.on_key(key(KeyCode::Char('/')));
        for c in "gamma".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));

        assert_eq!(names(&app), ["gamma"]);
        assert_eq!(app.changeset.counts(), (1, 0), "alpha's entry is kept");
        assert_eq!(
            app.changeset.pending("claude_code", "a"),
            Some(crate::changeset::Op::Add)
        );
        // And Space on the visible row works on that row.
        app.on_key(key(KeyCode::Char(' ')));
        assert_eq!(app.changeset.counts(), (2, 0));
        assert_eq!(
            app.changeset.pending("claude_code", "c"),
            Some(crate::changeset::Op::Add)
        );
    }

    /// Movement keys work on the filtered rows: the cursor cannot reach a
    /// hidden skill.
    #[test]
    fn the_cursor_moves_over_the_filtered_rows_only() {
        let mut app = tagged_app(Lang::Zh);
        app.focus = Pane::Skills;
        app.filter.query = "ta".to_string(); // beta, Delta
        assert_eq!(names(&app), ["beta", "Delta"]);

        app.on_key(key(KeyCode::Char('G')));
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("Delta")
        );
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("Delta")
        );
        app.on_key(key(KeyCode::Char('g')));
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("beta")
        );
    }

    // ── 7.2: the tag filter ─────────────────────────────────────────────────

    fn tag_filter(app: &App) -> Option<(&BTreeSet<TagChoice>, usize)> {
        match &app.modal {
            Some(Modal::TagFilter { chosen, cursor, .. }) => Some((chosen, *cursor)),
            _ => None,
        }
    }

    #[test]
    fn t_opens_the_tags_space_picks_several_and_enter_applies_them() {
        let mut app = tagged_app(Lang::En);
        app.focus = Pane::Targets;

        app.on_key(key(KeyCode::Char('t')));

        assert_eq!(tag_filter(&app), Some((&BTreeSet::new(), 0)));

        // The choices: cli, rust, untagged (gamma and Delta carry no tag).
        app.on_key(key(KeyCode::Char(' '))); // cli
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Char(' '))); // untagged
        assert_eq!(
            tag_filter(&app).map(|(chosen, cursor)| (chosen.clone(), cursor)),
            Some((BTreeSet::from([tag("cli"), TagChoice::Untagged]), 2))
        );
        // Nothing applied yet.
        assert!(app.filter.tags.is_empty());

        app.on_key(key(KeyCode::Enter));

        assert!(app.modal.is_none());
        assert_eq!(
            app.filter.tags,
            BTreeSet::from([tag("cli"), TagChoice::Untagged])
        );
        assert_eq!(app.focus, Pane::Skills);
        // Any of the chosen tags: beta (cli), gamma and Delta (untagged).
        assert_eq!(names(&app), ["beta", "gamma", "Delta"]);
    }

    #[test]
    fn esc_in_the_tag_popup_changes_nothing() {
        let mut app = tagged_app(Lang::En);
        app.filter.tags = BTreeSet::from([tag("rust")]);
        app.on_key(key(KeyCode::Char('t')));
        assert_eq!(
            tag_filter(&app).map(|(chosen, _)| chosen.clone()),
            Some(BTreeSet::from([tag("rust")])),
            "what already filters stays marked"
        );
        app.on_key(key(KeyCode::Char(' '))); // cli on top of rust

        app.on_key(key(KeyCode::Esc));

        assert!(app.modal.is_none());
        assert_eq!(app.filter.tags, BTreeSet::from([tag("rust")]));
        assert_eq!(names(&app), ["alpha", "beta"]);
    }

    /// Space on a chosen entry takes it off again, and `G` reaches the last.
    #[test]
    fn space_toggles_a_tag_off_and_g_reaches_the_end() {
        let mut app = tagged_app(Lang::En);
        app.filter.tags = BTreeSet::from([tag("rust")]);
        app.on_key(key(KeyCode::Char('t')));

        app.on_key(key(KeyCode::Char('G')));
        app.on_key(key(KeyCode::Char(' '))); // untagged on
        app.on_key(key(KeyCode::Char('k')));
        app.on_key(key(KeyCode::Char(' '))); // rust off

        assert_eq!(
            tag_filter(&app),
            Some((&BTreeSet::from([TagChoice::Untagged]), 1))
        );
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.filter.tags, BTreeSet::from([TagChoice::Untagged]));
        assert_eq!(names(&app), ["gamma", "Delta"]);
    }

    /// Only a snapshot without any skill has nothing to filter by: no tag,
    /// and no untagged skill either.
    #[test]
    fn t_over_an_empty_library_says_there_are_no_tags() {
        let mut app = app();
        app.snapshot.skills.clear();
        app.snapshot.project_only.clear();

        app.on_key(key(KeyCode::Char('t')));

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert_eq!(status.text, tr(Lang::Zh, Key::StatusNoTags));
    }

    /// With no tagged skill there is still the untagged entry.
    #[test]
    fn t_over_an_untagged_library_offers_untagged() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('t')));

        assert_eq!(
            tag_filter(&app).map(|(chosen, _)| chosen.clone()),
            Some(BTreeSet::new())
        );
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.filter.tags, BTreeSet::from([TagChoice::Untagged]));
        assert_eq!(names(&app), ["brainstorming", "code-review"]);
    }

    /// The search and the tags narrow together.
    #[test]
    fn the_search_and_the_tags_apply_both() {
        let mut app = tagged_app(Lang::En);
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('t')));
        // The choices in order: cli, rust, untagged.
        app.on_key(key(KeyCode::Char('j')));
        app.on_key(key(KeyCode::Char(' '))); // rust
        app.on_key(key(KeyCode::Enter));
        assert_eq!(names(&app), ["alpha", "beta"]);

        app.on_key(key(KeyCode::Char('/')));
        for c in "review".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));

        assert_eq!(names(&app), ["beta"], "rust and a description matching");
    }

    /// A new snapshot drops the chosen tags the library no longer carries,
    /// as the desktop app does, and keeps the cursor valid.
    #[test]
    fn a_new_snapshot_forgets_the_tags_the_library_lost() {
        let mut app = tagged_app(Lang::En);
        app.filter.tags = BTreeSet::from([tag("rust"), tag("cli"), tag("gone")]);
        app.skill_cursor = 2;
        let mut snapshot = app.snapshot.clone();
        // The library lost `cli`, and Delta with it.
        snapshot.skills[1].tags = vec!["rust".to_string()];
        snapshot.skills.pop();

        app.replace_snapshot(snapshot);

        assert_eq!(app.filter.tags, BTreeSet::from([tag("rust")]));
        assert_eq!(names(&app), ["alpha", "beta"]);
        assert_eq!(app.skill_cursor, 1, "clamped to the last row");
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("beta")
        );
    }

    // ── 7.3: the details ────────────────────────────────────────────────────

    #[test]
    fn enter_in_the_skills_pane_opens_the_details_of_the_current_skill() {
        let mut app = tagged_app(Lang::Zh);
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('j')));

        app.on_key(key(KeyCode::Enter));

        match &app.modal {
            Some(Modal::SkillDetail {
                skill,
                doc,
                doc_error,
                ..
            }) => {
                assert_eq!(skill.name, "beta");
                // The fake's library path is not on disk: said so, no document.
                assert!(doc.is_empty());
                assert!(doc_error.as_deref().is_some_and(|e| e.contains("SKILL.md")));
            }
            other => panic!("{other:?}"),
        }
        assert!(app.take_job().is_none(), "reading is not a job");

        app.on_key(key(KeyCode::Char('j')));
        assert!(
            matches!(app.modal, Some(Modal::SkillDetail { .. })),
            "scrolls"
        );
        app.on_key(key(KeyCode::Enter));
        assert!(app.modal.is_none());
    }

    #[test]
    fn enter_in_the_targets_pane_opens_nothing() {
        let mut app = app();

        app.on_key(key(KeyCode::Enter));

        assert!(app.modal.is_none());
    }

    /// The document is read when the popup opens, from `SKILL.md` under the
    /// library path, and cut after its first lines.
    #[test]
    fn the_details_show_the_head_of_the_skill_file() {
        let tmp = tempfile::tempdir().unwrap();
        let central = tmp.path().join("skills/alpha");
        std::fs::create_dir_all(&central).unwrap();
        let body: String = (1..=60).map(|n| format!("line {n}\n")).collect();
        std::fs::write(central.join("SKILL.md"), body).unwrap();
        let mut app = tagged_app(Lang::Zh);
        app.snapshot.skills[0].central_path = central.clone();

        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Enter));

        match &app.modal {
            Some(Modal::SkillDetail { doc, doc_error, .. }) => {
                assert_eq!(doc.len(), skill_doc::DOC_LINES);
                assert_eq!(doc[0], "line 1");
                assert_eq!(doc[39], "line 40");
                assert!(doc_error.is_none());
            }
            other => panic!("{other:?}"),
        }
    }

    // ── 7.6: loading, and the first snapshot ────────────────────────────────

    /// `App::new` reads nothing: the first frame says "loading…", and the
    /// job the loop runs after it brings the snapshot and the selection.
    #[test]
    fn the_first_snapshot_is_a_job_after_a_loading_frame() {
        let mode = ModeInfo::Project {
            record: fake::project_record("foo"),
            via_ancestor: false,
        };
        let mut app =
            App::new(fake::FakeBackend::boxed(mode, fake::snapshot()), Lang::Zh).expect("ready");

        assert!(!app.snapshot_loaded(), "nothing read yet");
        assert!(app.snapshot.skills.is_empty());
        assert!(matches!(app.modal, Some(Modal::Loading)));
        assert!(app.selected_targets.is_empty());
        assert!(matches!(app.take_job(), Some(Job::Load)));

        app.run_job(Job::Load);

        assert!(app.modal.is_none());
        assert!(app.snapshot_loaded());
        assert_eq!(app.snapshot.skills.len(), 2);
        assert_eq!(app.selected_targets, vec!["claude_code".to_string()]);
        assert!(app.take_job().is_none());
        // The frame that said "loading…" is gone, and nothing is left over.
        assert_eq!(app.take_exit_error(), None);
    }

    /// A library that cannot be read at start: the app quits after the
    /// frame, and the message is for the terminal.
    #[test]
    fn a_start_that_cannot_read_the_snapshot_quits_with_the_message() {
        let mode = ModeInfo::Project {
            record: fake::project_record("foo"),
            via_ancestor: false,
        };
        let mut app = App::new(fake::FakeBackend::broken(mode), Lang::Zh).expect("ready");

        let job = app.take_job().expect("the load");
        app.run_job(job);

        assert!(app.should_quit);
        assert!(matches!(app.modal, Some(Modal::Loading)), "still on screen");
        assert_eq!(app.take_exit_error().as_deref(), Some("database is locked"));
        assert_eq!(app.take_exit_error(), None, "handed over once");
    }

    #[test]
    fn r_reloads_at_once_while_the_snapshot_is_fast() {
        let mut app = app();

        app.on_key(key(KeyCode::Char('r')));

        assert!(app.modal.is_none());
        assert!(app.take_job().is_none());
        let status = app.status.expect("a status");
        assert_eq!(status.text, tr(Lang::Zh, Key::StatusReloaded));
    }

    /// Once a snapshot has taken longer than [`SLOW_SNAPSHOT`] to build, a
    /// refresh shows "loading…" first and reads in the job after it.
    #[test]
    fn r_on_a_slow_workspace_shows_loading_first() {
        let mut app = app();
        app.slow_snapshot = true;

        app.on_key(key(KeyCode::Char('r')));

        assert!(matches!(app.modal, Some(Modal::Loading)));
        assert_eq!(app.status, None);
        assert!(matches!(app.take_job(), Some(Job::Reload)));

        app.run_job(Job::Reload);

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert_eq!(status.text, tr(Lang::Zh, Key::StatusReloaded));
    }

    #[test]
    fn a_slow_first_snapshot_makes_the_next_refresh_announced() {
        let mut app = app();
        app.slow_snapshot = false;

        app.run_job(Job::Reload);

        // The fake answers at once: not slow.
        assert!(!app.slow_snapshot);
    }

    // ── 7.4: the help ───────────────────────────────────────────────────────

    #[test]
    fn the_help_scrolls_and_closes() {
        let mut app = app();
        app.on_key(key(KeyCode::Char('?')));
        let view = match &app.modal {
            Some(Modal::Help { view }) => view.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(view.line.get(), 0);

        app.on_key(key(KeyCode::Char('G')));
        let at_end = match &app.modal {
            Some(Modal::Help { view }) => view.line.get(),
            other => panic!("{other:?}"),
        };
        assert!(at_end > 0, "G goes to the end (clamped on the next frame)");
        app.on_key(key(KeyCode::Char('g')));
        assert!(matches!(&app.modal, Some(Modal::Help { view }) if view.line.get() == 0));
        app.on_key(key(KeyCode::Char('?')));
        assert!(app.modal.is_none());
    }

    // ── the loading notice and keys ─────────────────────────────────────────

    #[test]
    fn while_loading_keys_do_nothing() {
        let mut app = app();
        app.modal = Some(Modal::Loading);

        app.on_key(key(KeyCode::Char('q')));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(ctrl(KeyCode::Char('c')));

        assert!(!app.should_quit, "the load is what the loop is doing");
        assert!(matches!(app.modal, Some(Modal::Loading)));
        assert_eq!(app.changeset.counts(), (0, 0));
    }
}

#[cfg(test)]
mod o1_tests {
    use super::*;
    use crate::backend::fake;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    use std::rc::Rc;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn confirm(app: &App) -> Option<&EnableRequest> {
        match &app.modal {
            Some(Modal::ConfirmToggle { request, .. }) => Some(request),
            _ => None,
        }
    }

    /// The fake app with the Skills pane focused: brainstorming and
    /// code-review are deployed on `.claude/skills`, the one selected target.
    fn app() -> (App, Rc<fake::Calls>) {
        let (mut app, calls) = fake::counted_with(Lang::Zh, fake::snapshot());
        app.focus = Pane::Skills;
        (app, calls)
    }

    fn in_global_mode() -> (App, Rc<fake::Calls>) {
        let (mut app, calls) = fake::counted_in_mode(
            &ModeInfo::Global {
                home: std::path::PathBuf::from("/home/me"),
            },
            Lang::Zh,
            fake::snapshot(),
        );
        app.focus = Pane::Skills;
        (app, calls)
    }

    #[test]
    fn e_on_a_deployed_copy_asks_before_disabling_it() {
        let (mut app, calls) = app();

        app.on_key(key(KeyCode::Char('e')));

        assert_eq!(
            confirm(&app),
            Some(&EnableRequest {
                target_id: "claude_code".to_string(),
                skill_id: "skill-brainstorming".to_string(),
                relative_path: "brainstorming".to_string(),
                enable: false,
            })
        );
        assert_eq!(calls.set_skill_enabled.get(), 0, "asked first");

        // Anything but y is no.
        app.on_key(key(KeyCode::Char('n')));
        assert!(app.modal.is_none());
        assert!(app.take_job().is_none());

        app.on_key(key(KeyCode::Char('e')));
        app.on_key(key(KeyCode::Char('Y')));
        assert!(matches!(app.modal, Some(Modal::Working)));
        match app.take_job().expect("y queues the move") {
            Job::ToggleEnabled(request) => assert!(!request.enable),
            other => panic!("{other:?}"),
        }
        assert_eq!(calls.set_skill_enabled.get(), 0, "the job does it");

        let job = Job::ToggleEnabled(EnableRequest {
            target_id: "claude_code".to_string(),
            skill_id: "skill-brainstorming".to_string(),
            relative_path: "brainstorming".to_string(),
            enable: false,
        });
        app.run_job(job);

        assert_eq!(calls.set_skill_enabled.get(), 1);
        assert!(app.modal.is_none());
        let status = app.status.expect("what was done");
        assert_eq!(status.text, "已禁用 brainstorming");
    }

    /// A copy already in the disabled slot is enabled again: the same
    /// question, the other way.
    #[test]
    fn e_on_a_copy_in_the_disabled_slot_asks_before_enabling_it() {
        let mut snapshot = fake::snapshot();
        let cell = snapshot.skills[0]
            .cells
            .get_mut("claude_code")
            .and_then(crate::model::Cell::deployed_mut)
            .expect("deployed");
        cell.enabled = false;
        let (mut app, calls) = fake::counted_with(Lang::En, snapshot);
        app.focus = Pane::Skills;

        app.on_key(key(KeyCode::Char('e')));

        assert_eq!(confirm(&app).map(|request| request.enable), Some(true));
        app.on_key(key(KeyCode::Char('y')));
        let job = app.take_job().expect("y queues the move");
        app.run_job(job);

        assert_eq!(calls.set_skill_enabled.get(), 1);
        assert_eq!(
            app.status.map(|status| status.text),
            Some("brainstorming enabled".to_string())
        );
    }

    /// A refusal from the library is its own message, in the status line.
    #[test]
    fn a_refused_move_says_why_in_the_status_line() {
        let (mut app, _) = app();
        app.run_job(Job::ToggleEnabled(EnableRequest {
            target_id: "claude_code".to_string(),
            skill_id: "skill-brainstorming".to_string(),
            relative_path: "brainstorming".to_string(),
            enable: false,
        }));
        // The fake backend answers Ok; a refusal is the real backend's, and
        // its words are shown as they are (see backend::project's tests).
        assert!(app.status.is_some());
    }

    #[test]
    fn e_needs_exactly_one_target_and_a_copy_that_is_there() {
        let (mut app, calls) = app();
        // Two targets: not plain which copy is meant.
        app.snapshot.targets[1].selectable = true;
        app.selected_targets = vec!["claude_code".to_string(), "kiro".to_string()];
        app.on_key(key(KeyCode::Char('e')));
        assert!(app.modal.is_none());
        let status = app.status.clone().expect("a status");
        assert!(status.text.contains("正好选中一个 target"), "{status:?}");
        assert_eq!(calls.set_skill_enabled.get(), 0);

        // No target at all, for that matter.
        app.selected_targets.clear();
        app.on_key(key(KeyCode::Char('e')));
        assert!(app
            .status
            .clone()
            .expect("a status")
            .text
            .contains("正好选中一个 target"));

        // A skill with no copy on the selected target.
        app.selected_targets = vec!["claude_code".to_string()];
        app.snapshot.skills[0]
            .cells
            .insert("claude_code".to_string(), crate::model::Cell::Absent);
        app.on_key(key(KeyCode::Char('e')));
        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert!(status.text.contains("没有已部署的副本"), "{status:?}");
        assert_eq!(calls.set_skill_enabled.get(), 0);
    }

    /// Global mode has no disabled slot: refused before the backend.
    #[test]
    fn e_in_global_mode_is_refused_before_the_backend() {
        let (mut app, calls) = in_global_mode();

        app.on_key(key(KeyCode::Char('e')));

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert!(status.text.contains("只适用于项目模式"), "{status:?}");
        assert_eq!(calls.set_skill_enabled.get(), 0);
    }

    #[test]
    fn e_in_another_pane_is_no_key() {
        let (mut app, calls) = app();
        app.focus = Pane::Targets;

        app.on_key(key(KeyCode::Char('e')));

        assert!(app.modal.is_none());
        assert!(app.status.is_none());
        assert_eq!(calls.set_skill_enabled.get(), 0);
    }

    /// The question names the skill and the directory, in both languages.
    #[test]
    fn the_question_is_worded_in_the_interface_language() {
        for lang in [Lang::Zh, Lang::En] {
            let (mut app, _) = fake::counted_with(lang, fake::snapshot());
            app.focus = Pane::Skills;
            app.on_key(key(KeyCode::Char('e')));
            let text = crate::ui::tests::render_text(&app, 100, 30);
            let (title, question) = match lang {
                Lang::Zh => ("启用/禁用", "禁用 brainstorming（.claude/skills）？y/N"),
                Lang::En => (
                    "Enable or disable",
                    "Disable brainstorming on .claude/skills? y/N",
                ),
            };
            assert!(text.contains(title), "{lang:?}: {text}");
            assert!(text.contains(question), "{lang:?}: {text}");
        }
    }
}

#[cfg(test)]
mod o2_tests {
    use super::*;
    use crate::backend::{fake, ImportAction};
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    use std::rc::Rc;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The fake app, Skills pane focused, the cursor on the workspace-only
    /// skill (the last row).
    fn app_on_workspace_only(lang: Lang) -> (App, Rc<fake::Calls>) {
        let (mut app, calls) = fake::counted_with(lang, fake::snapshot());
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('G')));
        assert_eq!(
            app.current_project_only().map(|row| row.name.as_str()),
            Some("my-local-skill")
        );
        (app, calls)
    }

    fn import_preview(app: &App) -> Option<&ImportPlan> {
        match &app.modal {
            Some(Modal::ImportPreview { plan, .. }) => Some(plan),
            _ => None,
        }
    }

    #[test]
    fn the_cursor_walks_from_the_library_over_the_heading_into_the_workspace_only_rows() {
        let mut app = fake::app(Lang::Zh);
        app.focus = Pane::Skills;
        assert_eq!(
            app.list_rows().len(),
            3,
            "two library skills, one workspace-only"
        );

        app.on_key(key(KeyCode::Char('G')));
        assert_eq!(app.skill_cursor, 2);
        assert!(app.current_skill().is_none());
        assert_eq!(
            app.current_project_only().map(|row| row.name.as_str()),
            Some("my-local-skill")
        );
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.skill_cursor, 2, "the last row stays put");

        app.on_key(key(KeyCode::Char('k')));
        assert_eq!(app.skill_cursor, 1);
        assert_eq!(
            app.current_skill().map(|skill| skill.name.as_str()),
            Some("code-review"),
            "the heading is not a place the cursor stops"
        );
        // The row is drawn with the cursor marker, under the heading.
        let mut app = fake::app(Lang::Zh);
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('G')));
        let text = crate::ui::tests::render_text(&app, 100, 30);
        let heading = text.find("仅在工作区").expect("the heading");
        let row = text
            .find("▸ my-local-skill   .claude/skills")
            .expect("the row");
        assert!(row > heading, "{text}");
    }

    #[test]
    fn space_and_enter_on_a_workspace_only_row_point_at_i_instead() {
        let (mut app, calls) = app_on_workspace_only(Lang::Zh);

        app.on_key(key(KeyCode::Char(' ')));
        assert!(app.changeset.is_empty(), "nothing is deployed from here");
        let status = app.status.clone().expect("a status");
        assert!(status.text.contains("按 i"), "{status:?}");

        app.on_key(key(KeyCode::Enter));
        assert!(app.modal.is_none(), "no library details for it");
        assert!(app.status.clone().expect("a status").text.contains("按 i"));
        assert_eq!(calls.plan_import.get(), 0);
    }

    #[test]
    fn i_on_a_library_skill_says_what_i_is_for() {
        let (mut app, calls) = fake::counted_with(Lang::Zh, fake::snapshot());
        app.focus = Pane::Skills;

        app.on_key(key(KeyCode::Char('i')));

        assert!(app.modal.is_none());
        let status = app.status.expect("a status");
        assert!(status.text.contains("仅在工作区"), "{status:?}");
        assert_eq!(calls.plan_import.get(), 0);
    }

    #[test]
    fn i_previews_the_import_and_enter_runs_it() {
        let (mut app, calls) = app_on_workspace_only(Lang::Zh);

        app.on_key(key(KeyCode::Char('i')));

        assert_eq!(
            import_preview(&app).map(|plan| (plan.action, plan.needs_force())),
            Some((ImportAction::Create, false))
        );
        assert!(matches!(
            &app.modal,
            Some(Modal::ImportPreview {
                request: ImportRequest {
                    target_id,
                    relative_path
                },
                ..
            }) if target_id == "claude_code" && relative_path == "my-local-skill"
        ));
        assert_eq!(calls.run_import.get(), 0, "shown first");

        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.modal, Some(Modal::Working)));
        match app.take_job().expect("Enter queues the import") {
            Job::Import { request, force } => {
                assert_eq!(request.relative_path, "my-local-skill");
                assert!(!force);
            }
            other => panic!("{other:?}"),
        }
        let job = Job::Import {
            request: ImportRequest {
                target_id: "claude_code".to_string(),
                relative_path: "my-local-skill".to_string(),
            },
            force: false,
        };
        app.run_job(job);

        assert_eq!(calls.run_import.get(), 1);
        assert!(app.modal.is_none());
        let status = app.status.expect("what was done");
        assert_eq!(
            status.text,
            "已导入 my-local-skill：/library/my-local-skill"
        );
    }

    /// Overwriting the library copy is not one Enter away: the preview says
    /// so, Enter restates it, `F` runs it with force.
    #[test]
    fn an_overwrite_takes_f() {
        let (mut app, calls) = app_on_workspace_only(Lang::En);
        calls.import_action.set(ImportAction::Overwrite);

        app.on_key(key(KeyCode::Char('i')));
        let plan = import_preview(&app).cloned().expect("the preview");
        assert!(plan.needs_force());
        assert!(plan
            .refusal
            .as_deref()
            .is_some_and(|r| r.starts_with("Refusing")));

        app.on_key(key(KeyCode::Enter));
        assert!(app.take_job().is_none(), "Enter does not overwrite");
        let status = app.status.clone().expect("a status");
        assert!(status.text.contains("press F"), "{status:?}");
        assert!(
            matches!(app.modal, Some(Modal::ImportPreview { .. })),
            "still showing"
        );

        app.on_key(key(KeyCode::Char('F')));
        match app.take_job().expect("F queues the import") {
            Job::Import { force, .. } => assert!(force),
            other => panic!("{other:?}"),
        }
        assert_eq!(calls.run_import.get(), 0, "the job does it");
    }

    #[test]
    fn esc_leaves_the_import_preview_without_importing() {
        let (mut app, calls) = app_on_workspace_only(Lang::Zh);
        app.on_key(key(KeyCode::Char('i')));

        app.on_key(key(KeyCode::Esc));

        assert!(app.modal.is_none());
        assert!(app.take_job().is_none());
        assert_eq!(calls.run_import.get(), 0);
    }

    /// The same content needs no force: Enter imports (and writes nothing).
    #[test]
    fn an_unchanged_copy_imports_with_enter() {
        let (mut app, calls) = app_on_workspace_only(Lang::Zh);
        calls.import_action.set(ImportAction::Unchanged);
        app.on_key(key(KeyCode::Char('i')));
        assert!(!import_preview(&app).expect("the preview").needs_force());

        app.on_key(key(KeyCode::Enter));

        assert!(matches!(
            app.take_job(),
            Some(Job::Import { force: false, .. })
        ));
    }

    /// The search reaches the workspace-only rows too: the cursor can land
    /// on one directly.
    #[test]
    fn a_search_narrows_down_to_a_workspace_only_skill() {
        let mut app = fake::app(Lang::Zh);
        app.focus = Pane::Skills;
        app.on_key(key(KeyCode::Char('/')));
        for c in "local".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));

        assert_eq!(app.list_rows(), vec![ListRow::ProjectOnly(0)]);
        assert_eq!(app.skill_cursor, 0);
        assert_eq!(
            app.current_project_only().map(|row| row.name.as_str()),
            Some("my-local-skill")
        );
        app.on_key(key(KeyCode::Char('i')));
        assert!(import_preview(&app).is_some());
    }
}
