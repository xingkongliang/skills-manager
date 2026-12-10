//! The help popup: the keys that work, grouped by where they work — the
//! panes and the plan preview — and, at the end, what the two modes mean and
//! what the `.agents` directory is. Long lines wrap rather than being cut,
//! and the whole popup scrolls when the terminal is short.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::i18n::{tr, Key};
use crate::ui::{preview, wrap};

/// One group of the help: a heading and the keys that work there.
#[derive(Debug)]
struct Group {
    heading: Key,
    rows: &'static [Key],
}

/// In the order the panes are reached with `Tab`, the preview last.
const GROUPS: &[Group] = &[
    Group {
        heading: Key::HelpGroupAnywhere,
        rows: &[
            Key::HelpRowTab,
            Key::HelpRowMove,
            Key::HelpRowPage,
            Key::HelpRowJump,
            Key::HelpRowSearch,
            Key::HelpRowTags,
            Key::HelpRowPresets,
            Key::HelpRowApply,
            Key::HelpRowClear,
            Key::HelpRowRefresh,
            Key::HelpRowHelp,
            Key::HelpRowQuit,
            Key::HelpRowEsc,
        ],
    },
    Group {
        heading: Key::HelpGroupTargets,
        rows: &[Key::HelpRowSpace, Key::HelpRowOnlyThis],
    },
    Group {
        heading: Key::HelpGroupSkills,
        rows: &[
            Key::HelpRowSpaceSkill,
            Key::HelpRowDetail,
            Key::HelpRowToggleEnabled,
            Key::HelpRowImport,
        ],
    },
    Group {
        heading: Key::HelpGroupPresets,
        rows: &[
            Key::HelpRowPresetDeploy,
            Key::HelpRowPresetUndeploy,
            Key::HelpRowPresetMembers,
        ],
    },
    Group {
        heading: Key::HelpGroupPreview,
        rows: &[
            Key::HelpRowPreviewEnter,
            Key::HelpRowPreviewSkip,
            Key::HelpRowDedupe,
            Key::HelpRowPreviewForce,
            Key::HelpRowPreviewScroll,
        ],
    },
];

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, view: &ScrollView) {
    let body = lines(app, preview::popup_inner_width(area));
    let footer = [
        tr(app.lang, Key::HelpClose),
        tr(app.lang, Key::PreviewScroll),
    ]
    .join("  ");
    preview::draw(
        frame,
        area,
        tr(app.lang, Key::HelpTitle),
        &body,
        &footer,
        view,
    );
}

/// Every line, in display order: the groups with a blank line between them,
/// then the two explanations, each wrapped to the popup.
fn lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (index, group) in GROUPS.iter().enumerate() {
        if index > 0 {
            lines.push(Line::from(""));
        }
        lines.push(heading(tr(app.lang, group.heading)));
        for key in group.rows {
            lines.extend(row(tr(app.lang, *key), width));
        }
    }
    for key in [Key::HelpModes, Key::HelpUniversal] {
        lines.push(Line::from(""));
        lines.extend(row(tr(app.lang, key), width));
    }
    lines
}

fn heading(text: &str) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::default().add_modifier(Modifier::BOLD),
    ))
}

/// One row broken to `width`; what does not fit on the first line continues
/// on the next, indented two columns further than the text starts — which is
/// the indent every line is broken for, so no line runs past the popup.
fn row(text: &str, width: usize) -> Vec<Line<'static>> {
    wrap(text, width.saturating_sub(4))
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            Line::from(if index == 0 {
                format!("  {part}")
            } else {
                format!("    {part}")
            })
        })
        .collect()
}

/// The width of the help's longest first line, for a popup that need not
/// wrap: what [`lines`] would take on a terminal wide enough.
#[cfg(test)]
pub(crate) fn unwrapped_width(app: &App) -> usize {
    use crate::ui::display_width;

    GROUPS
        .iter()
        .flat_map(|group| group.rows.iter())
        .chain([&Key::HelpModes, &Key::HelpUniversal])
        .map(|key| display_width(tr(app.lang, *key)))
        .max()
        .unwrap_or(0)
        + 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::backend::fake;
    use crate::i18n::Lang;
    use crate::ui::display_width;
    use crate::ui::tests::render_text;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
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
    fn the_help_lists_the_keys_by_pane_and_the_two_explanations() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = fake::started(
                fake::FakeBackend::boxed(
                    crate::backend::ModeInfo::Global {
                        home: std::path::PathBuf::from("/home/me"),
                    },
                    fake::snapshot(),
                ),
                lang,
            );
            app.modal = Some(Modal::Help {
                view: ScrollView::new(),
            });
            // Tall enough for everything, wide enough for the longest row.
            let text = render_text(&app, unwrapped_width(&app) as u16 + 4, 70);

            for group in GROUPS {
                assert!(
                    text.contains(tr(lang, group.heading)),
                    "{group:?} in {lang:?}: {text}"
                );
                for key in group.rows {
                    assert!(text.contains(tr(lang, *key)), "{key:?} in {lang:?}: {text}");
                }
            }
            // The two paragraphs wrap even here: they are prose.
            assert!(
                squeezed(&text).contains(&squeezed(tr(lang, Key::HelpModes),)),
                "{text}"
            );
            assert!(
                squeezed(&text).contains(&squeezed(tr(lang, Key::HelpUniversal))),
                "{text}"
            );
            assert!(text.contains(tr(lang, Key::HelpClose)), "{text}");
            assert!(!text.contains('\u{2026}'), "nothing is cut: {text}");
        }
    }

    /// 80×24: every line fits the width, the end is reached by scrolling,
    /// and nothing is cut off there either.
    #[test]
    fn the_help_wraps_and_scrolls_in_a_small_terminal() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = fake::started(
                fake::FakeBackend::boxed(
                    crate::backend::ModeInfo::Global {
                        home: std::path::PathBuf::from("/home/me"),
                    },
                    fake::snapshot(),
                ),
                lang,
            );
            app.modal = Some(Modal::Help {
                view: ScrollView::new(),
            });

            let text = render_text(&app, 80, 24);
            for line in text.lines() {
                assert!(display_width(line) <= 80, "{line:?}");
            }
            assert!(!text.contains(tr(lang, Key::HelpModes)), "{text}");

            // To the end: both explanations, whole.
            app.on_key(key(KeyCode::Char('G')));
            let text = render_text(&app, 80, 24);
            let modes = squeezed(tr(lang, Key::HelpModes));
            assert!(squeezed(&text).contains(&modes), "{lang:?}: {text}");
            assert!(
                squeezed(&text).contains(&squeezed(tr(lang, Key::HelpUniversal))),
                "{lang:?}: {text}"
            );
            assert!(text.contains(tr(lang, Key::HelpClose)), "{text}");
        }
    }
}
