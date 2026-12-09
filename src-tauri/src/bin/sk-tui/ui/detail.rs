//! The skill details popup (`Enter` in the Skills pane): what the library
//! knows about the skill, how its copy stands on every target — not only the
//! selected ones — and the head of its `SKILL.md`. Read-only.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::backend::target_label;
use crate::changeset::Op;
use crate::i18n::{tr, trf, Key, Lang};
use crate::model::{
    target_display_order, Cell, DeployedCell, LinkKind, SkillRow, Snapshot, TargetRow,
};
use crate::ui::{display_width, preview, truncate, wrap};

/// How much of a target's label the status column waits for; a longer one
/// is cut, so the status itself stays on the line.
const LABEL_COLUMN: usize = 40;

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    skill: &SkillRow,
    doc: &[String],
    doc_error: Option<&str>,
    view: &ScrollView,
) {
    let body = lines(
        app,
        &app.snapshot,
        skill,
        doc,
        doc_error,
        preview::popup_inner_width(area),
    );
    let footer = [
        tr(app.lang, Key::ResultClose),
        tr(app.lang, Key::PreviewScroll),
    ]
    .join("  ");
    preview::draw(
        frame,
        area,
        tr(app.lang, Key::DetailTitle),
        &body,
        &footer,
        view,
    );
}

/// Every line, in display order: the skill, its copies, its document.
fn lines(
    app: &App,
    snapshot: &Snapshot,
    skill: &SkillRow,
    doc: &[String],
    doc_error: Option<&str>,
    width: usize,
) -> Vec<Line<'static>> {
    let lang = app.lang;
    let mut lines = vec![Line::from(Span::styled(
        skill.name.clone(),
        Style::default().add_modifier(Modifier::BOLD),
    ))];
    let description = skill
        .description
        .as_deref()
        .unwrap_or(tr(lang, Key::DetailNone));
    lines.extend(field(lang, Key::DetailDescription, description, width));
    let tags = if skill.tags.is_empty() {
        tr(lang, Key::DetailNone).to_string()
    } else {
        skill.tags.join(", ")
    };
    lines.extend(field(lang, Key::DetailTags, &tags, width));
    let source = match &skill.source_ref {
        Some(reference) => format!("{}  {reference}", skill.source_type),
        None if skill.source_type.is_empty() => tr(lang, Key::DetailNone).to_string(),
        None => skill.source_type.clone(),
    };
    lines.extend(field(lang, Key::DetailSource, &source, width));
    // As it is, not relative to `~`: it is a path to copy, not a label.
    let path = skill.central_path.display().to_string();
    lines.extend(field(lang, Key::DetailLibraryPath, &path, width));

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(lang, Key::DetailTargets).to_string(),
        Style::default().add_modifier(Modifier::BOLD),
    )));
    let order = target_display_order(&snapshot.targets);
    let targets: Vec<&TargetRow> = order
        .iter()
        .filter_map(|index| snapshot.targets.get(*index))
        .collect();
    // The labels line up to a column, so the statuses do too.
    let column = targets
        .iter()
        .map(|target| display_width(&target_label(target)))
        .max()
        .unwrap_or(0)
        .min(LABEL_COLUMN);
    for target in targets {
        let cell = skill.cells.get(&target.id).and_then(Cell::deployed);
        let pending = app.changeset.pending(&target.id, &skill.id);
        lines.push(Line::from(target_line(
            app,
            &target_label(target),
            column,
            cell,
            pending,
        )));
    }

    lines.push(Line::from(""));
    match doc_error {
        // Shown as it is: the path and the OS's words say what went wrong.
        Some(error) => lines.extend(field(
            lang,
            Key::DetailDocMissing,
            &wrap(error, width.saturating_sub(20)).join(" "),
            width,
        )),
        None => {
            lines.push(Line::from(Span::styled(
                trf(lang, Key::DetailDoc, &[("n", &doc.len().to_string())]),
                Style::default().add_modifier(Modifier::BOLD),
            )));
            lines.extend(doc.iter().map(|line| Line::from(line.clone())));
        }
    }
    lines
}

/// `标签: rust, cli`, the value wrapped to the popup with its continuation
/// indented under it.
fn field(lang: Lang, key: Key, value: &str, width: usize) -> Vec<Line<'static>> {
    let label = tr(lang, key);
    let indent = display_width(label) + 2;
    wrap(value, width.saturating_sub(indent))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            if index == 0 {
                Line::from(format!("{label}: {part}"))
            } else {
                Line::from(format!("{}{part}", " ".repeat(indent)))
            }
        })
        .collect()
}

