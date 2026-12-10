//! The Targets pane: one physical skills directory per row — two lines for
//! most, a third for the universal `.agents/skills`.

use std::cell::Cell;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{App, Pane};
use crate::i18n::{tr, trf, Key};
use crate::model::{target_display_order, TargetRow, Unavailable};
use crate::ui::{
    display_width, pane_block, row_style, spread, truncate, universal_needs_owner, wrap,
};

/// A row's first two lines: the directory, then the agents that read it.
const ROW_HEIGHT: u16 = 2;

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Pane::Targets;
    let block = pane_block(title(app), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }

    let order = target_display_order(&app.snapshot.targets);
    let heights: Vec<u16> = order
        .iter()
        .map(|&index| row_height(app, &app.snapshot.targets[index], inner.width as usize))
        .collect();
    let (start, end) = visible_rows(
        app.target_cursor,
        &heights,
        inner.height,
        &app.target_scroll,
    );
    app.targets_page.set((end - start).max(1));

    let mut y = inner.y;
    for (position, &index) in order.iter().enumerate().take(end).skip(start) {
        let target = &app.snapshot.targets[index];
        let at_cursor = position == app.target_cursor;
        let style = row_style(at_cursor, focused, !target.selectable);
        for line in lines(app, target, at_cursor, inner.width as usize) {
            // The last row on screen may run past the pane: its tail is cut.
            let row = Rect::new(inner.x, y, inner.width, 1).intersection(inner);
            if row.is_empty() {
                break;
            }
            frame.render_widget(Paragraph::new(line).style(style), row);
            y += 1;
        }
    }
}

fn title(app: &App) -> String {
    format!(
        "{} ({}/{} {})",
        tr(app.lang, Key::PaneTargets),
        app.selected_targets.len(),
        app.snapshot.targets.len(),
        tr(app.lang, Key::TargetsSelected),
    )
}

/// Two lines, plus the universal directory's [`note`], wrapped to `width`.
fn row_height(app: &App, target: &TargetRow, width: usize) -> u16 {
    ROW_HEIGHT + note_lines(app, target, width).len() as u16
}

/// The rows that fit in `height` lines, starting where the list was scrolled
/// to, moved as little as possible to keep the cursor row on screen.
fn visible_rows(
    cursor: usize,
    heights: &[u16],
    height: u16,
    scroll: &Cell<usize>,
) -> (usize, usize) {
    let fits = |start: usize, end: usize| heights[start..end].iter().sum::<u16>() <= height;
    let mut start = scroll.get().min(heights.len());
    if cursor < start {
        start = cursor;
    }
    while start < cursor && !fits(start, cursor + 1) {
        start += 1;
    }
    let mut end = start;
    while end < heights.len() && fits(start, end + 1) {
        end += 1;
    }
    // A row taller than the pane is still drawn, cut, rather than skipped:
    // the cursor has to be able to reach it.
    if end <= cursor && end < heights.len() {
        end = cursor + 1;
    }
    scroll.set(start);
    (start, end)
}

fn lines(app: &App, target: &TargetRow, at_cursor: bool, width: usize) -> Vec<Line<'static>> {
    let marker = if at_cursor { "▸ " } else { "  " };
    let checkbox = if !target.selectable {
        "·   "
    } else if app.is_selected(&target.id) {
        "[x] "
    } else {
        "[ ] "
    };
    let title = if target.is_universal {
        trf(app.lang, Key::UniversalTitle, &[("dir", &target.dir_label)])
    } else {
        target.dir_label.clone()
    };
    let mut first = format!("{marker}{checkbox}{title}");
    // The universal directory's reason has a line of its own below: it names
    // the directory and the agents, too much for this one.
    match target.unavailable {
        Some(reason @ (Unavailable::NotInstalled | Unavailable::Disabled)) => {
            first.push_str("  ");
            first.push_str(tr(app.lang, reason_key(reason)));
        }
        _ => {}
    }
    let first = truncate(&first, width);

    let indent = " ".repeat(display_width(marker) + display_width(checkbox));
    let names = format!("{indent}{}", target.member_names.join("/"));
    let deployed = app.snapshot.deployed_count(&target.id).to_string();
    let mut lines = vec![
        Line::from(first),
        Line::from(spread(&names, &deployed, width)),
    ];
    lines.extend(note_lines(app, target, width));
    lines
}

