//! The Presets pane: one row per preset, with how much of it the selected
//! targets already have — and, when the terminal is too short for the pane,
//! the same rows as a popup. Nothing here writes anything: a row only leads
//! to a preview.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{App, Pane, ScrollView};
use crate::i18n::{tr, trf, Key};
use crate::model::PresetRow;
use crate::ui::preview;
use crate::ui::skills::{name_column_for, skill_line};
use crate::ui::{display_width, pane_block, row_style, truncate, visible_window};

/// The borders and four rows. Below this terminal height `p` opens the
/// popup instead of focusing the pane.
pub const PANE_HEIGHT: u16 = 6;
pub const SHORT_TERMINAL: u16 = 30;

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == Pane::Presets;
    let block = pane_block(title(app), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }
    if app.snapshot.presets.is_empty() {
        frame.render_widget(Paragraph::new(tr(app.lang, Key::StatusNoPresets)), inner);
        return;
    }

    let presets = &app.snapshot.presets;
    let visible = inner.height as usize;
    app.presets_page.set(visible.max(1));
    let (start, end) = visible_window(
        app.preset_cursor,
        presets.len(),
        visible,
        &app.preset_scroll,
    );
    let columns = columns(app, inner.width as usize);
    for (position, preset) in presets.iter().enumerate().take(end).skip(start) {
        let at_cursor = position == app.preset_cursor;
        let row = Rect::new(inner.x, inner.y + (position - start) as u16, inner.width, 1);
        frame.render_widget(
            Paragraph::new(line(app, preset, at_cursor, &columns, inner.width as usize))
                .style(row_style(at_cursor, focused, false)),
            row,
        );
    }
}

fn title(app: &App) -> String {
    format!(
        "{}  {}",
        tr(app.lang, Key::PanePresets),
        app.snapshot.presets.len()
    )
}

/// How many of the preset's skills every selected target has, and how many
/// the preset has.
fn coverage(app: &App, preset: &PresetRow) -> (usize, usize) {
    preset.coverage(&app.snapshot, &app.selected_targets)
}

fn count_text(app: &App, preset: &PresetRow) -> String {
    trf(
        app.lang,
        Key::PresetSkillCount,
        &[("n", &preset.skill_ids.len().to_string())],
    )
}

fn coverage_text(app: &App, preset: &PresetRow) -> String {
    let (deployed, total) = coverage(app, preset);
    trf(
        app.lang,
        Key::PresetCoverage,
        &[
            ("deployed", &deployed.to_string()),
            ("total", &total.to_string()),
        ],
    )
}

/// Where the three parts of a row start, the same for every row so the
/// counts line up. The skill count is the first thing to go when the pane is
/// narrow; the name shrinks last.
struct Columns {
    name_width: usize,
    show_count: bool,
    count_width: usize,
}

fn columns(app: &App, width: usize) -> Columns {
    let presets = &app.snapshot.presets;
    let widest = presets
        .iter()
        .map(|preset| display_width(&preset.name))
        .max()
        .unwrap_or(0);
    let count_width = presets
        .iter()
        .map(|preset| display_width(&count_text(app, preset)))
        .max()
        .unwrap_or(0);
    let coverage_width = presets
        .iter()
        .map(|preset| display_width(&coverage_text(app, preset)))
        .max()
        .unwrap_or(0);
    // Marker, name, gap, count, gap, coverage.
    let with_count = 2 + widest + 2 + count_width + 2 + coverage_width;
    // Marker, name, gap, coverage.
    let without_count = 2 + widest + 2 + coverage_width;
    if with_count <= width {
        Columns {
            name_width: widest,
            show_count: true,
            count_width,
        }
    } else if without_count <= width {
        Columns {
            name_width: widest,
            show_count: false,
            count_width,
        }
    } else {
        Columns {
            name_width: widest.min(width.saturating_sub(2 + 2 + coverage_width)),
            show_count: false,
            count_width,
        }
    }
}

