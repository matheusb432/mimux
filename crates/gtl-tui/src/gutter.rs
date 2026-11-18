use gtl_wire::terminal_diff::{Row, RowKind};
use ratatui::{style::Modifier, text::Span};

use super::theme::{RowMarkers, ThemeStyles};

const OLD_AND_NEW_CONTENT_WIDTH_MIN: usize = 60;

/// Line numbers sized for one file's rows, followed by a row marker when colours cannot tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Gutter {
    digits: usize,
    numbers: LineNumbers,
    markers: RowMarkers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineNumbers {
    Current,
    OldAndNew,
}

impl Gutter {
    pub fn new(rows: &[Row], content_width: usize, markers: RowMarkers) -> Self {
        let line_number_max = rows
            .iter()
            .flat_map(|row| [row.old_line_number, row.new_line_number])
            .flatten()
            .max()
            .unwrap_or(1);
        Self::with_maximum(line_number_max, content_width, markers)
    }

    pub fn with_maximum(line_number_max: u32, content_width: usize, markers: RowMarkers) -> Self {
        Self {
            digits: line_number_max.to_string().len(),
            numbers: if content_width >= OLD_AND_NEW_CONTENT_WIDTH_MIN {
                LineNumbers::OldAndNew
            } else {
                LineNumbers::Current
            },
            markers,
        }
    }

    pub const fn width(self) -> usize {
        let marker_width = match self.markers {
            RowMarkers::Hidden => 0,
            RowMarkers::Shown => 2,
        };
        self.numbers_width() + 1 + marker_width
    }

    const fn numbers_width(self) -> usize {
        match self.numbers {
            LineNumbers::Current => self.digits,
            LineNumbers::OldAndNew => self.digits * 2 + 1,
        }
    }

    pub fn spans(self, row: &Row, continuation: bool, theme: &ThemeStyles) -> Vec<Span<'static>> {
        let style = theme.gutter(row.kind);
        let numbers = if continuation {
            let width = self.numbers_width();
            Span::styled(format!("{:>width$} ", "↪"), style.patch(theme.muted))
        } else {
            Span::styled(format!("{} ", self.line_numbers(row)), style)
        };
        let marker = match row.kind {
            RowKind::Added => "+ ",
            RowKind::Removed => "− ",
            RowKind::Context | RowKind::Hunk | RowKind::Meta => "  ",
        };
        match self.markers {
            RowMarkers::Hidden => vec![numbers],
            RowMarkers::Shown => vec![
                numbers,
                Span::styled(marker, style.add_modifier(Modifier::BOLD)),
            ],
        }
    }

    fn line_numbers(self, row: &Row) -> String {
        let digits = self.digits;
        let text =
            |number: Option<u32>| number.map_or_else(String::new, |number| number.to_string());
        match self.numbers {
            LineNumbers::Current => format!(
                "{:>digits$}",
                text(row.new_line_number.or(row.old_line_number))
            ),
            LineNumbers::OldAndNew => format!(
                "{:>digits$} {:>digits$}",
                text(row.old_line_number),
                text(row.new_line_number)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_wire::viewer::ViewerTheme;

    use super::*;

    fn row(kind: RowKind, old_line_number: Option<u32>, new_line_number: Option<u32>) -> Row {
        Row {
            kind,
            text: "value".into(),
            old_line_number,
            new_line_number,
            syntax: Vec::new(),
        }
    }

    fn rendered(gutter: Gutter, row: &Row, continuation: bool, theme: &ThemeStyles) -> String {
        let text = gutter
            .spans(row, continuation, theme)
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert_eq!(text.chars().count(), gutter.width(), "{text:?}");
        text
    }

    #[test]
    fn colours_replace_the_row_marker_with_a_tinted_line_number() {
        let theme = ThemeStyles::new(ViewerTheme::Dark, true);
        let rows = [
            row(RowKind::Removed, Some(98), None),
            row(RowKind::Added, None, Some(99)),
            row(RowKind::Context, Some(97), Some(97)),
        ];
        let narrow = Gutter::new(&rows, 43, theme.row_markers);
        assert_eq!(narrow.width(), 3);
        assert_eq!(rendered(narrow, &rows[0], false, &theme), "98 ");
        assert_eq!(rendered(narrow, &rows[1], false, &theme), "99 ");
        assert_eq!(rendered(narrow, &rows[1], true, &theme), " ↪ ");
        let wide = Gutter::new(&rows, 100, theme.row_markers);
        assert_eq!(wide.width(), 6);
        assert_eq!(rendered(wide, &rows[0], false, &theme), "98    ");
        assert_eq!(rendered(wide, &rows[1], false, &theme), "   99 ");
        assert_eq!(rendered(wide, &rows[2], false, &theme), "97 97 ");
        assert_eq!(rendered(wide, &rows[2], true, &theme), "    ↪ ");
        for changed in &rows[..2] {
            let tint = theme.gutter(changed.kind);
            assert!(tint.bg.is_some());
            assert_eq!(narrow.spans(changed, false, &theme)[0].style, tint);
        }
    }

    #[test]
    fn no_color_keeps_a_row_kind_marker_on_every_screen_row() {
        let theme = ThemeStyles::new(ViewerTheme::Dark, false);
        let rows = [
            row(RowKind::Removed, Some(8), None),
            row(RowKind::Added, None, Some(9)),
            row(RowKind::Context, Some(7), Some(7)),
        ];
        let narrow = Gutter::new(&rows, 43, theme.row_markers);
        assert_eq!(rendered(narrow, &rows[0], false, &theme), "8 − ");
        assert_eq!(rendered(narrow, &rows[1], false, &theme), "9 + ");
        assert_eq!(rendered(narrow, &rows[1], true, &theme), "↪ + ");
        assert_eq!(rendered(narrow, &rows[2], false, &theme), "7   ");
        let wide = Gutter::new(&rows, 60, theme.row_markers);
        assert_eq!(rendered(wide, &rows[0], false, &theme), "8   − ");
        assert_eq!(rendered(wide, &rows[2], true, &theme), "  ↪   ");
    }
}
