use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindings};
use gtl_wire::viewer::{ViewerSettingsRecovery, ViewerUserSettings};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    INVALID_CONTROLS, Item, Mode, Settings, UserSettingsState, VALID_CONTROLS, fields::FieldValue,
};
use crate::{
    browser::{self, Ellipsis},
    chrome::{self, Page},
    dialog,
    document::printable,
    help,
    screen::Target,
    theme::ThemeStyles,
};

const LABEL_WIDTH_MAX: usize = 40;
const INDENT: &str = "   ";
const READ_ONLY_HINT: &str = "Read-only here; press e to edit the keys in config.toml.";

impl Settings {
    pub fn prepare_frame(
        &mut self,
        area: Rect,
        keybindings: &TuiKeybindings,
        state: &UserSettingsState,
    ) {
        let controls = match state {
            UserSettingsState::Valid(_) => VALID_CONTROLS.as_slice(),
            UserSettingsState::Invalid(_) => INVALID_CONTROLS.as_slice(),
        };
        self.page_layout = Page::new(
            area,
            keybindings,
            controls,
            self.exit,
            crate::status::height(&self.status, area.width, area.height),
        );
        self.targets.clear();
        if self.page_layout.is_too_small() {
            return;
        }
        self.list = Block::bordered().inner(self.page_layout.body);
        let visible = self.visible_rows();
        if self.selected < self.scroll.saturating_add(1) {
            self.scroll = self.selected.saturating_sub(1);
        } else if self.selected >= self.scroll + visible {
            self.scroll = self.selected + 1 - visible;
        }
        self.scroll = self.scroll.min(self.items.len().saturating_sub(visible));
        if matches!(self.mode, Mode::List) && matches!(state, UserSettingsState::Valid(_)) {
            for (row, index) in
                (self.scroll..self.items.len().min(self.scroll + visible)).enumerate()
            {
                let y = self
                    .list
                    .y
                    .saturating_add(u16::try_from(row).unwrap_or(u16::MAX));
                self.targets.push((
                    Rect::new(self.list.x, y, self.list.width, 1),
                    Target::Row(index),
                ));
            }
        }
        self.page_layout.push_control_targets(&mut self.targets);
        if let Mode::Reset(dialog) = &mut self.mode {
            dialog.place(area, keybindings);
            self.targets.clear();
            dialog.push_targets(&mut self.targets);
        }
    }

    fn selected_hint(&self) -> &'static str {
        match self.items.get(self.selected) {
            Some(Item::Field(field)) => field.hint(),
            Some(Item::TerminalKey(_) | Item::ViewerKey(_)) => READ_ONLY_HINT,
            Some(Item::Heading(_)) | None => "",
        }
    }
}

pub(crate) fn draw(
    frame: &mut Frame<'_>,
    settings: &Settings,
    state: &UserSettingsState,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
    help_text: &str,
) {
    frame.render_widget(Block::new().style(theme.background), frame.area());
    let page: &Page = &settings.page_layout;
    if page.is_too_small() {
        chrome::draw_too_small(frame, keybindings);
        return;
    }
    let path = match state {
        UserSettingsState::Valid(valid) => valid.configuration_path.clone().unwrap_or_default(),
        UserSettingsState::Invalid(recovery) => recovery.configuration_path.clone(),
    };
    chrome::draw_header(
        frame,
        theme,
        page.header,
        "SETTINGS",
        (&printable(&path), Ellipsis::Leading),
    );
    match (&settings.mode, state) {
        (Mode::Help { offset }, _) => {
            chrome::draw_help(frame, theme, page.body, help_text, *offset);
        }
        (_, UserSettingsState::Valid(valid)) => list(frame, settings, valid, theme, keybindings),
        (_, UserSettingsState::Invalid(recovery)) => {
            invalid(frame, page.body, recovery, theme, keybindings);
        }
    }
    let idle = Line::styled(format!(" {}", settings.selected_hint()), theme.muted);
    let idle = if matches!(state, UserSettingsState::Valid(_)) {
        idle
    } else {
        Line::default()
    };
    chrome::draw_status(frame, theme, page.status, &settings.status, idle);
    chrome::draw_buttons(frame, theme, &page.buttons, settings.hover, |action| {
        action == TuiKeybindingAction::Help && matches!(settings.mode, Mode::Help { .. })
    });
    if let Mode::Reset(dialog) = &settings.mode {
        dialog::draw(frame, theme, settings.hover, dialog);
    }
}

