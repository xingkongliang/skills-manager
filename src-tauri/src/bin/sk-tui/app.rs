//! Input → state. Nothing here touches the terminal: [`App::on_key`] is the
//! only entry point for input and [`App::render`] hands the frame to `ui`.

use std::cell::Cell;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

use crate::backend::{Backend, ModeInfo};
use crate::i18n::{tr, Key, Lang};
use crate::model::{target_display_order, Snapshot, TargetRow, Unavailable};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Targets,
    Skills,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    Help,
}

/// One line at the bottom; the next key press clears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusMsg {
    pub text: String,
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
}

impl App {
    pub fn new(backend: Box<dyn Backend>, lang: Lang) -> anyhow::Result<Self> {
        let snapshot = backend.snapshot()?;
        let selected_targets = snapshot
            .targets
            .iter()
            .find(|target| target.selectable)
            .map(|target| vec![target.id.clone()])
            .unwrap_or_default();
        Ok(Self {
            backend,
            snapshot,
            focus: Pane::Targets,
            target_cursor: 0,
            skill_cursor: 0,
            selected_targets,
            modal: None,
            status: None,
            lang,
            should_quit: false,
            targets_page: Cell::new(1),
            skills_page: Cell::new(1),
            target_scroll: Cell::new(0),
            skill_scroll: Cell::new(0),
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

    /// Every input goes through here, and nothing here may panic: a failed
    /// reload ends up in the status line instead.
    pub fn on_key(&mut self, key: KeyEvent) {
        self.status = None;

        if self.modal.is_some() {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
            ) {
                self.modal = None;
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            // Ctrl-C quits; no other chord does anything, so a stray modifier
            // cannot move the cursor or quit by accident.
            if key.code == KeyCode::Char('c') {
                self.should_quit = true;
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
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            // M4 asks for confirmation first once a changeset can be non-empty.
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            _ => {}
        }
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

    fn reload(&mut self) {
        match self.backend.snapshot() {
            Ok(snapshot) => {
                self.snapshot = snapshot;
                self.order_selection();
                self.clamp_cursors();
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
        assert_eq!(app.modal, Some(Modal::Help));

        app.on_key(key(KeyCode::Down));
        assert_eq!(app.target_cursor, 0, "nothing moves behind the modal");

        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.modal, None);
        assert!(!app.should_quit, "Esc closed the modal, it did not quit");
    }

    #[test]
    fn q_esc_and_ctrl_c_quit() {
        for key in [
            key(KeyCode::Char('q')),
            key(KeyCode::Esc),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut app = app();
            app.on_key(key);
            assert!(app.should_quit, "{key:?}");
        }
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
