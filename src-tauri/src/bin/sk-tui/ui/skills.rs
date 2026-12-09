//! The Skills pane: the library, with one dot per selected target, and below
//! it the skills that only exist in the workspace. The search and the tag
//! filter (M7) decide which library skills are listed; the title says so.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{App, Pane};
use crate::changeset::Op;
use crate::i18n::{tr, Key};
use crate::model::{Cell, SkillRow};
use crate::ui::{display_width, pane_block, row_style, truncate, visible_window};

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Pane::Skills;
    let block = pane_block(title(app), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }

    // The dots and the summary mark only mean something for the targets the
    // user picked, so without a selection the pane says what to do instead of
    // showing a column of circles that all look the same.
    if app.selected_targets.is_empty() {
        frame.render_widget(Paragraph::new(tr(app.lang, Key::SelectTargetsHint)), inner);
        return;
    }

    let only_height = if app.snapshot.project_only.is_empty() {
        0
    } else {
        (app.snapshot.project_only.len() as u16 + 1).min(inner.height / 2)
    };

    // The library rows that pass the filter; the cursor indexes these.
    let rows = app.skill_rows();
    // The workspace-only block follows the last skill row rather than being
    // pinned to the bottom, so a short library reads top-down.
    let available = inner.height.saturating_sub(only_height) as usize;
    let (start, end) = visible_window(app.skill_cursor, rows.len(), available, &app.skill_scroll);
    app.skills_page.set(available.max(1));
    let drawn = (end - start) as u16;
    let list_area = Rect::new(inner.x, inner.y, inner.width, drawn);
    let only_area = Rect::new(
        inner.x,
        inner.y + drawn,
        inner.width,
        inner.height.saturating_sub(drawn),
    );

    if rows.is_empty() && app.filter.is_active() {
        // Nothing passes the filter: say so, and the way back, instead of
        // leaving an empty pane under a title that explains nothing.
        frame.render_widget(
            Paragraph::new(wrapped(app, Key::NoMatches, inner.width as usize)),
            inner,
        );
        return;
    }
    render_library(frame, list_area, app, focused, &rows[start..end], start);
    render_project_only(frame, only_area, app);
}

/// The pane's title, and while a filter is on, how much of the library it
/// leaves and what it is:
///
/// ```text
/// Skills  12/128  筛选: pdf  标签: rust, 无标签
/// ```
fn title(app: &App) -> String {
    let total = app.snapshot.skills.len();
    let mut title = format!("{}  {}", tr(app.lang, Key::PaneSkills), total);
    if !app.filter.is_active() {
        return title;
    }
    title = format!(
        "{}  {}/{}",
        tr(app.lang, Key::PaneSkills),
        app.skill_rows().len(),
        total
    );
    if !app.filter.query.trim().is_empty() {
        title.push_str(&format!(
            "  {}: {}",
            tr(app.lang, Key::SkillsFilterLabel),
            app.filter.query.trim()
        ));
    }
    if let Some(tags) = app.filter.tags_label(app.lang) {
        title.push_str(&format!("  {}: {tags}", tr(app.lang, Key::SkillsTagsLabel)));
    }
    title
}

/// A message broken to the pane's width, so all of it is read.
fn wrapped(app: &App, key: Key, width: usize) -> Vec<Line<'static>> {
    crate::ui::wrap(tr(app.lang, key), width)
        .into_iter()
        .map(Line::from)
        .collect()
}

fn render_library(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    focused: bool,
    rows: &[usize],
    start: usize,
) {
    if area.is_empty() {
        return;
    }
    // Only the names on screen matter for the column: a long name the filter
    // hides must not push the dots of everything else to the right.
    let name_column = name_column_for(
        rows.iter()
            .map(|index| display_width(&app.snapshot.skills[*index].name)),
        app.selected_targets.len(),
        area.width as usize,
    );

    for (offset, index) in rows.iter().enumerate() {
        let position = start + offset;
        let at_cursor = position == app.skill_cursor;
        let row = Rect::new(area.x, area.y + offset as u16, area.width, 1);
        frame.render_widget(
            Paragraph::new(skill_line(
                app,
                &app.snapshot.skills[*index],
                at_cursor,
                name_column,
                area.width as usize,
            ))
            .style(row_style(at_cursor, focused, false)),
            row,
        );
    }
}

