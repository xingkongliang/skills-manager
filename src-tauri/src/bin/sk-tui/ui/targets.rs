//! The Targets pane: one physical skills directory per row.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{App, Pane};
use crate::i18n::{tr, Key};
use crate::model::{target_display_order, TargetRow, Unavailable};
use crate::ui::{
    display_width, pane_block, row_style, spread, truncate, visible_window, TARGET_ROW_HEIGHT,
};

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Pane::Targets;
    let block = pane_block(title(app), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }

    let order = target_display_order(&app.snapshot.targets);
    let visible = (inner.height / TARGET_ROW_HEIGHT) as usize;
    if visible == 0 {
        return;
    }
    app.targets_page.set(visible);
    let (start, end) = visible_window(app.target_cursor, order.len(), visible, &app.target_scroll);

    for (position, &index) in order.iter().enumerate().take(end).skip(start) {
        let target = &app.snapshot.targets[index];
        let at_cursor = position == app.target_cursor;
        let style = row_style(at_cursor, focused, !target.selectable);
        let y = inner.y + (position - start) as u16 * TARGET_ROW_HEIGHT;
        for (offset, line) in lines(app, target, at_cursor, inner.width as usize)
            .into_iter()
            .enumerate()
        {
            let row = Rect::new(inner.x, y + offset as u16, inner.width, 1);
            frame.render_widget(Paragraph::new(line).style(style), row);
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

fn lines<'a>(app: &App, target: &TargetRow, at_cursor: bool, width: usize) -> [Line<'a>; 2] {
    let marker = if at_cursor { "▸ " } else { "  " };
    let checkbox = if !target.selectable {
        "·   "
    } else if app.is_selected(&target.id) {
        "[x] "
    } else {
        "[ ] "
    };

    let mut first = format!("{marker}{checkbox}{}", target.dir_label);
    if let Some(reason) = target.unavailable {
        first.push_str("  ");
        first.push_str(tr(app.lang, reason_key(reason)));
    }
    first = truncate(&first, width);

    let indent = " ".repeat(display_width(marker) + display_width(checkbox));
    let names = format!("{indent}{}", target.member_names.join("/"));
    let deployed = app.snapshot.deployed_count(&target.id).to_string();

    [
        Line::from(first),
        Line::from(spread(&names, &deployed, width)),
    ]
}

fn reason_key(reason: Unavailable) -> Key {
    match reason {
        Unavailable::NotInstalled => Key::NotInstalled,
        Unavailable::Disabled => Key::Disabled,
    }
}
