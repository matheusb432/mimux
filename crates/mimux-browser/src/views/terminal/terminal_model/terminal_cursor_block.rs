//! Rows a covered terminal grid keeps in view: the cursor row and the content directly below it.

const BLOCK_GAP_BLANK_ROWS: u16 = 2;

/// Zero-based viewport rows from the cursor row to the end of the content below it, exclusive.
///
/// The block ends at the first run of two blank rows, so one-row gaps inside a program's footer
/// stay in the block while a distant multiplexer status line does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct TerminalCursorBlock {
    pub cursor_row: u16,
    pub end_row: u16,
}

impl TerminalCursorBlock {
    pub fn locate(cursor_row: u16, rows: u16, row_is_blank: impl Fn(u16) -> bool) -> Self {
        let cursor_row = cursor_row.min(rows.saturating_sub(1));
        let mut end_row = cursor_row + 1;
        let mut blank_run_rows = 0;
        for row in (cursor_row + 1)..rows {
            blank_run_rows = if row_is_blank(row) {
                blank_run_rows + 1
            } else {
                0
            };
            if blank_run_rows == BLOCK_GAP_BLANK_ROWS {
                break;
            }
            if blank_run_rows == 0 {
                end_row = row + 1;
            }
        }
        Self {
            cursor_row,
            end_row,
        }
    }

    pub fn fits(self, visible_rows: u16) -> bool {
        self.end_row - self.cursor_row <= visible_rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_for(cursor_row: u16, screen: &[&str]) -> TerminalCursorBlock {
        let rows = u16::try_from(screen.len()).unwrap();
        TerminalCursorBlock::locate(cursor_row, rows, |row| {
            screen[usize::from(row)].trim_end().is_empty()
        })
    }

    #[test]
    fn shell_prompt_above_blank_rows_ends_the_block_at_the_cursor() {
        let screen = ["$ ls", "notes.txt", "$ ", "", "", "", "[work] 0:zsh"];

        assert_eq!(
            block_for(2, &screen),
            TerminalCursorBlock {
                cursor_row: 2,
                end_row: 3,
            }
        );
    }

    #[test]
    fn single_blank_rows_inside_a_footer_stay_in_the_block() {
        let screen = [
            "transcript",
            "────────",
            "> draft",
            "────────",
            "  mode · model",
            "",
            "  ● agent one",
            "  ● agent two",
        ];

        assert_eq!(
            block_for(2, &screen),
            TerminalCursorBlock {
                cursor_row: 2,
                end_row: 8,
            }
        );
    }

    #[test]
    fn content_adjacent_to_a_status_line_includes_it() {
        let screen = ["transcript", "> draft", "  hints", "[work] 0:claude"];

        assert_eq!(block_for(1, &screen).end_row, 4);
    }

    #[test]
    fn a_full_screen_layout_below_a_high_cursor_does_not_fit_a_covered_host() {
        let screen = ["~"; 40];

        assert!(!block_for(3, &screen).fits(20));
        assert!(block_for(25, &screen).fits(20));
    }

    #[test]
    fn cursor_past_the_last_row_clamps_to_it() {
        let screen = ["one", "two", "three"];

        assert_eq!(
            block_for(9, &screen),
            TerminalCursorBlock {
                cursor_row: 2,
                end_row: 3,
            }
        );
    }
}
