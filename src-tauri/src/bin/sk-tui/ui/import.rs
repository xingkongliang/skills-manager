//! The import preview (`i` on a skill that only exists in the workspace):
//! what importing it would do to the library — a new skill, nothing, or an
//! overwritten copy — and the keys that decide.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::backend::{ImportAction, ImportPlan, ImportRequest};
use crate::i18n::{tr, trf, Key};
use crate::ui::{preview, wrap};

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    request: &ImportRequest,
    plan: &ImportPlan,
    view: &ScrollView,
) {
    let width = preview::popup_inner_width(area);
    let target = app
        .snapshot
        .target(&request.target_id)
        .map(|target| target.dir_label.as_str())
        .unwrap_or_else(|| request.target_id.as_str());
    let mut body = vec![Line::from(Span::styled(
        trf(
            app.lang,
            Key::ImportHeading,
            &[("name", &plan.name), ("target", target)],
        ),
        Style::default().add_modifier(Modifier::BOLD),
    ))];
    body.push(Line::from(""));
    let action = match plan.action {
        ImportAction::Create => tr(app.lang, Key::ImportCreate).to_string(),
        ImportAction::Unchanged => tr(app.lang, Key::ImportUnchanged).to_string(),
        ImportAction::Overwrite => trf(
            app.lang,
            Key::ImportOverwrite,
            &[("path", plan.central_path.as_deref().unwrap_or(""))],
        ),
    };
    body.extend(note(&action, width, plan.needs_force()));
    if let Some(refusal) = &plan.refusal {
        // The library's own words, shown as they are.
        body.extend(note(refusal, width, true));
    }
    preview::draw_fit(
        frame,
        area,
        tr(app.lang, Key::ImportTitle),
        &body,
        tr(app.lang, Key::ImportKeys),
        view,
        area.height.saturating_sub(4),
    );
}

/// A note as the popup shows it: one bullet, wrapped, the rest indented;
/// bold when it is what `F` is about.
fn note(text: &str, width: usize, warn: bool) -> Vec<Line<'static>> {
    let style = if warn {
        Style::default().add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    wrap(text, width.saturating_sub(4))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            Line::from(Span::styled(
                format!("{}{part}", if index == 0 { "  · " } else { "    " }),
                style,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::backend::fake;
    use crate::i18n::Lang;
    use crate::ui::tests::render_text;

    fn modal(action: ImportAction) -> Modal {
        Modal::ImportPreview {
            request: ImportRequest {
                target_id: "claude_code".to_string(),
                relative_path: "my-local-skill".to_string(),
            },
            plan: ImportPlan {
                action,
                name: "my-local-skill".to_string(),
                central_path: Some("/library/my-local-skill".to_string()),
                refusal: (action == ImportAction::Overwrite).then(|| {
                    "Refusing to overwrite the library copy of \"my-local-skill\"".to_string()
                }),
            },
            view: ScrollView::new(),
        }
    }

    fn squeezed(text: &str) -> String {
        text.chars()
            .filter(|ch| !"│─┌┐└┘├┤".contains(*ch))
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_new_skill_is_imported_with_enter_and_says_so() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = fake::app(lang);
            app.modal = Some(modal(ImportAction::Create));

            let text = render_text(&app, 100, 30);
            let text = squeezed(&text);

            assert!(text.contains(tr(lang, Key::ImportTitle)), "{text}");
            assert!(
                text.contains(&squeezed(&trf(
                    lang,
                    Key::ImportHeading,
                    &[("name", "my-local-skill"), ("target", ".claude/skills")]
                ))),
                "{text}"
            );
            assert!(
                text.contains(&squeezed(tr(lang, Key::ImportCreate))),
                "{text}"
            );
            assert!(
                text.contains(&squeezed(tr(lang, Key::ImportKeys))),
                "{text}"
            );
            // The library's refusal is not shown: there is nothing to override.
            assert!(!text.contains("Refusing"), "{text}");
        }
    }

    #[test]
    fn an_overwrite_shows_the_library_copy_and_the_refusal_it_takes_f_to_override() {
        let mut app = fake::app(Lang::En);
        app.modal = Some(modal(ImportAction::Overwrite));

        let text = render_text(&app, 100, 30);
        let text = squeezed(&text);

        assert!(
            text.contains(&squeezed(&trf(
                Lang::En,
                Key::ImportOverwrite,
                &[("path", "/library/my-local-skill")]
            ))),
            "{text}"
        );
        assert!(
            text.contains("Refusing to overwrite the library copy of \"my-local-skill\""),
            "{text}"
        );
        assert!(text.contains("F overwrite and import"), "{text}");
        assert!(
            text.contains(&squeezed(tr(Lang::En, Key::ImportKeys))),
            "{text}"
        );
    }

    /// 80×24: a long path wraps, and nothing runs past the edge.
    #[test]
    fn the_preview_fits_a_small_terminal() {
        let mut app = fake::app(Lang::En);
        let long = format!("/library/{}", "very-long-skill-name-".repeat(6));
        app.modal = Some(Modal::ImportPreview {
            request: ImportRequest {
                target_id: "claude_code".to_string(),
                relative_path: "x".to_string(),
            },
            plan: ImportPlan {
                action: ImportAction::Overwrite,
                name: "x".to_string(),
                central_path: Some(long),
                refusal: Some(
                    "Refusing to overwrite the library copy of \"x\": its content differs from \
                     the project copy"
                        .to_string(),
                ),
            },
            view: ScrollView::new(),
        });

        let text = render_text(&app, 80, 24);

        for line in text.lines() {
            assert!(crate::ui::display_width(line) <= 80, "{line:?}");
        }
        assert!(text.contains("Esc back"), "{text}");
    }
}