/// The lines a universal row adds after its two: its [`note`], greyed and
/// indented under the agents, broken to the pane's width.
fn note_lines(app: &App, target: &TargetRow, width: usize) -> Vec<Line<'static>> {
    let Some(note) = note(app, target) else {
        return Vec::new();
    };
    // The same indent as the agents: the checkbox column, plus one space.
    let indent = " ".repeat(display_width("▸ [x] "));
    wrap(&note, width.saturating_sub(indent.len() + 1))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let prefix = if index == 0 {
                indent.clone()
            } else {
                format!("{indent}  ")
            };
            Line::from(Span::styled(
                format!("{prefix}{part}"),
                Style::default().add_modifier(Modifier::DIM),
            ))
        })
        .collect()
}

/// What the universal row says beyond its agents: why it cannot be used (the
/// global directory without an agent that owns it), why it can be used
/// although no reader was detected (project mode), or who else reads it
/// (global mode). A row refused as disabled says that on its first line.
fn note(app: &App, target: &TargetRow) -> Option<String> {
    if !target.is_universal {
        return None;
    }
    match target.unavailable {
        Some(Unavailable::UniversalNeedsOwner) => Some(universal_needs_owner(app.lang, target)),
        Some(_) => None,
        None if !target.installed => Some(tr(app.lang, Key::UniversalUndetected).to_string()),
        None if !target.extra_readers.is_empty() => Some(trf(
            app.lang,
            Key::UniversalAlsoReadBy,
            &[("names", &target.extra_readers.join(" / "))],
        )),
        None => None,
    }
}