fn list(
    frame: &mut Frame<'_>,
    settings: &Settings,
    valid: &ViewerUserSettings,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
) {
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.border),
        settings.page_layout.body,
    );
    let width = usize::from(settings.list.width);
    let label_width = (width * 55 / 100).min(LABEL_WIDTH_MAX);
    for &(area, target) in &settings.targets {
        let Target::Row(index) = target else {
            continue;
        };
        let Some(item) = settings.items.get(index) else {
            continue;
        };
        let line = item_line(*item, valid, keybindings, theme, label_width, width);
        let style = if index == settings.selected {
            theme.selected
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(line).style(style), area);
    }
}

fn item_line(
    item: Item,
    valid: &ViewerUserSettings,
    keybindings: &TuiKeybindings,
    theme: &ThemeStyles,
    label_width: usize,
    width: usize,
) -> Line<'static> {
    let (label, value) = match item {
        Item::Heading(heading) => {
            return Line::styled(format!(" {heading}"), theme.accent_bold);
        }
        Item::Field(field) => match field.value(valid) {
            FieldValue::Toggle(checked) => {
                let checkbox = if checked { "[x] " } else { "[ ] " };
                return Line::from(vec![
                    Span::raw(INDENT),
                    Span::styled(checkbox, theme.accent_bold),
                    Span::styled(
                        browser::fit(
                            field.label(),
                            width.saturating_sub(INDENT.len() + checkbox.len()),
                            Ellipsis::Trailing,
                        ),
                        theme.text,
                    ),
                ]);
            }
            FieldValue::Choice { index, names } => (
                field.label().to_owned(),
                format!("‹ {} ›", names.get(index).copied().unwrap_or_default()),
            ),
        },
        Item::TerminalKey(action) => (action.to_string(), help::keys_text(&keybindings[action])),
        Item::ViewerKey(action) => (action.to_string(), valid.keybindings[action].to_string()),
    };
    let label = browser::fit(
        &label,
        label_width.saturating_sub(INDENT.len() + 1),
        Ellipsis::Trailing,
    );
    let padding = label_width.saturating_sub(INDENT.len() + label.width());
    let value_style = if matches!(item, Item::Field(_)) {
        theme.accent
    } else {
        theme.muted
    };
    Line::from(vec![
        Span::raw(INDENT),
        Span::styled(label, theme.text),
        Span::raw(" ".repeat(padding)),
        Span::styled(
            browser::fit(
                &printable(&value),
                width.saturating_sub(label_width),
                Ellipsis::Trailing,
            ),
            value_style,
        ),
    ])
}

fn invalid(
    frame: &mut Frame<'_>,
    area: Rect,
    recovery: &ViewerSettingsRecovery,
    theme: &ThemeStyles,
    keybindings: &TuiKeybindings,
) {
    let key = |action, fallback: &str| {
        help::first_key(keybindings, action).unwrap_or_else(|| fallback.to_owned())
    };
    let mut lines = vec![
        Line::styled("Settings are invalid", theme.removed),
        Line::default(),
        Line::styled(printable(&recovery.configuration_path), theme.text_bold),
        Line::default(),
    ];
    lines.extend(
        recovery
            .diagnostic
            .as_deref()
            .unwrap_or("The settings file cannot be read.")
            .lines()
            .map(|line| Line::styled(printable(line), theme.text)),
    );
    lines.extend([
        Line::default(),
        Line::from(vec![
            Span::styled(
                format!("{} ", key(TuiKeybindingAction::OpenConfigFile, "Edit file")),
                theme.accent_bold,
            ),
            Span::styled("Edit config.toml, then ", theme.muted),
            Span::styled(
                format!("{} ", key(TuiKeybindingAction::Refresh, "Retry")),
                theme.accent_bold,
            ),
            Span::styled("to check it again.", theme.muted),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{} ", key(TuiKeybindingAction::ResetSettings, "Reset")),
                theme.accent_bold,
            ),
            Span::styled(
                "Back up config.toml and replace it with defaults.",
                theme.muted,
            ),
        ]),
    ]);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(theme.removed)
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}
