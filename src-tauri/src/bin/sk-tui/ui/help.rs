//! The help modal: the keys that work so far, grouped the way the panes are.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;

use crate::app::App;
use crate::i18n::{tr, Key};
use crate::ui::{centered, display_width};

const ROWS: &[Key] = &[
    Key::HelpRowTab,
    Key::HelpRowMove,
    Key::HelpRowPage,
    Key::HelpRowJump,
    Key::HelpRowSpace,
    Key::HelpRowOnlyThis,
    Key::HelpRowSpaceSkill,
    Key::HelpRowApply,
    Key::HelpRowClear,
    Key::HelpRowPresets,
    Key::HelpRowPresetDeploy,
    Key::HelpRowPresetUndeploy,
    Key::HelpRowPresetMembers,
    Key::HelpRowDedupe,
    Key::HelpRowRefresh,
    Key::HelpRowHelp,
    Key::HelpRowQuit,
];

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let rows: Vec<&str> = ROWS.iter().map(|key| tr(app.lang, *key)).collect();
    let close = tr(app.lang, Key::HelpClose);
    let width = rows
        .iter()
        .map(|row| display_width(row))
        .max()
        .unwrap_or(0)
        .max(display_width(close)) as u16
        + 4;
    // Two borders, a blank line, and the close hint.
    let height = rows.len() as u16 + 4;

    let popup = centered(area, width, height);
    frame.render_widget(Clear, popup);
    let block = Block::bordered().title(tr(app.lang, Key::HelpTitle));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let mut lines: Vec<Line> = rows.into_iter().map(Line::from).collect();
    lines.push(Line::from(""));
    lines.push(Line::from(close));
    frame.render_widget(Paragraph::new(lines), inner);
}
