//! ratatui rendering. Every word on screen comes from `i18n::tr`; what is
//! left in the code is symbols and punctuation. No colours anywhere: state
//! is told apart by symbols (`[x]`, `●`, `◌`, `≠`) and by the three text
//! attributes, which is also all `NO_COLOR` asks for.

pub mod detail;
pub mod help;
pub mod import;
pub mod presets;
pub mod preview;
pub mod skills;
pub mod tags;
pub mod targets;

use std::cell::Cell;
use std::cmp::Reverse;

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

use crate::app::{App, Modal, Pane, Pending, SearchInput};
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

    // The library goes on the frame's bottom edge, at the right: it would
    // not fit next to the workspace path on 80 columns, and that is where
    // it does not compete with anything.
    let library = header_library(app);
    let block = Block::bordered()
        .title(header(app))
        .title_bottom(Line::from(library).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [body, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(inner);
    render_footer(frame, footer, app);

    // Before the first snapshot there is nothing to put in the panes: the
    // frame says "loading…" and that is all it says.
    if !app.snapshot_loaded() {
        if let Some(Modal::Loading) = &app.modal {
            preview::render_notice(
                frame,
                area,
                tr(app.lang, Key::LoadingTitle),
                tr(app.lang, Key::LoadingText),
            );
        }
        return;
    }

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
        Some(Modal::Help { view }) => help::render(frame, area, app, view),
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
        Some(Modal::Loading) => preview::render_notice(
            frame,
            area,
            tr(app.lang, Key::LoadingTitle),
            tr(app.lang, Key::LoadingText),
        ),
        Some(Modal::ConfirmQuit) => preview::render_confirm_quit(frame, area, app),
        Some(Modal::ImportPreview {
            request,
            plan,
            view,
        }) => import::render(frame, area, app, request, plan, view),
        Some(Modal::ConfirmToggle {
            request,
            skill_name,
        }) => preview::render_confirm_toggle(frame, area, app, request, skill_name),
        Some(Modal::PresetPicker { view }) => presets::render_picker(frame, area, app, view),
        Some(Modal::PresetMembers { preset, view }) => {
            presets::render_members(frame, area, app, preset, view)
        }
        Some(Modal::TagFilter {
            chosen,
            cursor,
            view,
        }) => tags::render(frame, area, app, chosen, *cursor, view),
        Some(Modal::SkillDetail {
            skill,
            doc,
            doc_error,
            view,
        }) => detail::render(frame, area, app, skill, doc, doc_error.as_deref(), view),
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

/// `库: ~/.skills-manager/skills`: which library is in use, its path with the
/// home directory written as `~`.
fn header_library(app: &App) -> String {
    format!(
        "{}: {}",
        tr(app.lang, Key::HeaderLibrary),
        app.snapshot.library_label
    )
}

/// The title: which workspace (or global mode), and how copies are written.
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

    // While the search prompt is open, the line is the prompt.
    if let Some(input) = &app.search {
        frame.render_widget(search_line(app, input, inner.width as usize), inner);
        return;
    }
    let line = match &app.status {
        Some(status) => Span::styled(
            status.text.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        None => Span::raw(footer_hints(app, inner.width as usize)),
    };
    frame.render_widget(Paragraph::new(line), inner);
}

/// The search prompt, `筛选: pdf▏`, with the keys that end it at the end of
/// the line.
fn search_line(app: &App, input: &SearchInput, width: usize) -> Line<'static> {
    let typed = format!("{}{}", tr(app.lang, Key::SearchPrompt), input.query);
    let keys = tr(app.lang, Key::SearchKeys);
    let padding = width.saturating_sub(display_width(&typed) + 1 + display_width(keys) + 1);
    Line::from(vec![
        Span::raw(typed),
        // The cursor: a reversed cell, which is one column wide everywhere.
        Span::styled(" ", Style::default().add_modifier(Modifier::REVERSED)),
        Span::raw(" ".repeat(padding)),
        Span::styled(keys, Style::default().add_modifier(Modifier::DIM)),
    ])
}

/// The key hints that fit in `width` columns: the focused pane's keys, the
/// ones that hold anywhere, and at the end — always — what is pending and
/// the two ways out. What does not fit is dropped, the least useful first.
fn footer_hints(app: &App, width: usize) -> String {
    let lang = app.lang;
    let hint = |key: Key, rank: u8| (tr(lang, key).to_string(), rank);
    // The text, and how readily it is dropped: 0 is kept, then the higher
    // the readier.
    let mut hints: Vec<(String, u8)> = Vec::new();
    match app.focus {
        Pane::Targets => {
            hints.push(hint(Key::HintToggleTarget, 3));
            hints.push(hint(Key::HintOnlyThis, 1));
        }
        Pane::Skills => {
            hints.push(hint(Key::HintToggleSkill, 3));
            hints.push(hint(Key::HintSearch, 2));
            hints.push(hint(Key::HintTags, 2));
            hints.push(hint(Key::HintToggleEnabled, 2));
            hints.push(hint(Key::HintImport, 2));
        }
        Pane::Presets => hints.push(hint(Key::HintPresetKeys, 3)),
    }
    hints.extend([
        hint(Key::HintTab, 4),
        hint(Key::HintMove, 4),
        hint(Key::HintPresets, 1),
        hint(Key::HintRefresh, 3),
    ]);
    if !app.changeset.is_empty() {
        let (adds, removes) = app.changeset.counts();
        hints.push((
            format!("{} +{adds} −{removes}", tr(lang, Key::PendingLabel)),
            0,
        ));
        let elsewhere = pending_elsewhere(app);
        if elsewhere > 0 {
            hints.push((
                format!("（{elsewhere} {}）", tr(lang, Key::PendingElsewhere)),
                2,
            ));
        }
        hints.push(hint(Key::HintApply, 5));
        hints.push(hint(Key::HintClear, 5));
    }
    hints.push(hint(Key::HintHelp, 0));
    hints.push(hint(Key::HintQuit, 0));
    fit_hints(hints, width)
}

/// `hints` joined with two spaces, after dropping — least useful first, and
/// among equals the one furthest right — whatever does not fit in `width`.
/// Hints rated 0 stay; if even those are too wide, the line is cut.
fn fit_hints(hints: Vec<(String, u8)>, width: usize) -> String {
    fn total(hints: &[(String, u8)]) -> usize {
        hints
            .iter()
            .map(|(text, _)| display_width(text))
            .sum::<usize>()
            + 2 * hints.len().saturating_sub(1)
    }
    let mut hints = hints;
    while total(&hints) > width {
        let least_useful = hints
            .iter()
            .enumerate()
            .filter(|(_, (_, rank))| *rank > 0)
            // The lowest rank goes first; of equal rank, the last one.
            .min_by_key(|(index, (_, rank))| (*rank, Reverse(*index)))
            .map(|(index, _)| index);
        match least_useful {
            Some(index) => {
                hints.remove(index);
            }
            None => break,
        }
    }
    truncate(
        &hints
            .into_iter()
            .map(|(text, _)| text)
            .collect::<Vec<_>>()
            .join("  "),
        width,
    )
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
    use ratatui::style::Color;
    use ratatui::Terminal;

    use super::{display_width, fit_hints, wrap};
    use crate::app::{App, Modal, Pane, ScrollView, SearchInput};
    use crate::i18n::{tr, Key, Lang};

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

    /// The library sits on the bottom edge, at the right: next to the
    /// workspace path it would not fit on 80 columns.
    #[test]
    fn the_bottom_edge_names_the_library_however_narrow_the_terminal() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = crate::backend::fake::app(lang);
            app.snapshot.library_label = "~/elsewhere/skills".to_string();

            let text = render_text(&app, 80, 24);

            let library = format!("{}: ~/elsewhere/skills", tr(lang, Key::HeaderLibrary));
            assert!(text.contains(&library), "{lang:?}: {text}");
            let bottom = text.lines().last().expect("the last row");
            assert!(bottom.ends_with(&format!("{library}┘")), "{bottom}");
            assert!(bottom.starts_with('└'), "{bottom}");
        }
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

    /// A search and a tag filter narrow the list and say so in the title,
    /// over the library rows and the workspace-only ones alike.
    #[test]
    fn the_skills_pane_title_says_what_is_filtered_out() {
        let mut app = app();
        app.focus = Pane::Skills;
        app.filter.query = "brain".to_string();

        let text = render_text(&app, 100, 30);

        assert!(text.contains("Skills  1/2  筛选: brain"), "{text}");
        assert!(text.contains("brainstorming"), "{text}");
        assert!(!text.contains("code-review"), "{text}");
        assert!(!text.contains("my-local-skill"), "{text}");

        // A query only the workspace-only skill matches: its block, alone.
        app.filter.query = "workspace".to_string();
        let text = render_text(&app, 100, 30);
        assert!(text.contains("Skills  0/2  筛选: workspace"), "{text}");
        assert!(!text.contains("brainstorming"), "{text}");
        assert!(text.contains("仅在工作区（未入库） 1"), "{text}");
        // The cursor clamps onto the one row left.
        assert!(text.contains("▸ my-local-skill   .claude/skills"), "{text}");

        app.filter.query = String::new();

        app.filter.query = String::new();
        app.filter.tags =
            std::collections::BTreeSet::from([crate::filter::TagChoice::Tag("rust".to_string())]);
        let text = render_text(&app, 100, 30);
        assert!(text.contains("Skills  0/2  标签: rust"), "{text}");
        assert!(text.contains("没有匹配的 skill"), "{text}");

        app.filter = Default::default();
        let text = render_text(&app, 100, 30);
        // The plain title again: the count, and nothing about a filter.
        assert!(text.contains("Skills  2─"), "{text}");
        assert!(!text.contains("Skills  2/"), "{text}");
        assert!(!text.contains("筛选"), "{text}");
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

    /// The footer shows the prompt while the search is open, and the keys
    /// that end it.
    #[test]
    fn the_footer_is_the_search_prompt_while_it_is_open() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = crate::backend::fake::app(lang);
            app.search = Some(SearchInput {
                query: "pdf".to_string(),
            });

            let text = render_text(&app, 100, 30);

            assert!(
                text.contains(&format!("{}pdf", super::tr(lang, Key::SearchPrompt))),
                "{text}"
            );
            assert!(text.contains(super::tr(lang, Key::SearchKeys)), "{text}");
            assert!(!text.contains("Tab"), "{text}");
        }
    }

    /// The line holds what fits: the ways out stay, the least useful hint
    /// goes first, and among equals the one furthest right.
    #[test]
    fn hints_that_do_not_fit_are_dropped_least_useful_first() {
        let hints = vec![
            ("one".to_string(), 1),
            ("two".to_string(), 1),
            ("three".to_string(), 0),
            ("four".to_string(), 2),
        ];
        // "one  two  three  four" is 21 columns.
        assert_eq!(fit_hints(hints.clone(), 21), "one  two  three  four");
        // two (equal to one, further right) goes, then one.
        assert_eq!(fit_hints(hints.clone(), 20), "one  three  four");
        assert_eq!(fit_hints(hints.clone(), 13), "three  four");
        // What can go has gone; only what stays is left.
        assert_eq!(fit_hints(hints, 6), "three");
        // Pinned hints that still do not fit are cut, like anything else.
        let pinned = vec![("three".to_string(), 0), ("four".to_string(), 0)];
        assert_eq!(fit_hints(pinned, 6), "three…");
        assert_eq!(fit_hints(Vec::new(), 10), "");
    }

    #[test]
    fn the_footer_keeps_the_ways_out_however_narrow() {
        let mut app = app();
        app.focus = Pane::Skills;
        let target = app.snapshot.targets[0].clone();
        app.changeset.toggle(&app.snapshot.skills[0], &[&target]);

        let text = render_text(&app, 80, 24);

        assert!(text.contains("? 帮助  q 退出"), "{text}");
        assert!(text.contains("待执行"), "{text}");
        assert!(text.contains("a 预览并执行"), "{text}");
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
            app.modal = Some(Modal::Help {
                view: ScrollView::new(),
            });

            let text = render_text(&app, 110, 30);

            assert!(
                text.contains(crate::i18n::tr(lang, Key::HelpTitle)),
                "{text}"
            );
            assert!(text.contains("PgUp"), "{text}");
            assert!(text.contains("Presets"), "{text}");
            assert!(text.contains("PgDn"), "{text}");
            assert!(
                text.contains(crate::i18n::tr(lang, Key::HelpClose)),
                "{text}"
            );
        }
    }

    /// Whatever `NO_COLOR`: no cell of any frame carries a colour, so state
    /// is told apart by symbols and attributes alone.
    #[test]
    fn no_frame_uses_colour() {
        let mut app = app();
        app.focus = Pane::Skills;
        for modal in [
            None,
            Some(Modal::Help {
                view: ScrollView::new(),
            }),
            Some(Modal::TagFilter {
                chosen: Default::default(),
                cursor: 0,
                view: ScrollView::new(),
            }),
            Some(Modal::Loading),
            Some(Modal::ConfirmQuit),
        ] {
            app.modal = modal;
            let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
            terminal.draw(|frame| app.render(frame)).unwrap();
            for cell in terminal.backend().buffer().content() {
                assert_eq!(cell.fg, Color::Reset, "{:?}", app.modal);
                assert_eq!(cell.bg, Color::Reset, "{:?}", app.modal);
            }
        }
    }
}
