//! The plan preview: what a dry run says would happen, per target, and the
//! keys that decide what to do with it. Nothing here writes anything.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::backend::{BatchPreview, DuplicateWarning, EnableRequest, Note, Preview, Warning};
use crate::i18n::{tr, trf, Key};
use crate::model::SyncModeLabel;
use crate::ui::{centered, display_width, truncate, wrap};

/// Every line of a preview, in display order. Notes are broken to `width`,
/// the inner width of the popup, so a long one is read whole.
fn lines(app: &App, preview: &Preview, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for batch in &preview.batches {
        if !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled(
            batch.target_label.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        )));
        lines.extend(batch_lines(app, batch, width));
    }
    lines
}

/// A note as the popup shows it: one bullet, the rest indented under it.
fn note_lines(note: &str, width: usize) -> Vec<Line<'static>> {
    wrap(note, width.saturating_sub(4))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            Line::from(format!(
                "{}{part}",
                if index == 0 { "  · " } else { "    " }
            ))
        })
        .collect()
}

/// M6: a reader would load the skill from its own directory and from the
/// universal one, both spelled as the Targets pane spells them.
fn duplicate_text(app: &App, warning: &DuplicateWarning) -> String {
    let own = app
        .snapshot
        .target(&warning.own_target_id)
        .map(|target| target.dir_label.clone())
        .unwrap_or_default();
    let skill = app
        .snapshot
        .skills
        .iter()
        .find(|skill| skill.id == warning.skill_id)
        .map(|skill| skill.name.clone())
        .unwrap_or_else(|| warning.skill_id.clone());
    trf(
        app.lang,
        Key::PreviewDuplicate,
        &[
            ("agent", &warning.reader_name),
            ("own", &own),
            ("universal", &universal_label(app)),
            ("skill", &skill),
        ],
    )
}

/// The universal directory as the Targets pane spells it.
fn universal_label(app: &App) -> String {
    app.snapshot
        .targets
        .iter()
        .find(|target| target.is_universal)
        .map(|target| target.dir_label.clone())
        .unwrap_or_else(|| "~/.agents/skills".to_string())
}

fn batch_lines(app: &App, batch: &BatchPreview, width: usize) -> Vec<Line<'static>> {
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
            line.push_str(
                removal
                    .sync_status
                    .as_deref()
                    .unwrap_or(tr(app.lang, Key::PreviewUnknownSync)),
            );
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
        let text = match note {
            Note::Preserved => tr(app.lang, Key::PreviewPreserved),
        };
        lines.extend(note_lines(text, width));
    }
    for warning in &batch.warnings {
        let note = match warning {
            Warning::UniversalLinks => tr(app.lang, Key::PreviewUniversalLinks).to_string(),
            Warning::Duplicate(warning) => duplicate_text(app, warning),
        };
        lines.extend(note_lines(&note, width));
    }
    lines
}