/// One target: its dot (as the Skills pane draws it), its label, and what
/// the copy there is — deployed or not, in sync or not, a link or a copy, in
/// a disabled slot or not — and the change pending for it, if any. The dot
/// stays what the snapshot says: the pending change is spelled out after it.
fn target_line(
    app: &App,
    label: &str,
    column: usize,
    cell: Option<&DeployedCell>,
    pending: Option<Op>,
) -> String {
    let lang = app.lang;
    let dot = match cell {
        Some(cell) if !cell.enabled => '◌',
        Some(_) => '●',
        None => '○',
    };
    let label = truncate(label, column);
    let mut parts = Vec::new();
    if let Some(pending) = pending {
        // `待执行 −`: what `a` would do to this copy.
        parts.push(format!(
            "{} {}",
            tr(lang, Key::PendingLabel),
            match pending {
                Op::Add => '+',
                Op::Remove => '−',
            }
        ));
    }
    match cell {
        Some(cell) => {
            parts.push(tr(lang, Key::DetailDeployed).to_string());
            parts.push(sync_status(lang, cell));
            parts.push(link_kind(lang, cell.link));
            if !cell.enabled {
                parts.push(tr(lang, Key::DetailDisabledSlot).to_string());
            }
        }
        None if pending.is_none() => parts.push(tr(lang, Key::DetailNotDeployed).to_string()),
        None => {}
    }
    format!(
        "  {dot} {label}{}  {}",
        " ".repeat(column.saturating_sub(display_width(&label))),
        parts.join("  ")
    )
}

fn sync_status(lang: Lang, cell: &DeployedCell) -> String {
    match cell.sync_status.as_deref() {
        None | Some("in_sync") => tr(lang, Key::DetailInSync).to_string(),
        Some("project_newer") => tr(lang, Key::StatusProjectNewer).to_string(),
        Some("center_newer") => tr(lang, Key::StatusCenterNewer).to_string(),
        Some("diverged") => tr(lang, Key::StatusDiverged).to_string(),
        // A status this build does not name: shown as it is.
        Some(other) => other.to_string(),
    }
}

