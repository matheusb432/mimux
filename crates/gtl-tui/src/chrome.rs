use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindings};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    browser::{self, Ellipsis},
    help,
    screen::{AREA_HEIGHT_MIN, AREA_WIDTH_MIN, Button, Control, ScreenExit, Target},
    status,
    theme::ThemeStyles,
};

const BADGE: &str = " gtl ";

/// One frame's regions: header, body, status, and toolbar.
#[derive(Default)]
pub(super) struct Page {
    pub area: Rect,
    pub header: Rect,
    pub body: Rect,
    pub status: Rect,
    pub buttons: Vec<Button>,
}

impl Page {
    pub fn new(
        area: Rect,
        keybindings: &TuiKeybindings,
        controls: &[Control],
        exit: ScreenExit,
        status_height: u16,
    ) -> Self {
        let mut buttons = super::screen::buttons(area, keybindings, controls, exit);
        let toolbar_rows = super::screen::rows(&buttons);
        let [header, body, status, toolbar] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(status_height),
            Constraint::Length(toolbar_rows),
        ])
        .areas(area);
        for button in &mut buttons {
            button.area.y = button.area.y.saturating_add(toolbar.y);
        }
        Self {
            area,
            header,
            body,
            status,
            buttons,
        }
    }

    pub const fn is_too_small(&self) -> bool {
        self.area.width < AREA_WIDTH_MIN || self.area.height < AREA_HEIGHT_MIN
    }

    pub fn push_control_targets(&self, targets: &mut Vec<(Rect, Target)>) {
        targets.extend(self.buttons.iter().flat_map(Button::targets));
    }
}

pub(super) fn draw_too_small(frame: &mut Frame<'_>, keybindings: &TuiKeybindings) {
    frame.render_widget(
        Paragraph::new(format!(
            "Widen terminal ({AREA_WIDTH_MIN}×{AREA_HEIGHT_MIN}) · {} quit",
            help::quit_key(keybindings)
        ))
        .wrap(Wrap { trim: false }),
        frame.area(),
    );
}

pub(super) fn draw_header(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    area: Rect,
    screen_name: &str,
    detail: (&str, Ellipsis),
) {
    let (detail, ellipsis) = detail;
    let name = format!(" {screen_name} ");
    let used = BADGE.width() + name.width() + 1;
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(BADGE, theme.badge),
            Span::styled(name, theme.text_bold),
            Span::styled(
                format!(
                    " {}",
                    browser::fit(
                        detail,
                        usize::from(area.width).saturating_sub(used),
                        ellipsis
                    )
                ),
                theme.muted,
            ),
        ]))
        .style(theme.surface),
        area,
    );
}

/// A status message wrapped into `area`, its last row ending in an ellipsis when it overflows.
pub(super) fn message_text(theme: &ThemeStyles, message: &str, area: Rect) -> Text<'static> {
    let mut rows = status::rows(message, area.width);
    if rows.len() > usize::from(area.height) {
        rows.truncate(usize::from(area.height));
        if let Some(last) = rows.last_mut() {
            *last = browser::fit(
                &format!("{last}…"),
                usize::from(area.width.saturating_sub(1)),
                Ellipsis::Trailing,
            );
        }
    }
    rows.into_iter()
        .map(|row| Line::styled(format!(" {row}"), theme.muted))
        .collect()
}

pub(super) fn draw_status(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    area: Rect,
    message: &str,
    idle: Line<'static>,
) {
    let text = if message.is_empty() {
        Text::from(idle)
    } else {
        message_text(theme, message, area)
    };
    frame.render_widget(Paragraph::new(text), area);
}

pub(super) fn draw_buttons(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    buttons: &[Button],
    hover: Option<Target>,
    active: impl Fn(TuiKeybindingAction) -> bool,
) {
    for button in buttons {
        let style = if active(button.control.action) {
            theme.selected_control
        } else {
            theme.surface
        };
        frame.render_widget(
            Paragraph::new(button.label.as_str()).style(hovered(style, button.hovered(hover))),
            button.area,
        );
    }
}

pub(super) fn hovered(style: Style, hover: bool) -> Style {
    if hover {
        style.add_modifier(Modifier::REVERSED)
    } else {
        style
    }
}

pub(super) fn draw_help(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    area: Rect,
    text: &str,
    offset: u16,
) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.accent)
        .title(Line::styled(" HELP ", theme.accent_bold));
    let lines = help::rows(text, area.width.saturating_sub(2))
        .into_iter()
        .map(Line::from)
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines)
            .style(theme.text)
            .scroll((offset, 0))
            .block(block),
        area,
    );
}

/// The largest help offset that keeps the last row visible inside `area`'s border.
pub(super) fn help_offset_max(text: &str, area: Rect) -> u16 {
    help::scroll_max(
        text,
        area.width.saturating_sub(2),
        usize::from(area.height.saturating_sub(2)).max(1),
    )
}
