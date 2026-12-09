//! The plan preview: what a dry run says would happen, per target, and the
//! keys that decide what to do with it. Nothing here writes anything.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::backend::{BatchPreview, Preview};
use crate::i18n::{tr, Key};
use crate::model::SyncModeLabel;
use crate::ui::{centered, display_width, truncate};

/// Every line of a preview, in display order.
fn lines(app: &App, preview: &Preview) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for batch in &preview.batches {
        if !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled(
            batch.target_label.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        )));
        lines.extend(batch_lines(app, batch));
    }
    lines
}

fn batch_lines(app: &App, batch: &BatchPreview) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mode = match batch.write_mode {
        SyncModeLabel::Symlink => "[link]",
        SyncModeLabel::Copy => "[copy]",
    };
    for (skill, path) in &batch.creates {
        lines.push(Line::from(format!(
            "  + {skill}  → {}  {mode}",
            path.display()
        )));
    }
    for skill in &batch.already {
        lines.push(Line::from(format!(
            "  = {skill}  {}",
            tr(app.lang, Key::PreviewAlready)
        )));
    }
    for removal in &batch.removes {
        let mut line = format!("  − {}  {}", removal.skill, removal.path.display());
        if !removal.safe {
            line.push_str("  ⚠ ");
            line.push_str(removal.sync_status.as_deref().unwrap_or("unsynced"));
        }
        lines.push(Line::from(line));
    }
    for skill in &batch.not_deployed {
        lines.push(Line::from(format!(
            "  · {skill}  ({})",
            tr(app.lang, Key::PreviewNotDeployed)
        )));
    }
    for (path, reason) in &batch.conflicts {
        lines.push(Line::from(Span::styled(
            format!(
                "  ✗ {}  {}：{reason}",
                path.display(),
                tr(app.lang, Key::PreviewConflict)
            ),
            Style::default().add_modifier(Modifier::BOLD),
        )));
    }
    if let Some(error) = &batch.error {
        lines.push(Line::from(Span::styled(
            format!("  ! {error}"),
            Style::default().add_modifier(Modifier::BOLD),
        )));
    }
    for note in &batch.notes {
        lines.push(Line::from(format!("  · {note}")));
    }
    lines
}

/// The bottom line: what is blocked, and which keys apply.
fn preview_footer(app: &App, preview: &Preview) -> String {
    let blocked = preview
        .batches
        .iter()
        .filter(|batch| batch.is_blocked())
        .count();
    if blocked == 0 {
        return [
            tr(app.lang, Key::PreviewEnter),
            tr(app.lang, Key::PreviewEsc),
            tr(app.lang, Key::PreviewScroll),
        ]
        .join("  ");
    }
    format!(
        "{blocked} {}  {}  {}  {}",
        tr(app.lang, Key::PreviewBlocked),
        tr(app.lang, Key::PreviewSkipBlocked),
        tr(app.lang, Key::PreviewEsc),
        tr(app.lang, Key::PreviewScroll)
    )
}

/// `body`, with the heading a preset preview starts with: what the plan is
/// about, since its title stays the one the changeset uses.
fn with_heading(heading: Option<&str>, body: Vec<Line<'static>>) -> Vec<Line<'static>> {
    match heading {
        Some(heading) => {
            let mut lines = vec![
                Line::from(Span::styled(
                    heading.to_string(),
                    Style::default().add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
            ];
            lines.extend(body);
            lines
        }
        None => body,
    }
}

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    preview: &Preview,
    heading: Option<&str>,
    view: &ScrollView,
) {
    let body = with_heading(heading, lines(app, preview));
    let footer = preview_footer(app, preview);
    draw(
        frame,
        area,
        tr(app.lang, Key::PreviewTitle),
        &body,
        &footer,
        view,
    );
}

/// The second confirmation: the copies whose removal could lose content.
/// `skip_targets` is for a preset, where `s` leaves out the whole target
/// instead of single skills: the preset is deployed and undone as one.
pub fn render_force(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    preview: &Preview,
    targets: &[String],
    skip_targets: bool,
    view: &ScrollView,
) {
    let mut body: Vec<Line<'static>> = vec![Line::from(Span::styled(
        tr(app.lang, Key::ForceWarning).to_string(),
        Style::default().add_modifier(Modifier::BOLD),
    ))];
    for batch in preview
        .batches
        .iter()
        .filter(|batch| targets.contains(&batch.target_id) && !batch.unsafe_removals().is_empty())
    {
        body.push(Line::from(""));
        body.push(Line::from(batch.target_label.clone()));
        for removal in batch.unsafe_removals() {
            let status = removal.sync_status.as_deref().unwrap_or("unsynced");
            body.push(Line::from(format!(
                "  − {}  {}  ⚠ {status}",
                removal.skill,
                removal.path.display()
            )));
        }
    }
    let footer = [
        tr(app.lang, Key::ForceDelete),
        if skip_targets {
            tr(app.lang, Key::ForceSkipTargets)
        } else {
            tr(app.lang, Key::ForceSkip)
        },
        tr(app.lang, Key::ForceCancel),
    ]
    .join("  ");
    draw(
        frame,
        area,
        tr(app.lang, Key::ForceTitle),
        &body,
        &footer,
        view,
    );
}