/// One Presets row:
///
/// ```text
/// ▸ Web Dev        12 个 skill   所选 targets：8/12
/// ```
fn line(app: &App, preset: &PresetRow, at_cursor: bool, columns: &Columns, width: usize) -> String {
    let marker = if at_cursor { "▸ " } else { "  " };
    let name = truncate(&preset.name, columns.name_width);
    let mut line = format!(
        "{marker}{name}{}",
        " ".repeat(columns.name_width.saturating_sub(display_width(&name)))
    );
    if columns.show_count {
        let count = count_text(app, preset);
        line.push_str("  ");
        line.push_str(&count);
        line.push_str(&" ".repeat(columns.count_width - display_width(&count) + 2));
    } else {
        line.push_str("  ");
    }
    line.push_str(&coverage_text(app, preset));
    truncate(&line, width)
}

/// The list as a popup, for a terminal too short for the pane. It leaves the
/// status line visible: a refused `d` says why there.
pub fn render_picker(frame: &mut Frame<'_>, area: Rect, app: &App, view: &ScrollView) {
    let width = popup_width(area) as usize;
    let columns = columns(app, width);
    let body: Vec<Line<'static>> = app
        .snapshot
        .presets
        .iter()
        .enumerate()
        .map(|(position, preset)| {
            Line::from(line(
                app,
                preset,
                position == app.preset_cursor,
                &columns,
                width,
            ))
        })
        .collect();
    preview::draw_fit(
        frame,
        area,
        tr(app.lang, Key::PresetPickerTitle),
        &body,
        tr(app.lang, Key::PresetPickerKeys),
        view,
        area.height.saturating_sub(4),
    );
}

/// The members of a preset, each with how it stands on the selected targets.
pub fn render_members(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    preset: &PresetRow,
    view: &ScrollView,
) {
    let width = popup_width(area) as usize;
    let members: Vec<&crate::model::SkillRow> = app
        .snapshot
        .skills
        .iter()
        .filter(|skill| preset.skill_ids.contains(&skill.id))
        .collect();
    let name_column = name_column_for(
        members.iter().map(|skill| display_width(&skill.name)),
        app.selected_targets.len(),
        width,
    );
    let body: Vec<Line<'static>> = preset
        .skill_ids
        .iter()
        .map(
            |id| match app.snapshot.skills.iter().find(|skill| &skill.id == id) {
                Some(skill) => Line::from(member_line(app, skill, name_column, width)),
                None => Line::from(format!(
                    "  {id}  ({})",
                    tr(app.lang, Key::PresetMemberMissing)
                )),
            },
        )
        .collect();
    let footer = [
        tr(app.lang, Key::ResultClose),
        tr(app.lang, Key::PreviewScroll),
    ]
    .join("  ");
    let title = trf(
        app.lang,
        Key::PresetMembersTitle,
        &[
            ("name", &preset.name),
            ("n", &preset.skill_ids.len().to_string()),
        ],
    );
    preview::draw_fit(
        frame,
        area,
        &title,
        &body,
        &footer,
        view,
        area.height.saturating_sub(4),
    );
}

/// One member row: the Skills pane's row, minus the cursor marker. Without a
/// selected target there are no dots to show, so only the name.
fn member_line(
    app: &App,
    skill: &crate::model::SkillRow,
    name_column: usize,
    width: usize,
) -> String {
    if app.selected_targets.is_empty() {
        return format!("  {}", truncate(&skill.name, width.saturating_sub(2)));
    }
    skill_line(app, skill, false, name_column, width)
}

