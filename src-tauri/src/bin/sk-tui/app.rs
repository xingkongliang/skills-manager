//! Input → state. Nothing here touches the terminal: [`App::on_key`] is the
//! only entry point for input and [`App::render`] hands the frame to `ui`.
//!
//! Writing to disk happens in exactly one place, [`App::run_job`], and only
//! through [`Backend::execute`]. The event loop draws a frame, then runs the
//! pending job, so the user sees "working…" before a deployment blocks.

use std::cell::Cell;
use std::collections::BTreeSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

use crate::backend::{Backend, ExecutePlan, ModeInfo, Outcome, Preview};
use crate::changeset::Changeset;
use crate::i18n::{tr, Key, Lang};
use crate::model::{target_display_order, Snapshot, TargetRow, Unavailable};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Targets,
    Skills,
}

pub enum Modal {
    Help,
    /// "There are N pending changes — quit anyway?"
    ConfirmQuit,
    /// The dry-run plan, waiting for `Enter`, `s` or `Esc`.
    Preview {
        preview: Preview,
        /// The batches the preview was generated from, so a partial execution
        /// executes what the user was shown.
        batches: Vec<crate::changeset::Batch>,
        scroll: Cell<usize>,
        page: Cell<usize>,
    },
    /// Project mode: removals that could lose content, before they are forced.
    ConfirmForce {
        preview: Preview,
        batches: Vec<crate::changeset::Batch>,
        /// Targets whose unsafe removals are in question.
        targets: Vec<String>,
        scroll: Cell<usize>,
        page: Cell<usize>,
    },
    /// A job is about to run; the next frame shows it.
    Working,
    /// What the last execution did.
    Result {
        lines: Vec<String>,
    },
}

/// One line at the bottom; the next key press clears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusMsg {
    pub text: String,
}

/// A blocking task the event loop runs between two frames.
pub enum Job {
    Execute(ExecutePlan),
}