fn reason_key(reason: Unavailable) -> Key {
    match reason {
        Unavailable::NotInstalled => Key::NotInstalled,
        Unavailable::Disabled => Key::Disabled,
        Unavailable::UniversalNeedsOwner => Key::UniversalNeedsOwner,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;
    use crate::i18n::Lang;
    use crate::model::{Snapshot, Unavailable};
    use crate::ui::tests::render_text;

    /// The fake snapshot, with `.claude/skills` standing in for the universal
    /// directory: selectable without a reader detected, as in project mode.
    fn universal_snapshot() -> Snapshot {
        let mut snapshot = fake::snapshot();
        let target = &mut snapshot.targets[0];
        target.is_universal = true;
        target.dir_label = ".agents/skills".to_string();
        target.installed = false;
        target.selectable = true;
        target.unavailable = None;
        snapshot
    }

    fn project_app() -> App {
        fake::counted_with(Lang::Zh, universal_snapshot()).0
    }

    /// The same row in global mode, read by Codex and Pi besides Cline.
    fn global_app() -> App {
        let mut snapshot = universal_snapshot();
        let target = &mut snapshot.targets[0];
        target.installed = true;
        target.dir_label = "~/.agents/skills".to_string();
        target.member_names = vec!["Cline".to_string(), "Warp".to_string()];
        target.extra_readers = vec!["Codex".to_string(), "Pi".to_string()];
        fake::counted_in_mode(
            &crate::backend::ModeInfo::Global {
                home: std::path::PathBuf::from("/home/me"),
            },
            Lang::Zh,
            snapshot,
        )
        .0
    }

    #[test]
    fn a_universal_row_is_starred_and_says_no_reader_was_detected() {
        let text = render_text(&project_app(), 140, 30);

        assert!(text.contains("▸ [x] ★ .agents/skills（通用）"), "{text}");
        assert!(text.contains("未检测到读取方 agent，仍可部署"), "{text}");
        let title = text.lines().find(|line| line.contains('★')).unwrap();
        assert!(
            !title.contains("未安装"),
            "selectable, so no refusal: {title}"
        );
    }

    /// In a 100-column terminal the pane is 29 columns wide: the title is
    /// cut after the directory, which stays readable, and the note wraps.
    #[test]
    fn a_universal_row_stays_readable_in_a_narrow_pane() {
        let text = render_text(&project_app(), 100, 30);

        assert!(text.contains("▸ [x] ★ .agents/skills（通用"), "{text}");
        assert!(
            text.contains("未检测到读取方         "),
            "the note's first line: {text}"
        );
        assert!(
            text.contains("agent，仍可部署"),
            "the note's second line, under the first: {text}"
        );
    }

    #[test]
    fn a_universal_row_in_global_mode_names_who_else_reads_it() {
        let text = render_text(&global_app(), 140, 30);

        assert!(text.contains("★ ~/.agents/skills（通用）"), "{text}");
        assert!(text.contains("Cline/Warp"), "{text}");
        assert!(text.contains("也会读取：Codex / Pi"), "{text}");
        assert!(!text.contains("未检测到"), "{text}");
    }

    #[test]
    fn a_universal_row_without_an_owner_says_which_agents_would_do() {
        let mut app = global_app();
        let target = &mut app.snapshot.targets[0];
        target.selectable = false;
        target.unavailable = Some(Unavailable::UniversalNeedsOwner);
        target.extra_readers.clear();

        let text = render_text(&app, 140, 30);

        // Listed first among the rows that cannot be used, so the cursor is on it.
        assert!(text.contains("▸ ·   ★ ~/.agents/skills（通用）"), "{text}");
        assert!(text.contains("全局 ~/.agents/skills 需要 Cline"), "{text}");
        assert!(text.contains("或 Warp 已安装并启用"), "{text}");
    }

    #[test]
    fn a_disabled_universal_row_keeps_the_short_reason_on_its_first_line() {
        let mut app = project_app();
        let target = &mut app.snapshot.targets[0];
        target.enabled = false;
        target.selectable = false;
        target.unavailable = Some(Unavailable::Disabled);

        let text = render_text(&app, 140, 30);

        assert!(text.contains("★ .agents/skills（通用）  已禁用"), "{text}");
        assert!(
            !text.contains("仍可部署"),
            "refused, so the hint about deploying anyway is not shown: {text}"
        );
    }

    /// A taller row scrolls like the others: the cursor reaching it keeps the
    /// rows before it on screen as far as they fit.
    #[test]
    fn rows_with_a_third_line_scroll_to_keep_the_cursor_visible() {
        let heights = [2, 3, 2, 3];
        let scroll = Cell::new(0);
        assert_eq!(
            visible_rows(0, &heights, 8, &scroll),
            (0, 3),
            "2 + 3 + 2 fit, the next 3 do not"
        );
        assert_eq!(scroll.get(), 0);
        assert_eq!(
            visible_rows(3, &heights, 8, &scroll),
            (1, 4),
            "3 + 2 + 3 fit, so the first row goes"
        );
        assert_eq!(scroll.get(), 1);
        assert_eq!(
            visible_rows(0, &heights, 8, &scroll),
            (0, 3),
            "back up: the scroll follows the cursor"
        );
        assert_eq!(
            visible_rows(0, &heights, 2, &scroll),
            (0, 1),
            "a row taller than the pane is still drawn"
        );
        assert_eq!(visible_rows(1, &heights, 2, &scroll), (1, 2));
        assert_eq!(visible_rows(0, &[], 10, &scroll), (0, 0));
    }

    /// With a tall row in the list, the row after it is drawn below it, not
    /// over it.
    #[test]
    fn the_row_after_a_universal_row_starts_on_its_own_line() {
        let mut app = project_app();
        app.snapshot.targets[1].selectable = true;
        app.snapshot.targets[1].installed = true;
        app.snapshot.targets[1].unavailable = None;
        app.snapshot.targets[1].member_names = vec!["Kiro CLI".to_string()];

        let text = render_text(&app, 120, 30);

        let universal = text.find("未检测到读取方").expect("the third line");
        let kiro = text.find(".kiro/skills").expect("the next row");
        assert!(kiro > universal, "{text}");
        assert!(text.contains("Kiro CLI"), "{text}");
    }
}