/// The bottom line: what is blocked, and which keys apply.
fn preview_footer(app: &App, preview: &Preview, dedupe: bool) -> String {
    let blocked = preview
        .batches
        .iter()
        .filter(|batch| batch.is_blocked())
        .count();
    let dedupe = dedupe
        && preview
            .batches
            .iter()
            .any(|batch| !batch.duplicates().is_empty());
    if blocked == 0 {
        let mut keys = vec![tr(app.lang, Key::PreviewEnter)];
        if dedupe {
            keys.push(tr(app.lang, Key::PreviewDedupe));
        }
        keys.extend([
            tr(app.lang, Key::PreviewEsc),
            tr(app.lang, Key::PreviewScroll),
        ]);
        return keys.join("  ");
    }
    let dedupe = dedupe
        .then(|| format!("  {}", tr(app.lang, Key::PreviewDedupe)))
        .unwrap_or_default();
    format!(
        "{blocked} {}  {}  {}{dedupe}  {}",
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
    dedupe: bool,
    view: &ScrollView,
) {
    let body = with_heading(heading, lines(app, preview, popup_inner_width(area)));
    let footer = preview_footer(app, preview, dedupe);
    draw(
        frame,
        area,
        tr(app.lang, Key::PreviewTitle),
        &body,
        &footer,
        view,
    );
}

/// The columns a line of the popup has to itself.
pub(crate) fn popup_inner_width(area: Rect) -> usize {
    (area.width.saturating_sub(4).max(40) - 2) as usize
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
            let status = removal
                .sync_status
                .as_deref()
                .unwrap_or(tr(app.lang, Key::PreviewUnknownSync));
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

/// "Disable alpha (.claude/skills)? y/N": the directory is spelled as the
/// Targets pane spells it.
pub fn render_confirm_toggle(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    request: &EnableRequest,
    skill_name: &str,
) {
    let target = app
        .snapshot
        .target(&request.target_id)
        .map(|target| target.dir_label.as_str())
        .unwrap_or_else(|| request.target_id.as_str());
    let key = if request.enable {
        Key::ConfirmEnable
    } else {
        Key::ConfirmDisable
    };
    let body = trf(app.lang, key, &[("name", skill_name), ("target", target)]);
    render_notice(frame, area, tr(app.lang, Key::ConfirmToggleTitle), &body);
}

/// "Changes are pending — quit anyway?" with the counts.
pub fn render_confirm_quit(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let (adds, removes) = app.changeset.counts();
    let body = format!("{}  +{adds}  −{removes}", tr(app.lang, Key::ConfirmQuit));
    render_notice(frame, area, tr(app.lang, Key::ConfirmQuitTitle), &body);
}

/// A scrolling popup with a title, a body and a footer hint, nearly the whole
/// screen: a plan, or the help, can be long.
pub fn draw(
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
    use crate::backend::{Batch, BatchPreview, DuplicateWarning, PlannedRemoval, Warning};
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

    // ── M6: warnings ─────────────────────────────────────────────────────────

    /// The fake app with `~/.agents/skills` as the universal row (its first
    /// target) and Codex's own directory as the second.
    fn global_app(lang: Lang) -> App {
        let mut snapshot = crate::backend::fake::snapshot();
        let universal = &mut snapshot.targets[0];
        universal.is_universal = true;
        universal.dir_label = "~/.agents/skills".to_string();
        universal.member_names = vec!["Cline".to_string(), "Warp".to_string()];
        let codex = &mut snapshot.targets[1];
        codex.id = "codex".to_string();
        codex.dir_label = "~/.codex/skills".to_string();
        snapshot.skills[0]
            .cells
            .insert("codex".to_string(), crate::model::Cell::Absent);
        crate::backend::fake::counted_in_mode(
            &crate::backend::ModeInfo::Global {
                home: PathBuf::from("/home/me"),
            },
            lang,
            snapshot,
        )
        .0
    }

    fn duplicate() -> Warning {
        Warning::Duplicate(DuplicateWarning {
            skill_id: "skill-brainstorming".to_string(),
            reader_key: "codex".to_string(),
            reader_name: "Codex".to_string(),
            own_target_id: "codex".to_string(),
        })
    }

    #[test]
    fn a_duplicate_is_worded_in_the_interface_language_and_offers_d() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = global_app(lang);
            app.modal = Some(crate::app::Modal::Preview {
                preview: Preview {
                    batches: vec![BatchPreview {
                        target_id: "claude_code".to_string(),
                        warnings: vec![duplicate()],
                        ..BatchPreview::default()
                    }],
                },
                pending: crate::app::Pending::Changeset(vec![batch("claude_code")]),
                view: ScrollView::new(),
            });

            let text = render_text(&app, 100, 30);

            let (warning, key) = match lang {
                Lang::Zh => (
                    "· Codex 会同时从 ~/.codex/skills 和 ~/.agents/skills 加载 brainstorming。",
                    "D 去掉重复副本",
                ),
                Lang::En => (
                    "· Codex will load brainstorming from both ~/.codex/skills and ~/.agents/skills.",
                    "D drop duplicate copies",
                ),
            };
            assert!(text.contains(warning), "{text}");
            assert!(text.contains(key), "{text}");
        }
    }

    /// The same warning over a preset: shown, with no `D` to act on it.
    #[test]
    fn a_preset_preview_shows_a_duplicate_without_offering_d() {
        let mut app = global_app(Lang::Zh);
        app.modal = Some(crate::app::Modal::Preview {
            preview: Preview {
                batches: vec![BatchPreview {
                    target_id: "claude_code".to_string(),
                    warnings: vec![duplicate()],
                    ..BatchPreview::default()
                }],
            },
            pending: crate::app::Pending::Preset(crate::backend::PresetRequest {
                preset_id: "p1".to_string(),
                deploy: true,
                targets: vec!["claude_code".to_string()],
            }),
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 30);

        assert!(
            text.contains(
                "Codex 会同时从 ~/.codex/skills 和 ~/.agents/skills 加载 brainstorming。"
            ),
            "{text}"
        );
        assert!(!text.contains("D 去掉"), "{text}");
        assert!(text.contains("Enter 执行"), "{text}");
    }

    /// The Antigravity note is long: in an 80-column terminal every line of
    /// it still fits, and its end is on screen rather than cut off.
    #[test]
    fn a_long_warning_is_wrapped_and_shown_whole() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = global_app(lang);
            app.modal = Some(crate::app::Modal::Preview {
                preview: Preview {
                    batches: vec![BatchPreview {
                        target_id: "claude_code".to_string(),
                        creates: vec![(
                            "brainstorming".to_string(),
                            PathBuf::from("/repo/.agents/skills/brainstorming"),
                        )],
                        warnings: vec![Warning::UniversalLinks],
                        ..BatchPreview::default()
                    }],
                },
                pending: crate::app::Pending::Changeset(vec![batch("claude_code")]),
                view: ScrollView::new(),
            });

            let text = render_text(&app, 80, 30);

            let (start, end) = match lang {
                Lang::Zh => (
                    "· Antigravity 不加载指向工作区外的链接（#653）。",
                    "自动改为复制）。",
                ),
                Lang::En => (
                    "· Antigravity does not load links that point outside the workspace",
                    "(they will then be copied).",
                ),
            };
            assert!(text.contains(start), "{text}");
            assert!(
                text.contains(end),
                "the end of the note, not cut off: {text}"
            );
            for line in text.lines() {
                assert!(
                    crate::ui::display_width(line) <= 80,
                    "{}",
                    crate::ui::display_width(line)
                );
            }
        }
    }
}