/// The width of the name column for rows that list `names`, each followed by
/// a dot per selected target.
pub(crate) fn name_column_for(
    names: impl Iterator<Item = usize>,
    selected: usize,
    width: usize,
) -> usize {
    let widest = names.max().unwrap_or(0);
    // Marker, summary mark, a space, the dots, and a gap before them.
    let fixed = 2 + 3 + 1 + selected + 1;
    widest.min(width.saturating_sub(fixed))
}

/// One Skills row: the cursor marker, the summary mark over the selected
/// targets, the name, one dot per selected target, and the worst sync status
/// among their copies.
pub(crate) fn skill_line(
    app: &App,
    skill: &SkillRow,
    at_cursor: bool,
    name_column: usize,
    width: usize,
) -> String {
    let marker = if at_cursor { "▸ " } else { "  " };
    let dots = dots(app, skill, &app.selected_targets);
    let status = status_mark(skill, &app.selected_targets);

    let prefix = format!(
        "{marker}{} ",
        summary_mark(app, skill, &app.selected_targets)
    );
    let tail = status
        .map(|key| display_width(tr(app.lang, key)) + 2)
        .unwrap_or(0);
    let room = width.saturating_sub(display_width(&prefix) + display_width(&dots) + tail + 1);
    let name = truncate(&skill.name, room.min(name_column));

    let mut line = format!("{prefix}{name}");
    // Pad to the name column, but never past what the row has left.
    line.push_str(&" ".repeat(name_column.min(room).saturating_sub(display_width(&name))));
    line.push(' ');
    line.push_str(&dots);
    if let Some(key) = status {
        line.push_str("  ");
        line.push_str(tr(app.lang, key));
    }
    line
}

/// What the selected targets say about one skill: all of them have it, some
/// of them, or none. Pending changes count, so the mark shows what would be
/// true after `a`.
fn summary_mark(app: &App, skill: &SkillRow, selected: &[String]) -> &'static str {
    let deployed = selected
        .iter()
        .filter(|id| app.changeset.effective(skill, id))
        .count();
    if deployed == 0 {
        "[ ]"
    } else if deployed == selected.len() {
        "[x]"
    } else {
        "[-]"
    }
}

/// One mark per selected target: a pending change (`+` / `−`) if there is
/// one, otherwise what the snapshot says.
fn dots(app: &App, skill: &SkillRow, selected: &[String]) -> String {
    selected
        .iter()
        .map(|id| match app.changeset.pending(id, &skill.id) {
            Some(Op::Add) => '+',
            Some(Op::Remove) => '−',
            None => match skill.cells.get(id).and_then(Cell::deployed) {
                Some(cell) if !cell.enabled => '◌',
                Some(_) => '●',
                None => '○',
            },
        })
        .collect()
}

/// The worst sync status among the selected targets' copies, or nothing when
/// every copy is in sync.
fn status_mark(skill: &SkillRow, selected: &[String]) -> Option<Key> {
    let mut worst: Option<(u8, Key)> = None;
    for id in selected {
        let Some(cell) = skill.cells.get(id).and_then(Cell::deployed) else {
            continue;
        };
        let candidate = match cell.sync_status.as_deref() {
            Some("diverged") => (3, Key::StatusDiverged),
            Some("project_newer") => (2, Key::StatusProjectNewer),
            Some("center_newer") => (1, Key::StatusCenterNewer),
            _ => continue,
        };
        let replaces = match worst {
            Some((rank, _)) => rank < candidate.0,
            None => true,
        };
        if replaces {
            worst = Some(candidate);
        }
    }
    worst.map(|(_, key)| key)
}

fn render_project_only(frame: &mut Frame<'_>, area: Rect, app: &App) {
    if area.height == 0 {
        return;
    }
    let heading = format!(
        "── {} {} ──",
        tr(app.lang, Key::ProjectOnlyHeading),
        app.snapshot.project_only.len()
    );
    let mut lines = vec![Line::from(heading)];
    for row in app
        .snapshot
        .project_only
        .iter()
        .take(area.height as usize - 1)
    {
        let target = app
            .snapshot
            .target(&row.target_id)
            .map(|target| target.dir_label.as_str())
            .unwrap_or("");
        lines.push(Line::from(format!("  {}   {target}", row.name)));
    }
    frame.render_widget(Paragraph::new(lines), area);
}