/// The inner width of the popups, the same as the plan preview's.
fn popup_width(area: Rect) -> u16 {
    area.width.saturating_sub(4).max(40).saturating_sub(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ScrollView;
    use crate::backend::fake;
    use crate::i18n::Lang;
    use crate::model::Cell as ModelCell;
    use crate::ui::tests::render_text;

    fn app() -> App {
        let mut app = fake::app(Lang::Zh);
        app.snapshot.presets = fake::preset_snapshot().presets;
        app
    }

    #[test]
    fn the_pane_lists_the_presets_with_their_coverage() {
        let text = render_text(&app(), 100, 30);

        assert!(text.contains("Presets  2"), "{text}");
        assert!(text.contains("▸ Web Dev"), "{text}");
        assert!(text.contains("2 个 skill"), "{text}");
        // brainstorming is on claude_code, code-review too: 2/2. Data has
        // one member that is there and one the library lost: 1/2.
        assert!(text.contains("所选 targets：2/2"), "{text}");
        assert!(text.contains("Data"), "{text}");
        assert!(text.contains("所选 targets：1/2"), "{text}");
    }

    #[test]
    fn the_coverage_only_counts_skills_every_selected_target_has() {
        let mut app = app();
        let code_review = app
            .snapshot
            .skills
            .iter_mut()
            .find(|skill| skill.name == "code-review")
            .unwrap();
        code_review
            .cells
            .insert("claude_code".to_string(), ModelCell::Absent);

        let text = render_text(&app, 100, 30);

        assert!(text.contains("所选 targets：1/2"), "{text}");
        assert!(text.contains("所选 targets：0/2"), "{text}");
    }

    #[test]
    fn without_presets_the_pane_says_so() {
        let mut app = app();
        app.snapshot.presets.clear();

        let text = render_text(&app, 100, 30);

        assert!(text.contains("没有 preset"), "{text}");
    }

    #[test]
    fn a_narrow_pane_keeps_the_coverage_and_drops_the_count() {
        // 70 columns: the pane on the right has 38 inner columns, room for
        // the names and the coverage but not the skill count.
        let text = render_text(&app(), 70, 30);

        assert!(text.contains("Web Dev"), "{text}");
        assert!(text.contains("所选 targets：2/2"), "{text}");
        assert!(!text.contains("2 个 skill"), "{text}");
    }

    #[test]
    fn a_very_narrow_pane_shrinks_the_name_before_the_coverage() {
        let mut app = app();
        app.snapshot.presets[0].name = "Web Development Kit".to_string();

        // 60 columns: 28 inner columns, less than that name and the coverage.
        let text = render_text(&app, 60, 30);

        assert!(text.contains("▸ Web De…"), "{text}");
        assert!(text.contains("所选 targets：2/2"), "{text}");
    }

    #[test]
    fn the_picker_lists_the_same_rows_and_its_keys() {
        let mut app = app();
        app.modal = Some(crate::app::Modal::PresetPicker {
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 24);

        assert!(text.contains("▸ Web Dev"), "{text}");
        assert!(text.contains("所选 targets：2/2"), "{text}");
        assert!(text.contains("Enter / d 部署"), "{text}");
    }

    #[test]
    fn the_picker_leaves_the_status_line_visible() {
        let mut app = app();
        app.modal = Some(crate::app::Modal::PresetPicker {
            view: ScrollView::new(),
        });
        app.status = Some(crate::app::StatusMsg {
            text: "pick a target first".to_string(),
        });

        let text = render_text(&app, 100, 24);

        assert!(text.contains("pick a target first"), "{text}");
    }

    #[test]
    fn the_members_popup_shows_each_skill_with_its_dots() {
        let mut app = app();
        let preset = app.snapshot.presets[0].clone();
        app.modal = Some(crate::app::Modal::PresetMembers {
            preset,
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 30);

        assert!(text.contains("Preset「Web Dev」  2 个 skill"), "{text}");
        assert!(text.contains("brainstorming"), "{text}");
        assert!(text.contains("code-review"), "{text}");
        assert!(
            text.contains("●"),
            "deployed on the selected target: {text}"
        );
        assert!(
            text.contains("↑项目更新"),
            "the sync status mark as in the Skills pane: {text}"
        );
    }

    #[test]
    fn the_members_popup_lists_a_member_the_library_lost_by_id() {
        let mut app = app();
        let preset = app.snapshot.presets[1].clone();
        app.modal = Some(crate::app::Modal::PresetMembers {
            preset,
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 30);

        assert!(text.contains("skill-gone"), "{text}");
        assert!(text.contains("不在库中"), "{text}");
    }
}