fn link_kind(lang: Lang, link: LinkKind) -> String {
    match link {
        LinkKind::Link => tr(lang, Key::DetailLink),
        LinkKind::Copy => tr(lang, Key::DetailCopy),
        LinkKind::ForeignLink => tr(lang, Key::DetailForeignLink),
        LinkKind::Unknown => tr(lang, Key::DetailUnknownLink),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::backend::fake;
    use crate::changeset::Changeset;
    use crate::i18n::Lang;
    use crate::model::{DeployedCell, LinkKind};
    use crate::ui::tests::render_text;
    use std::path::PathBuf;

    /// The fake snapshot's two skills, plus one in a disabled slot on the
    /// usable target.
    fn skill() -> SkillRow {
        let mut skill = fake::snapshot().skills[0].clone();
        skill.description = Some("Brainstorm before you write".to_string());
        skill.tags = vec!["rust".to_string(), "cli".to_string()];
        skill.source_ref = Some("https://example.com/skills".to_string());
        skill
    }

    fn detail_modal(doc: &[&str]) -> Modal {
        Modal::SkillDetail {
            skill: skill(),
            doc: doc.iter().map(|line| line.to_string()).collect(),
            doc_error: None,
            view: ScrollView::new(),
        }
    }

    /// `text` with its runs of blanks squeezed, so an assertion does not
    /// depend on how a line was wrapped or padded.
    /// `text` with its runs of blanks squeezed and the frame's box drawing
    /// left out, so an assertion depends on neither how a paragraph was
    /// wrapped nor what the window behind the popup shows at its edges.
    fn squeezed(text: &str) -> String {
        text.chars()
            .filter(|ch| !"│─┌┐└┘├┤".contains(*ch))
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn the_details_show_the_skill_its_library_path_and_every_target() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = fake::app(lang);
            app.modal = Some(detail_modal(&["# brainstorming", "", "Use it."]));

            let text = render_text(&app, 110, 30);

            assert!(text.contains("brainstorming"), "{text}");
            assert!(text.contains("Brainstorm before you write"), "{text}");
            assert!(text.contains("rust, cli"), "{text}");
            assert!(text.contains("local  https://example.com/skills"), "{text}");
            assert!(
                text.contains("/library/brainstorming"),
                "the library path: {text}"
            );
            assert!(text.contains(tr(lang, Key::DetailTargets)), "{text}");
            // brainstorming is on `.claude/skills`, in sync, as a link.
            assert!(
                squeezed(&text).contains(&squeezed(&format!(
                    "● .claude/skills (Agent claude_code) {} {} {}",
                    tr(lang, Key::DetailDeployed),
                    tr(lang, Key::DetailInSync),
                    tr(lang, Key::DetailLink)
                ))),
                "{lang:?}: {text}"
            );
            // And not on `.kiro/skills`.
            assert!(
                squeezed(&text).contains(&squeezed(&format!(
                    "○ .kiro/skills (Agent kiro) {}",
                    tr(lang, Key::DetailNotDeployed)
                ))),
                "{lang:?}: {text}"
            );
            // The document, with its heading.
            assert!(text.contains("# brainstorming"), "{text}");
            assert!(text.contains("Use it."), "{text}");
            assert!(text.contains("3"), "the number of lines shown: {text}");
        }
    }

    /// A copy in a disabled slot, out of sync, written as a copy, and one
    /// with a pending change: each says so.
    #[test]
    fn a_target_line_tells_a_disabled_out_of_sync_copy_and_a_pending_change_apart() {
        let mut app = fake::app(Lang::Zh);
        let mut skill = skill();
        let disabled = DeployedCell {
            path: PathBuf::from("/repo/.kiro/skills/brainstorming"),
            relative_path: Some("brainstorming".to_string()),
            sync_status: Some("diverged".to_string()),
            enabled: false,
            link: LinkKind::Copy,
        };
        skill
            .cells
            .insert("kiro".to_string(), Cell::Deployed(disabled));
        let mut changeset = Changeset::default();
        changeset.set_off(&skill, "claude_code");
        assert_eq!(
            changeset.pending("claude_code", &skill.id),
            Some(Op::Remove)
        );
        app.changeset = changeset;
        app.modal = Some(Modal::SkillDetail {
            skill,
            doc: Vec::new(),
            doc_error: None,
            view: ScrollView::new(),
        });

        let text = render_text(&app, 110, 30);
        let text = squeezed(&text);

        assert!(
            text.contains("● .claude/skills (Agent claude_code) 待执行 − 已部署 同步 link"),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "◌ .kiro/skills (Agent kiro) 已部署 {} copy 禁用槽",
                tr(Lang::Zh, Key::StatusDiverged)
            )),
            "{text}"
        );
    }

    #[test]
    fn an_unreadable_document_says_so_instead_of_showing_one() {
        let mut app = fake::app(Lang::Zh);
        app.modal = Some(Modal::SkillDetail {
            skill: skill(),
            doc: Vec::new(),
            doc_error: Some("/library/brainstorming/SKILL.md: No such file".to_string()),
            view: ScrollView::new(),
        });

        let text = render_text(&app, 110, 30);

        assert!(text.contains(tr(Lang::Zh, Key::DetailDocMissing)), "{text}");
        assert!(text.contains("/library/brainstorming/SKILL.md"), "{text}");
        assert!(!text.contains("SKILL.md 前"), "{text}");
    }

    /// 80×24: a long description and long paths wrap; the end is reached by
    /// scrolling and nothing is cut off there.
    #[test]
    fn the_details_wrap_and_scroll_in_a_small_terminal() {
        let mut app = fake::app(Lang::En);
        let mut skill = skill();
        skill.description = Some(
            "A description that goes on for quite a while, long enough to wrap in an \
             eighty-column terminal, and then some more words to be sure of it."
                .to_string(),
        );
        let doc: Vec<String> = (1..=60)
            .map(|n| format!("line {n} of the document"))
            .collect();
        app.modal = Some(Modal::SkillDetail {
            skill,
            doc,
            doc_error: None,
            view: ScrollView::new(),
        });

        let text = render_text(&app, 80, 24);
        for line in text.lines() {
            assert!(display_width(line) <= 80, "{line:?}");
        }
        assert!(
            squeezed(&text).contains("A description that goes on for quite a while, long"),
            "{text}"
        );
        assert!(!text.contains("line 40"), "{text}");

        app.on_key(ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Char('G'),
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
        let text = render_text(&app, 80, 24);

        // The end of the document is on screen, whole.
        assert!(text.contains("line 60 of the document"), "{text}");
        assert!(!text.contains("line 42 of the document"), "{text}");
        assert!(text.contains(tr(Lang::En, Key::ResultClose)), "{text}");
        app.on_key(ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Esc,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.modal.is_none());
    }
}
