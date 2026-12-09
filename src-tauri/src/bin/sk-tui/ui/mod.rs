//! ratatui rendering. Every string on screen comes from `i18n::tr`.

pub mod help;
pub mod presets;
pub mod preview;
pub mod skills;
pub mod targets;

use std::cell::Cell;

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

use crate::app::{App, Modal, Pending};
use crate::backend::{home_label, ModeInfo};
use crate::i18n::{tr, trf, Key, Lang};
use crate::model::{SyncModeLabel, TargetRow};

/// Below this the panes cannot show anything useful.
pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 15;

pub fn render(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    // `p` reads this: on a short terminal it opens the preset list as a
    // popup instead of focusing the pane.
    app.area_height.set(area.height);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        frame.render_widget(
            Paragraph::new(tr(app.lang, Key::TerminalTooSmall)).alignment(Alignment::Center),
            area,
        );
        return;
    }

    let block = Block::bordered().title(header(app));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [body, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(inner);
    render_footer(frame, footer, app);

    let [targets_area, right_area] = Layout::horizontal([
        Constraint::Length(targets_width(body.width)),
        Constraint::Min(0),
    ])
    .areas(body);
    let [skills_area, presets_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(presets::PANE_HEIGHT)])
            .areas(right_area);
    targets::render(frame, targets_area, app);
    skills::render(frame, skills_area, app);
    presets::render(frame, presets_area, app);

    match &app.modal {
        Some(Modal::Help) => help::render(frame, area, app),
        Some(Modal::Preview {
            preview,
            pending,
            view,
        }) => preview::render(
            frame,
            area,
            app,
            preview,
            preset_heading(app, pending).as_deref(),
            // `D` changes the changeset, which a preset never goes through.
            matches!(pending, Pending::Changeset(_)),
            view,
        ),
        Some(Modal::ConfirmForce {
            preview,
            pending,
            targets,
            view,
        }) => preview::render_force(
            frame,
            area,
            app,
            preview,
            targets,
            matches!(pending, Pending::Preset(_)),
            view,
        ),
        Some(Modal::Result { lines }) => preview::render_result(frame, area, app, lines),
        Some(Modal::Working) => preview::render_notice(
            frame,
            area,
            tr(app.lang, Key::WorkingTitle),
            tr(app.lang, Key::WorkingText),
        ),
        Some(Modal::ConfirmQuit) => preview::render_confirm_quit(frame, area, app),
        Some(Modal::PresetPicker { view }) => presets::render_picker(frame, area, app, view),
        Some(Modal::PresetMembers { preset, view }) => {
            presets::render_members(frame, area, app, preset, view)
        }
        None => {}
    }
}

/// The first line of a preset's plan: which preset, and doing what to how
/// many targets. A changeset preview has none.
fn preset_heading(app: &App, pending: &Pending) -> Option<String> {
    let Pending::Preset(request) = pending else {
        return None;
    };
    let name = app
        .snapshot
        .presets
        .iter()
        .find(|preset| preset.id == request.preset_id)
        .map(|preset| preset.name.clone())
        .unwrap_or_else(|| request.preset_id.clone());
    let key = if request.deploy {
        Key::PreviewDeployPreset
    } else {
        Key::PreviewUndeployPreset
    };
    Some(trf(
        app.lang,
        key,
        &[
            ("name", &name),
            ("count", &request.targets.len().to_string()),
        ],
    ))
}

fn header(app: &App) -> String {
    let mut header = String::from("sk-tui · ");
    match app.mode() {
        ModeInfo::Global { home } => {
            header.push_str(tr(app.lang, Key::HeaderGlobal));
            header.push_str("  ");
            header.push_str(&home_label(home, home));
        }
        ModeInfo::Project {
            record,
            via_ancestor,
        } => {
            header.push_str(tr(app.lang, Key::HeaderProject));
            header.push(' ');
            header.push_str(&record.name);
            header.push_str("  ");
            header.push_str(&record.path);
            if *via_ancestor {
                header.push_str("  ");
                header.push_str(tr(app.lang, Key::HeaderViaAncestor));
            }
        }
    }
    header.push_str("   ");
    header.push_str(tr(app.lang, Key::HeaderSyncMode));
    header.push_str(": ");
    header.push_str(match app.snapshot.sync_mode {
        SyncModeLabel::Symlink => tr(app.lang, Key::SyncSymlink),
        SyncModeLabel::Copy => tr(app.lang, Key::SyncCopy),
    });
    header
}

