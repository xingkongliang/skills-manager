//! The tag filter popup (`t`): every tag the library's skills carry, and
//! "untagged", several of which may be chosen with `Space`. `Enter` applies
//! the choice to the Skills pane, `Esc` leaves the filter as it was.

use std::collections::BTreeSet;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use crate::app::{App, ScrollView};
use crate::filter::{self, TagChoice};
use crate::i18n::{tr, Key};
use crate::ui::{preview, wrap};

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    chosen: &BTreeSet<TagChoice>,
    cursor: usize,
    view: &ScrollView,
) {
    // Short enough not to cover the status line, where a refusal would show.
    preview::draw_fit(
        frame,
        area,
        tr(app.lang, Key::TagFilterTitle),
        &lines(app, chosen, cursor, preview::popup_inner_width(area)),
        tr(app.lang, Key::TagFilterKeys),
        view,
        area.height.saturating_sub(4),
    );
}

/// The rule the popup applies, then one row per choice:
///
/// ```text
/// 列出带有任一所选标签的 skill；和搜索同时生效。
///   [ ] cli
/// ▸ [x] rust
///   [x] 无标签
/// ```
fn lines(
    app: &App,
    chosen: &BTreeSet<TagChoice>,
    cursor: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = wrap(tr(app.lang, Key::TagFilterAny), width)
        .into_iter()
        .map(|part| {
            Line::from(Span::styled(
                part,
                Style::default().add_modifier(Modifier::DIM),
            ))
        })
        .collect();
    lines.push(Line::from(""));
    for (position, choice) in filter::tag_choices(&app.snapshot).into_iter().enumerate() {
        let at_cursor = position == cursor;
        let marker = if at_cursor { "▸ " } else { "  " };
        let check = if chosen.contains(&choice) {
            "[x] "
        } else {
            "[ ] "
        };
        let style = if at_cursor {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(
            format!("{marker}{check}{}", choice.label(app.lang)),
            style,
        )));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::backend::fake;
    use crate::i18n::Lang;
    use crate::ui::tests::render_text;

    fn app(lang: Lang) -> App {
        let mut app = fake::app(lang);
        app.snapshot.skills[0].tags = vec!["rust".to_string(), "cli".to_string()];
        app.snapshot.skills[1].tags = vec!["rust".to_string()];
        // Both skills are tagged: no "untagged" entry.
        app
    }

    #[test]
    fn the_popup_lists_the_tags_with_the_chosen_ones_marked() {
        for lang in [Lang::Zh, Lang::En] {
            let mut app = app(lang);
            app.modal = Some(Modal::TagFilter {
                chosen: BTreeSet::from([TagChoice::Tag("rust".to_string())]),
                cursor: 1,
                view: ScrollView::new(),
            });

            let text = render_text(&app, 100, 24);

            assert!(text.contains(tr(lang, Key::TagFilterTitle)), "{text}");
            assert!(text.contains(tr(lang, Key::TagFilterAny)), "{text}");
            assert!(text.contains("  [ ] cli"), "{text}");
            assert!(text.contains("▸ [x] rust"), "{text}");
            assert!(!text.contains(tr(lang, Key::Untagged)), "{text}");
            assert!(text.contains(tr(lang, Key::TagFilterKeys)), "{text}");
        }
    }

    /// Untagged is offered only when a library skill has no tag.
    #[test]
    fn the_untagged_entry_is_offered_only_over_an_untagged_skill() {
        let mut app = app(Lang::Zh);
        app.snapshot.skills[0].tags.clear();
        app.modal = Some(Modal::TagFilter {
            chosen: BTreeSet::from([TagChoice::Untagged]),
            cursor: 0,
            view: ScrollView::new(),
        });

        let text = render_text(&app, 100, 24);

        assert!(text.contains("▸ [ ] rust"), "{text}");
        assert!(text.contains("[x] 无标签"), "{text}");
    }
}
