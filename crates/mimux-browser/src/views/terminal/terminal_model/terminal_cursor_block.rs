//! Rows a covered terminal grid keeps in view: the cursor row and the content directly below it,
//! for programs that draw around a cursor they show.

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

    /// Whether a host covered down to `visible_rows` can keep the session's rows and show this
    /// block, which only a program drawing around its cursor needs.
    pub fn fits(self, layout: TerminalScreenLayout, visible_rows: u16) -> bool {
        layout == TerminalScreenLayout::AroundCursor
            && self.end_row - self.cursor_row <= visible_rows
    }
}

/// How a program lays out its screen, which decides whether its cursor row marks what to keep in
/// view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum TerminalScreenLayout {
    /// Shells and coding agents, which show the cursor where input goes.
    AroundCursor,
    /// A program on the alternate screen with its cursor hidden, such as pwf tui's task list,
    /// whose cursor rests wherever it last drew.
    FullScreen,
}

/// The modes, as a program last set them, that tell its screen layout.
#[derive(Clone, Copy, Debug)]
pub(in crate::views::terminal) struct TerminalScreenModes {
    pub alternate_screen: bool,
    pub cursor_shown: bool,
    /// Programs such as Claude Code hide the cursor while they redraw inside synchronized output.
    pub synchronized_output: bool,
}

impl TerminalScreenModes {
    pub fn layout(self) -> TerminalScreenLayout {
        if self.alternate_screen && !self.cursor_shown && !self.synchronized_output {
            TerminalScreenLayout::FullScreen
        } else {
            TerminalScreenLayout::AroundCursor
        }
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

    fn modes(alternate_screen: bool, cursor_shown: bool) -> TerminalScreenModes {
        TerminalScreenModes {
            alternate_screen,
            cursor_shown,
            synchronized_output: false,
        }
    }

    #[test]
    fn a_full_screen_layout_below_a_high_cursor_does_not_fit_a_covered_host() {
        let screen = ["~"; 40];

        assert!(!block_for(3, &screen).fits(TerminalScreenLayout::AroundCursor, 20));
        assert!(block_for(25, &screen).fits(TerminalScreenLayout::AroundCursor, 20));
    }

    #[test]
    fn a_full_screen_layout_never_fits_a_covered_host_wherever_its_cursor_rests() {
        let screen = ["~"; 40];

        assert!(!block_for(38, &screen).fits(TerminalScreenLayout::FullScreen, 20));
    }

    #[test]
    fn only_a_hidden_cursor_on_the_alternate_screen_reads_as_a_full_screen_layout() {
        assert_eq!(
            modes(true, false).layout(),
            TerminalScreenLayout::FullScreen
        );
        assert_eq!(
            modes(true, true).layout(),
            TerminalScreenLayout::AroundCursor
        );
        assert_eq!(
            modes(false, false).layout(),
            TerminalScreenLayout::AroundCursor
        );
        assert_eq!(
            modes(false, true).layout(),
            TerminalScreenLayout::AroundCursor
        );
    }

    #[test]
    fn a_cursor_hidden_during_a_synchronized_redraw_keeps_the_layout_around_it() {
        let redrawing = TerminalScreenModes {
            synchronized_output: true,
            ..modes(true, false)
        };

        assert_eq!(redrawing.layout(), TerminalScreenLayout::AroundCursor);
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
