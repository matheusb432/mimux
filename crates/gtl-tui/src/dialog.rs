use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindings};
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    browser::{self, Ellipsis},
    document::printable,
    help,
    screen::Target,
    theme::ThemeStyles,
    wrap::wrap_lines,
};

const DIALOG_WIDTH_MAX: u16 = 76;
const BORDER_PADDING_COLUMNS: u16 = 2;
const BORDER_ROWS: u16 = 2;
const ACTION_ROWS: u16 = 2;
const VALUE_WIDTH_MIN: usize = 12;
const VALUE_INDENT: &str = "  ";
const ACTION_GAP: u16 = 2;
const CANCEL_NAME: &str = "Cancel";

/// Confirmation text shown exactly as the CLI words it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub heading: String,
    pub details: Vec<ConfirmationDetail>,
    pub question: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationDetail {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DialogChoice {
    Confirm,
    Cancel,
}

/// A confirmation that carries what confirming it starts.
pub(super) struct ConfirmDialog<T> {
    pub payload: T,
    confirmation: Confirmation,
    confirm_name: &'static str,
    geometry: DialogGeometry,
}

impl<T> ConfirmDialog<T> {
    pub fn new(payload: T, confirmation: Confirmation, confirm_name: &'static str) -> Self {
        Self {
            payload,
            confirmation,
            confirm_name,
            geometry: DialogGeometry::default(),
        }
    }

    pub fn place(&mut self, area: Rect, keybindings: &TuiKeybindings) {
        self.geometry =
            DialogGeometry::new(area, &self.confirmation, self.confirm_name, keybindings);
    }

    pub fn push_targets(&self, targets: &mut Vec<(Rect, Target)>) {
        for (area, choice, _) in self.geometry.actions() {
            targets.push((area, Target::Dialog(choice)));
        }
    }
}

#[derive(Default)]
struct DialogGeometry {
    frame: Rect,
    text: Rect,
    rows: Vec<DialogRow>,
    confirm: Rect,
    cancel: Rect,
    labels: [String; 2],
}

enum DialogRow {
    Detail { label: String, value: String },
    Continuation(String),
    Question(String),
    Blank,
}

impl DialogGeometry {
    fn new(
        area: Rect,
        confirmation: &Confirmation,
        confirm_name: &str,
        keybindings: &TuiKeybindings,
    ) -> Self {
        let width = area.width.min(DIALOG_WIDTH_MAX);
        let text_width = usize::from(width.saturating_sub(2 * BORDER_PADDING_COLUMNS));
        let rows = dialog_rows(confirmation, text_width);
        let height = u16::try_from(rows.len())
            .unwrap_or(u16::MAX)
            .saturating_add(BORDER_ROWS + ACTION_ROWS)
            .min(area.height);
        let frame = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let inner = frame.inner(Margin {
            horizontal: BORDER_PADDING_COLUMNS,
            vertical: BORDER_ROWS / 2,
        });
        let names = [
            (TuiKeybindingAction::ConfirmPush, confirm_name),
            (TuiKeybindingAction::CancelPush, CANCEL_NAME),
        ];
        let wide = names.map(|(action, name)| help::action_label(keybindings, action, name));
        let labels = if usize::from(inner.width) >= label_columns(&wide) {
            wide
        } else {
            names.map(|(_, name)| format!(" {name} "))
        };
        let actions_y = inner.bottom().saturating_sub(1);
        let confirm = Rect::new(inner.x, actions_y, columns(&labels[0]), 1).intersection(inner);
        let cancel = Rect::new(
            confirm.right().saturating_add(ACTION_GAP),
            actions_y,
            columns(&labels[1]),
            1,
        )
        .intersection(inner);
        Self {
            frame,
            text: Rect {
                height: inner.height.saturating_sub(ACTION_ROWS),
                ..inner
            },
            rows,
            confirm,
            cancel,
            labels,
        }
    }

    fn actions(&self) -> [(Rect, DialogChoice, &str); 2] {
        [
            (self.confirm, DialogChoice::Confirm, &self.labels[0]),
            (self.cancel, DialogChoice::Cancel, &self.labels[1]),
        ]
    }
}

fn columns(text: &str) -> u16 {
    u16::try_from(text.width()).unwrap_or(u16::MAX)
}

fn label_columns(labels: &[String; 2]) -> usize {
    labels.iter().map(|label| label.width()).sum::<usize>() + usize::from(ACTION_GAP)
}

fn dialog_rows(confirmation: &Confirmation, width: usize) -> Vec<DialogRow> {
    let label_width = confirmation
        .details
        .iter()
        .map(|detail| printable(&detail.label).width())
        .max()
        .unwrap_or_default();
    let value_width = width.saturating_sub(label_width + VALUE_INDENT.len());
    let mut rows = Vec::new();
    for detail in &confirmation.details {
        let label = printable(&detail.label);
        let value = printable(&detail.value);
        if value_width >= VALUE_WIDTH_MIN {
            let mut parts = wrap_lines(&value, value_width).into_iter();
            let padding = " ".repeat(label_width - label.width());
            rows.push(DialogRow::Detail {
                label: format!("{label}{padding}"),
                value: parts.next().unwrap_or_default(),
            });
            let indent = " ".repeat(label_width + VALUE_INDENT.len());
            rows.extend(parts.map(|part| DialogRow::Continuation(format!("{indent}{part}"))));
        } else {
            rows.push(DialogRow::Detail {
                label,
                value: String::new(),
            });
            rows.extend(
                wrap_lines(&value, width.saturating_sub(VALUE_INDENT.len()))
                    .into_iter()
                    .map(|part| DialogRow::Continuation(format!("{VALUE_INDENT}{part}"))),
            );
        }
    }
    rows.push(DialogRow::Blank);
    rows.extend(
        wrap_lines(&printable(&confirmation.question), width)
            .into_iter()
            .map(DialogRow::Question),
    );
    rows
}

pub(super) fn draw<T>(
    frame: &mut Frame<'_>,
    theme: &ThemeStyles,
    hover: Option<Target>,
    dialog: &ConfirmDialog<T>,
) {
    let geometry = &dialog.geometry;
    let title = browser::fit(
        &printable(&dialog.confirmation.heading),
        usize::from(geometry.frame.width.saturating_sub(6)),
        Ellipsis::Trailing,
    );
    frame.render_widget(Clear, geometry.frame);
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.accent)
            .title(Line::styled(format!(" {title} "), theme.accent_bold))
            .style(theme.surface),
        geometry.frame,
    );
    let lines = geometry
        .rows
        .iter()
        .map(|row| match row {
            DialogRow::Detail { label, value } => Line::from(vec![
                Span::styled(label.clone(), theme.text_bold),
                Span::styled(format!("{VALUE_INDENT}{value}"), theme.text),
            ]),
            DialogRow::Continuation(value) => Line::styled(value.clone(), theme.text),
            DialogRow::Question(question) => Line::styled(question.clone(), theme.text_bold),
            DialogRow::Blank => Line::default(),
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines), geometry.text);
    for (area, choice, label) in geometry.actions() {
        let style = match choice {
            DialogChoice::Confirm => theme.selected_control,
            DialogChoice::Cancel => theme.text,
        };
        let style = if hover == Some(Target::Dialog(choice)) {
            style.add_modifier(Modifier::REVERSED)
        } else {
            style
        };
        frame.render_widget(Paragraph::new(label).style(style), area);
    }
}