fn render_footer(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let block = Block::new().borders(Borders::TOP);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let line = match &app.status {
        Some(status) => Span::styled(
            status.text.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        None => Span::raw(footer_hints(app)),
    };
    frame.render_widget(Paragraph::new(line), inner);
}

/// The key hints, and what is waiting to be executed.
fn footer_hints(app: &App) -> String {
    let mut hints = [
        Key::HintTab,
        Key::HintMove,
        Key::HintToggleTarget,
        Key::HintOnlyThis,
        Key::HintPresets,
        Key::HintRefresh,
        Key::HintHelp,
        Key::HintQuit,
    ]
    .iter()
    .map(|key| tr(app.lang, *key))
    .collect::<Vec<_>>()
    .join("  ");
    if app.changeset.is_empty() {
        return hints;
    }
    let (adds, removes) = app.changeset.counts();
    let elsewhere = pending_elsewhere(app);
    let mut pending = format!("{} +{adds} −{removes}", tr(app.lang, Key::PendingLabel));
    if elsewhere > 0 {
        pending.push_str(&format!(
            "（{elsewhere} {}）",
            tr(app.lang, Key::PendingElsewhere)
        ));
    }
    hints.push_str("  ");
    hints.push_str(&pending);
    hints.push_str("  ");
    hints.push_str(tr(app.lang, Key::HintApply));
    hints.push_str("  ");
    hints.push_str(tr(app.lang, Key::HintClear));
    hints
}

/// How many pending entries sit on targets that are not selected right now.
fn pending_elsewhere(app: &App) -> usize {
    app.changeset
        .batches(&app.snapshot)
        .iter()
        .filter(|batch| !app.is_selected(&batch.target_id))
        .map(|batch| batch.add.len() + batch.remove.len())
        .sum()
}

/// About a third of the width, and never so narrow that a directory and its
/// agents stop being readable.
fn targets_width(width: u16) -> u16 {
    (width * 32 / 100).max(28).min(width.saturating_sub(8))
}

/// A pane frame; the focused one is drawn bold.
pub fn pane_block(title: String, focused: bool) -> Block<'static> {
    let style = if focused {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    Block::bordered().title(title).border_style(style)
}

/// Display width in terminal columns. ratatui already depends on
/// unicode-width; `Span` is the way to reach it without a second dependency.
pub fn display_width(text: &str) -> usize {
    Span::raw(text).width()
}

/// Cut `text` to `max` columns, marking the cut with `…`.
pub fn truncate(text: &str, max: usize) -> String {
    if display_width(text) <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut kept = String::new();
    for ch in text.chars() {
        let mut candidate = kept.clone();
        candidate.push(ch);
        if display_width(&candidate) + 1 > max {
            break;
        }
        kept.push(ch);
    }
    kept.push('…');
    kept
}

/// `left` at the start of the row, `right` at its end.
pub fn spread(left: &str, right: &str, width: usize) -> String {
    let right_width = display_width(right);
    let left = truncate(left, width.saturating_sub(right_width + 1));
    let padding = width.saturating_sub(display_width(&left) + right_width);
    format!("{left}{}{right}", " ".repeat(padding))
}

/// `text` broken into lines of at most `max` columns, for a popup that
/// shows notes whole. Greedy, like anywhere else: at the last space when
/// the line has one, and otherwise between any two characters (text without
/// spaces, such as Chinese). Closing punctuation never starts a line — it
/// comes along with the word or character before it — and a single word
/// wider than the line is cut where it overflows. Nothing is lost.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    const CLOSERS: &str = "）)，。；：、》」』";
    let max = max.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_width = 0;
    // Byte offset in `line` of its last space, where a break may fall.
    let mut space_at: Option<usize> = None;
    for ch in text.chars() {
        let width = display_width(&ch.to_string());
        if ch.is_whitespace() && line.is_empty() {
            // No line starts with the space a break left behind.
            continue;
        }
        if line_width + width > max {
            let ends_in_word = line.chars().next_back().is_some_and(is_word_char);
            let break_at = match space_at {
                // Punctuation sticks to what precedes it: after a word, the
                // word moves whole, so the break is the space before it.
                Some(at) if !CLOSERS.contains(ch) || ends_in_word => Some(at),
                _ => None,
            };
            let tail = match break_at {
                Some(at) => {
                    let (head, tail) = line.split_at(at);
                    lines.push(head.trim_end().to_string());
                    tail.trim_start().to_string()
                }
                None if CLOSERS.contains(ch) && line.chars().count() > 1 => {
                    match cut_before_closer(&line) {
                        // A character (Chinese, typically) or a word comes along.
                        Some(split) => {
                            let tail = line.split_off(split);
                            lines.push(std::mem::take(&mut line));
                            tail
                        }
                        None => std::mem::take(&mut line),
                    }
                }
                None => std::mem::take(&mut line),
            };
            line = tail;
            line_width = display_width(&line);
            space_at = None;
            // One word wider than the line is cut where it overflows.
            if line_width + width > max {
                lines.push(std::mem::take(&mut line));
                line_width = 0;
            }
            if ch.is_whitespace() && line.is_empty() {
                continue;
            }
        }
        if ch.is_whitespace() {
            space_at = Some(line.len());
        }
        line.push(ch);
        line_width += width;
    }
    if !line.is_empty() {
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// The characters of a word or a number, which are never split from the
/// punctuation that follows them.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '#' | '.' | '_')
}

/// Where to cut `line` so that the closing punctuation after it does not
/// start the next line: before the word that ends the line, or before its
/// last character when no word does. `None` when the line is one word, which
/// then ends the line and takes its chances.
fn cut_before_closer(line: &str) -> Option<usize> {
    let last_len = line.chars().next_back().map_or(0, |ch| ch.len_utf8());
    let before_last = line.len() - last_len;
    if !line[before_last..]
        .chars()
        .next()
        .is_some_and(|ch| is_word_char(ch))
    {
        return Some(before_last);
    }
    line.rfind(|ch: char| !is_word_char(ch))
        .map(|at| at + line[at..].chars().next().map_or(0, char::len_utf8))
}

/// Why the global `~/.agents/skills` cannot be selected, naming the agents
/// that would make it usable: the ones that have it as their own directory.
pub fn universal_needs_owner(lang: Lang, target: &TargetRow) -> String {
    let names = target
        .member_names
        .join(&format!(" {} ", tr(lang, Key::UniversalOr)));
    trf(lang, Key::UniversalNeedsOwner, &[("agents", &names)])
}

/// The slice of a list that is on screen. `scroll` is moved as little as
/// possible to keep the cursor visible, and stored back for the next frame.
pub fn visible_window(
    cursor: usize,
    len: usize,
    visible: usize,
    scroll: &Cell<usize>,
) -> (usize, usize) {
    let visible = visible.max(1);
    let mut start = scroll.get().min(len.saturating_sub(visible));
    if cursor < start {
        start = cursor;
    } else if cursor >= start + visible {
        start = cursor + 1 - visible;
    }
    scroll.set(start);
    (start, (start + visible).min(len))
}

/// A rectangle of the given size, centred in `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// The row style for a list entry: the cursor row of the focused pane is
/// reversed, an unusable target is dimmed.
pub fn row_style(at_cursor: bool, focused: bool, dimmed: bool) -> Style {
    let mut style = Style::default();
    if at_cursor && focused {
        style = style.add_modifier(Modifier::REVERSED);
    }
    if dimmed {
        style = style.add_modifier(Modifier::DIM);
    }
    style
}

#[cfg(test)]
pub(crate) mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::Terminal;

    use super::{display_width, wrap};
    use crate::app::App;
    use crate::i18n::{Key, Lang};

    /// What a frame looks like as text, one line per row. A wide character
    /// occupies two cells and the second one is blank, so it is skipped.
    pub(crate) fn buffer_text(buffer: &Buffer) -> String {
        let area = buffer.area;
        let mut text = String::new();
        for y in 0..area.height {
            let mut x = 0;
            while x < area.width {
                let symbol = buffer.cell((x, y)).map(|cell| cell.symbol()).unwrap_or(" ");
                text.push_str(symbol);
                x += super::display_width(symbol).max(1) as u16;
            }
            text.push('\n');
        }
        text
    }

    pub(crate) fn render_text(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.render(frame)).unwrap();
        buffer_text(terminal.backend().buffer())
    }

    fn app() -> App {
        crate::backend::fake::app(Lang::Zh)
    }

    #[test]
    fn the_header_names_the_workspace_and_the_sync_mode() {
        let text = render_text(&app(), 100, 30);

        assert!(text.contains("foo"), "{text}");
        assert!(text.contains("经由上级目录"), "{text}");
        assert!(text.contains("symlink"), "{text}");
    }

    #[test]
    fn an_unavailable_target_says_why_it_cannot_be_used() {
        let text = render_text(&app(), 100, 30);

        assert!(text.contains(".kiro/skills"), "{text}");
        assert!(text.contains("未安装"), "{text}");
    }

    #[test]
    fn the_skills_pane_lists_the_library_and_the_workspace_only_skills() {
        let text = render_text(&app(), 100, 30);

        assert!(text.contains("brainstorming"), "{text}");
        assert!(text.contains("code-review"), "{text}");
        assert!(text.contains("仅在工作区（未入库）"), "{text}");
        assert!(text.contains("my-local-skill"), "{text}");
    }

    #[test]
    fn without_a_selected_target_the_skills_pane_only_asks_for_one() {
        let mut app = app();
        app.selected_targets.clear();

        let text = render_text(&app, 100, 30);

        assert!(
            text.contains("在左侧用 Space 选择要配置的 target"),
            "{text}"
        );
        assert!(!text.contains("brainstorming"), "{text}");
    }

    #[test]
    fn a_terminal_that_is_too_small_says_so_and_nothing_else() {
        let text = render_text(&app(), 50, 10);

        assert!(text.contains("终端太小"), "{text}");
        assert!(!text.contains("Targets"), "{text}");
    }

    #[test]
    fn wrap_breaks_at_spaces_and_between_characters_without_them() {
        assert_eq!(wrap("hello world foo", 5), ["hello", "world", "foo"]);
        assert_eq!(wrap("hello world foo", 8), ["hello", "world", "foo"]);
        assert_eq!(wrap("one line", 80), ["one line"]);
        assert_eq!(wrap("   ", 80), Vec::<String>::new());
        // Chinese breaks anywhere; a word in it is kept whole.
        let text = "未检测到读取方 agent，仍可部署";
        let lines = wrap(text, 10);
        assert_eq!(lines, ["未检测到读", "取方", "agent，仍", "可部署"]);
        for line in &lines {
            assert!(display_width(line) <= 10, "{line:?}");
        }
        assert_eq!(lines.join(" ").replace(' ', ""), text.replace(' ', ""));
    }

    #[test]
    fn wrap_never_starts_a_line_with_closing_punctuation_and_cuts_long_words() {
        // The number before the bracket comes along with it.
        assert_eq!(
            wrap("链接（#653）。现在", 10),
            ["链接（", "#653）。现", "在"]
        );
        assert_eq!(wrap("（v1.2）x", 6), ["（", "v1.2）", "x"]);
        // A Chinese character before its full stop comes along.
        assert_eq!(
            wrap("不加载指向工作区外的链。现在", 10),
            ["不加载指向", "工作区外的", "链。现在",]
        );
        // A word before its comma moves whole, to the space before it.
        assert_eq!(wrap("abc skill，x", 9), ["abc", "skill，x"]);
        // A line that is one word ends before the punctuation regardless.
        assert_eq!(wrap("abskill，x", 8), ["abskill", "，x"]);
        // One word wider than the line.
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(
            wrap("supercalifragilisticexpialidocious!", 10),
            ["supercalif", "ragilistic", "expialidoc", "ious!"]
        );
        // A line of one column still takes one character at a time.
        assert_eq!(wrap("ab cd", 1), ["a", "b", "c", "d"]);
    }

    #[test]
    fn the_help_modal_lists_the_keys() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = crate::backend::fake::app(lang);
            app.modal = Some(crate::app::Modal::Help);

            let text = render_text(&app, 110, 30);

            assert!(
                text.contains(crate::i18n::tr(lang, Key::HelpTitle)),
                "{text}"
            );
            assert!(text.contains("PgUp"), "{text}");
            assert!(text.contains("Presets"), "{text}");
            assert!(text.contains("PgDn"), "{text}");
            assert!(
                text.contains(crate::i18n::tr(lang, Key::HelpRowDedupe)),
                "{}",
                text
            );
        }
    }
}