pub struct App {
    backend: Box<dyn Backend>,
    pub snapshot: Snapshot,
    pub focus: Pane,
    /// Index into [`target_display_order`], not into `snapshot.targets`.
    pub target_cursor: usize,
    /// Index into `snapshot.skills`.
    pub skill_cursor: usize,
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
    pub target_scroll: Cell<usize>,
    pub skill_scroll: Cell<usize>,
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
            selected_targets,
            changeset: Changeset::default(),
            modal: None,
            status: None,
            lang,
            should_quit: false,
            targets_page: Cell::new(1),
            skills_page: Cell::new(1),
            target_scroll: Cell::new(0),
            skill_scroll: Cell::new(0),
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
            KeyCode::Tab => self.focus = other_pane(self.focus),
            KeyCode::BackTab => self.focus = other_pane(self.focus),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => self.move_cursor(-(self.page() as isize)),
            KeyCode::PageDown => self.move_cursor(self.page() as isize),
            KeyCode::Char('g') => self.set_cursor(0),
            KeyCode::Char('G') => self.set_cursor(usize::MAX),
            KeyCode::Char(' ') if self.focus == Pane::Targets => self.toggle_target(),
            KeyCode::Char('x') if self.focus == Pane::Targets => self.only_current_target(),
            KeyCode::Char(' ') if self.focus == Pane::Skills => self.toggle_skill(),
            KeyCode::Char('a') => self.open_preview(),
            KeyCode::Char('c') => self.clear_changeset(),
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
            Job::Execute(plan) => self.run_execute(plan),
        }
    }

    fn run_execute(&mut self, plan: ExecutePlan) {
        let outcome = self.backend.execute(&plan);
        self.after_execute(&plan, outcome);
    }

    /// Reload, drop what took effect, remember the selection, and say what
    /// happened. The disk and the database decide what completed — not
    /// `Outcome::done`, because a refused global deployment still applied its
    /// other pairs.
    fn after_execute(&mut self, plan: &ExecutePlan, outcome: Outcome) {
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
            let was_add = plan
                .batches
                .iter()
                .any(|batch| &batch.target_id == target && batch.add.contains(skill));
            if was_add {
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
            let label = self
                .snapshot
                .target(target)
                .map(|target| target.dir_label.clone())
                .unwrap_or_else(|| target.clone());
            lines.push(format!("{label}: {message}"));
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
                batches,
                scroll,
                page,
            } => self.on_preview_key(key, preview, batches, scroll, page),
            Modal::ConfirmForce {
                preview,
                batches,
                targets,
                scroll,
                page,
            } => self.on_confirm_force_key(key, preview, batches, targets, scroll, page),
        }
    }

    fn on_preview_key(
        &mut self,
        key: KeyEvent,
        preview: Preview,
        batches: Vec<crate::changeset::Batch>,
        scroll: Cell<usize>,
        page: Cell<usize>,
    ) {
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Up | KeyCode::Char('k') => {
                scroll.set(scroll.get().saturating_sub(1));
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
            KeyCode::Down | KeyCode::Char('j') => {
                scroll.set(scroll.get() + 1);
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
            KeyCode::PageUp => {
                scroll.set(scroll.get().saturating_sub(page.get().max(1)));
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
            KeyCode::PageDown => {
                scroll.set(scroll.get() + page.get().max(1));
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
            KeyCode::Enter => {
                if preview.batches.iter().any(|batch| batch.is_blocked()) {
                    // A blocked plan cannot be executed; `s` is the way to run
                    // the batches that are clear.
                    self.status = Some(StatusMsg {
                        text: tr(self.lang, Key::StatusPreviewBlocked).to_string(),
                    });
                    self.modal = Some(Modal::Preview {
                        preview,
                        batches,
                        scroll,
                        page,
                    });
                } else {
                    self.confirm_or_execute(preview, batches, None);
                }
            }
            // `s` means "skip the blocked targets", so it does nothing when
            // there are none: a stray key press must not start a deployment.
            KeyCode::Char('s') if preview.batches.iter().any(|batch| batch.is_blocked()) => {
                let clear: Vec<crate::changeset::Batch> = batches
                    .iter()
                    .filter(|batch| {
                        !preview
                            .batches
                            .iter()
                            .any(|p| p.target_id == batch.target_id && p.is_blocked())
                    })
                    .cloned()
                    .collect();
                if clear.is_empty() {
                    self.status = Some(StatusMsg {
                        text: tr(self.lang, Key::StatusNothingToExecute).to_string(),
                    });
                    self.modal = Some(Modal::Preview {
                        preview,
                        batches,
                        scroll,
                        page,
                    });
                } else {
                    self.confirm_or_execute(preview, clear, None);
                }
            }
            _ => {
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
        }
    }

    /// Unsafe removals need a second, explicit confirmation before anything
    /// is written — the same "confirm, then delete" the desktop app uses.
    fn confirm_or_execute(
        &mut self,
        preview: Preview,
        batches: Vec<crate::changeset::Batch>,
        force: Option<BTreeSet<String>>,
    ) {
        if force.is_none() && self.has_unsafe_removals(&preview, &batches) {
            let targets: Vec<String> = batches
                .iter()
                .filter(|batch| {
                    preview
                        .batches
                        .iter()
                        .any(|p| p.target_id == batch.target_id && !p.unsafe_removals().is_empty())
                })
                .map(|batch| batch.target_id.clone())
                .collect();
            self.modal = Some(Modal::ConfirmForce {
                preview,
                batches,
                targets,
                scroll: Cell::new(0),
                page: Cell::new(1),
            });
            return;
        }
        self.start_execute(batches, force.unwrap_or_default());
    }

    fn has_unsafe_removals(&self, preview: &Preview, batches: &[crate::changeset::Batch]) -> bool {
        batches.iter().any(|batch| {
            preview
                .batches
                .iter()
                .any(|p| p.target_id == batch.target_id && !p.unsafe_removals().is_empty())
        })
    }

    fn on_confirm_force_key(
        &mut self,
        key: KeyEvent,
        preview: Preview,
        batches: Vec<crate::changeset::Batch>,
        targets: Vec<String>,
        scroll: Cell<usize>,
        page: Cell<usize>,
    ) {
        match key.code {
            // Upper case on purpose: forcing a deletion must not be one
            // stray key press away.
            KeyCode::Char('F') => {
                let force: BTreeSet<String> = targets.iter().cloned().collect();
                self.start_execute(batches, force);
            }
            KeyCode::Char('s') => {
                let mut kept = Vec::new();
                for mut batch in batches {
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
                if kept.is_empty() {
                    self.status = Some(StatusMsg {
                        text: tr(self.lang, Key::StatusNothingToExecute).to_string(),
                    });
                } else {
                    self.start_execute(kept, BTreeSet::new());
                }
            }
            KeyCode::Esc => {
                self.modal = Some(Modal::Preview {
                    preview,
                    batches,
                    scroll,
                    page,
                });
            }
            KeyCode::Up | KeyCode::Char('k') => {
                scroll.set(scroll.get().saturating_sub(1));
                self.modal = Some(Modal::ConfirmForce {
                    preview,
                    batches,
                    targets,
                    scroll,
                    page,
                });
            }
            KeyCode::Down | KeyCode::Char('j') => {
                scroll.set(scroll.get() + 1);
                self.modal = Some(Modal::ConfirmForce {
                    preview,
                    batches,
                    targets,
                    scroll,
                    page,
                });
            }
            _ => {
                self.modal = Some(Modal::ConfirmForce {
                    preview,
                    batches,
                    targets,
                    scroll,
                    page,
                });
            }
        }
    }

    fn start_execute(&mut self, batches: Vec<crate::changeset::Batch>, force: BTreeSet<String>) {
        self.modal = Some(Modal::Working);
        self.pending_job = Some(Job::Execute(ExecutePlan {
            batches,
            force_remove_targets: force,
        }));
    }

    fn page(&self) -> usize {
        match self.focus {
            Pane::Targets => self.targets_page.get().max(1),
            Pane::Skills => self.skills_page.get().max(1),
        }
    }

    fn pane_len(&self) -> usize {
        match self.focus {
            Pane::Targets => target_display_order(&self.snapshot.targets).len(),
            Pane::Skills => self.snapshot.skills.len(),
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.pane_len();
        let current = match self.focus {
            Pane::Targets => self.target_cursor,
            Pane::Skills => self.skill_cursor,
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
        }
    }

    fn toggle_target(&mut self) {
        let Some(target) = self.current_target().cloned() else {
            return;
        };
        if !target.selectable {
            self.status = Some(unavailable_status(self.lang, target.unavailable));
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
            self.status = Some(unavailable_status(self.lang, target.unavailable));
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
            batches,
            scroll: Cell::new(0),
            page: Cell::new(1),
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
    }
}

fn other_pane(pane: Pane) -> Pane {
    match pane {
        Pane::Targets => Pane::Skills,
        Pane::Skills => Pane::Targets,
    }
}

fn unavailable_status(lang: Lang, reason: Option<Unavailable>) -> StatusMsg {
    let key = match reason {
        Some(Unavailable::Disabled) => Key::StatusTargetDisabled,
        _ => Key::StatusTargetNotInstalled,
    };
    StatusMsg {
        text: tr(lang, key).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;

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
    fn tab_moves_the_focus_between_the_two_panes() {
        let mut app = app();

        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.focus, Pane::Skills);
        app.on_key(key(KeyCode::BackTab));
        assert_eq!(app.focus, Pane::Targets);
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

        assert!(matches!(app.modal, Some(Modal::Preview { .. })));
    }

    #[test]
    fn enter_in_the_preview_queues_the_execution_instead_of_running_it() {
        let mut app = app();
        app.on_key(key(KeyCode::Tab));
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('a')));

        app.on_key(key(KeyCode::Enter));

        assert!(matches!(app.modal, Some(Modal::Working)));
        assert!(app.take_job().is_some(), "the loop runs it after drawing");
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
}