/// The result of an execution: what completed, what failed, what was kept.
pub fn render_result(frame: &mut Frame<'_>, area: Rect, app: &App, body: &[String]) {
    let title = tr(app.lang, Key::ResultTitle);
    let close = tr(app.lang, Key::ResultClose);
    let width = body
        .iter()
        .map(|line| display_width(line))
        .max()
        .unwrap_or(0)
        .max(display_width(title))
        .max(display_width(close)) as u16
        + 4;
    let height = body.len() as u16 + 4;
    let popup = centered(area, width, height);
    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(title.to_string());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.is_empty() {
        return;
    }
    let mut lines: Vec<Line> = body.iter().map(|line| Line::from(line.clone())).collect();
    lines.push(Line::from(""));
    lines.push(Line::from(close));
    frame.render_widget(Paragraph::new(lines), inner);
}

/// A message with no keys of its own: shown while a job blocks the loop.
pub fn render_notice(frame: &mut Frame<'_>, area: Rect, title: &str, body: &str) {
    let width = display_width(body).max(display_width(title)) as u16 + 4;
    let popup = centered(area, width, 3);
    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(title.to_string());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.is_empty() {
        return;
    }
    frame.render_widget(Paragraph::new(body.to_string()), inner);
}

/// "Changes are pending — quit anyway?" with the counts.
pub fn render_confirm_quit(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let (adds, removes) = app.changeset.counts();
    let body = format!("{}  +{adds}  −{removes}", tr(app.lang, Key::ConfirmQuit));
    render_notice(frame, area, tr(app.lang, Key::ConfirmQuitTitle), &body);
}

/// A scrolling popup with a title, a body and a footer hint, nearly the whole
/// screen: a plan can be long.
fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    body: &[Line<'static>],
    footer: &str,
    view: &ScrollView,
) {
    draw_popup(
        frame,
        area,
        title,
        body,
        footer,
        view,
        area.height.saturating_sub(2).max(8),
    );
}

/// The same popup, only as tall as its body: for short lists that should not
/// cover the status line. Never taller than `max_height`.
pub fn draw_fit(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    body: &[Line<'static>],
    footer: &str,
    view: &ScrollView,
    max_height: u16,
) {
    draw_popup(
        frame,
        area,
        title,
        body,
        footer,
        view,
        (body.len() as u16 + 4).clamp(3, max_height.max(3)),
    );
}

fn draw_popup(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    body: &[Line<'static>],
    footer: &str,
    view: &ScrollView,
    height: u16,
) {
    let popup = centered(area, area.width.saturating_sub(4).max(40), height);
    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(title.to_string());
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.is_empty() {
        return;
    }

    let [list_area, footer_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(2)]).areas(inner);

    let visible = list_area.height as usize;
    view.page.set(visible.max(1));
    let start = view.line.get().min(body.len().saturating_sub(visible));
    view.line.set(start);

    let shown: Vec<Line<'static>> = body.iter().skip(start).take(visible).cloned().collect();
    frame.render_widget(Paragraph::new(shown), list_area);

    let separator = Block::new().borders(Borders::TOP);
    let footer_inner = separator.inner(footer_area);
    frame.render_widget(separator, footer_area);
    frame.render_widget(
        Paragraph::new(truncate(footer, inner.width as usize)),
        footer_inner,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Batch, BatchPreview, PlannedRemoval};
    use crate::i18n::Lang;
    use crate::ui::tests::render_text;
    use std::path::PathBuf;

    fn app() -> App {
        crate::backend::fake::app(Lang::Zh)
    }

    fn batch(id: &str) -> Batch {
        Batch {
            target_id: id.to_string(),
            deploy_keys: vec![id.to_string()],
            member_keys: vec![id.to_string()],
            add: vec!["demo".to_string()],
            remove: Vec::new(),
        }
    }

    #[test]
    fn a_preview_shows_creates_already_and_removes() {
        let mut app = app();
        app.modal = Some(crate::app::Modal::Preview {
            preview: Preview {
                batches: vec![BatchPreview {
                    target_id: "claude_code".to_string(),
                    target_label: ".claude/skills  (Claude Code)".to_string(),
                    creates: vec![(
                        "brainstorming".to_string(),
                        PathBuf::from("/repo/.claude/skills/brainstorming"),
                    )],
                    already: vec!["code-review".to_string()],
                    removes: vec![PlannedRemoval {
                        skill_id: "old".to_string(),
                        skill: "old-skill".to_string(),
                        path: PathBuf::from("/repo/.claude/skills/old-skill"),
                        sync_status: Some("project_newer".to_string()),
                        safe: false,
                    }],
                    ..BatchPreview::default()
                }],
            },
            pending: crate::app::Pending::Changeset(vec![batch("claude_code")]),
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 30);

        assert!(text.contains("计划预览"), "{text}");
        assert!(text.contains("+ brainstorming"), "{text}");
        assert!(text.contains("= code-review"), "{text}");
        assert!(text.contains("− old-skill"), "{text}");
        assert!(text.contains("project_newer"), "{text}");
    }

    #[test]
    fn a_blocked_preview_says_so_and_offers_skipping() {
        let mut app = app();
        app.modal = Some(crate::app::Modal::Preview {
            preview: Preview {
                batches: vec![BatchPreview {
                    target_id: "claude_code".to_string(),
                    target_label: ".claude/skills".to_string(),
                    conflicts: vec![(
                        PathBuf::from("/repo/.claude/skills/pdf-tools"),
                        "exists and is not this library skill".to_string(),
                    )],
                    ..BatchPreview::default()
                }],
            },
            pending: crate::app::Pending::Changeset(vec![batch("claude_code")]),
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 30);

        assert!(text.contains("✗"), "{text}");
        assert!(text.contains("无法执行"), "{text}");
        assert!(text.contains("s 跳过"), "{text}");
    }
}
