//! The Skills pane: the library, with one dot per selected target, and below
//! it — under a heading of its own — the skills that only exist in the
//! workspace. One list for the cursor: it walks down the library rows, over
//! the heading, into the workspace-only rows. The search and the tag filter
//! (M7) decide which rows are listed; the title says so.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{App, ListRow, Pane};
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

    let rows = app.list_rows();
    if rows.is_empty() && app.filter.is_active() {
        // Nothing passes the filter: say so, and the way back, instead of
        // leaving an empty pane under a title that explains nothing.
        frame.render_widget(
            Paragraph::new(wrapped(app, Key::NoMatches, inner.width as usize)),
            inner,
        );
        return;
    }

    // The workspace-only block follows the last library row rather than
    // being pinned to the bottom, so a short library reads top-down. It is
    // the rows after the heading, as far as the scroll is concerned.
    let heading = heading_line(&rows);
    let lines = rows.len() + usize::from(heading.is_some());
    let cursor = app.skill_cursor + usize::from(heading.is_some_and(|at| app.skill_cursor >= at));
    let (start, end) = visible_window(cursor, lines, inner.height as usize, &app.skill_scroll);
    app.skills_page.set(inner.height.max(1) as usize);
    // The library rows on screen decide the name column; the heading and the
    // workspace-only rows after them do not.
    let shown = &rows[start.min(rows.len())..end.min(rows.len())];
    let names = name_column(app, shown, inner.width as usize);
    for line in start..end {
        let row = Rect::new(inner.x, inner.y + (line - start) as u16, inner.width, 1);
        if Some(line) == heading {
            frame.render_widget(Paragraph::new(heading_text(app, &rows)), row);
            continue;
        }
        let index = line - usize::from(heading.is_some_and(|at| line > at));
        let Some(entry) = rows.get(index) else {
            continue;
        };
        let at_cursor = index == app.skill_cursor;
        let text = match entry {
            ListRow::Skill(skill) => skill_line(
                app,
                &app.snapshot.skills[*skill],
                at_cursor,
                names,
                inner.width as usize,
            ),
            ListRow::ProjectOnly(only) => {
                let only = &app.snapshot.project_only[*only];
                let marker = if at_cursor { "▸ " } else { "  " };
                let target = app
                    .snapshot
                    .target(&only.target_id)
                    .map(|target| target.dir_label.as_str())
                    .unwrap_or("");
                let room = (inner.width as usize)
                    .saturating_sub(display_width(marker) + 3 + display_width(target));
                format!("{marker}{}   {target}", truncate(&only.name, room))
            }
        };
        frame.render_widget(
            Paragraph::new(text).style(row_style(at_cursor, focused, false)),
            row,
        );
    }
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

/// Names line up in a column so the dots do too, as long as the pane has room
/// for the widest name on screen and one dot per selected target: a long
/// name the filter hides must not push the dots of everything else right.
fn name_column(app: &App, rows: &[ListRow], width: usize) -> usize {
    name_column_for(
        rows.iter()
            .filter_map(|row| match row {
                ListRow::Skill(index) => app.snapshot.skills.get(*index),
                ListRow::ProjectOnly(_) => None,
            })
            .map(|skill| display_width(&skill.name)),
        app.selected_targets.len(),
        width,
    )
}

/// The heading of the workspace-only block, as the line it takes in the
/// list: `None` when there is no such row to go under it.
fn heading_line(rows: &[ListRow]) -> Option<usize> {
    rows.iter()
        .position(|row| matches!(row, ListRow::ProjectOnly(_)))
}

fn heading_text(app: &App, rows: &[ListRow]) -> String {
    format!(
        "── {} {} ──",
        tr(app.lang, Key::ProjectOnlyHeading),
        rows.iter()
            .filter(|row| matches!(row, ListRow::ProjectOnly(_)))
            .count(),
    )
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
