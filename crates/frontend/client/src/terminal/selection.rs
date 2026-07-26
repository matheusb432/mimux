//! Pure visible-grid to xterm selection conversion.

/// One-based cell coordinates inside the currently visible terminal grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VisibleCell {
    pub(crate) column: u32,
    pub(crate) row: u32,
}

/// Zero-based xterm selection arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct XtermSelection {
    pub(crate) column: u32,
    pub(crate) row: u32,
    pub(crate) length: u32,
}

/// Converts two visible endpoints into one normalized, inclusive xterm range.
#[must_use]
pub(crate) fn to_xterm_selection(
    anchor: VisibleCell,
    focus: VisibleCell,
    (columns, rows): (u16, u16),
    viewport_y: u32,
) -> XtermSelection {
    let columns = u32::from(columns.max(1));
    let rows = u32::from(rows.max(1));
    let endpoint = |cell: VisibleCell| {
        let column = cell.column.clamp(1, columns) - 1;
        let row = cell.row.clamp(1, rows) - 1;
        let index = row * columns + column;
        (index, column, row)
    };

    let anchor = endpoint(anchor);
    let focus = endpoint(focus);
    let (first, last) = if anchor.0 <= focus.0 {
        (anchor, focus)
    } else {
        (focus, anchor)
    };

    XtermSelection {
        column: first.1,
        row: viewport_y.saturating_add(first.2),
        length: last.0 - first.0 + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(column: u32, row: u32) -> VisibleCell {
        VisibleCell { column, row }
    }

    #[test]
    fn one_cell_selection_has_length_one() {
        assert_eq!(
            to_xterm_selection(cell(3, 4), cell(3, 4), (80, 24), 0),
            XtermSelection {
                column: 2,
                row: 3,
                length: 1,
            }
        );
    }

    #[test]
    fn forward_same_row_drag_is_inclusive() {
        assert_eq!(
            to_xterm_selection(cell(2, 3), cell(5, 3), (80, 24), 0),
            XtermSelection {
                column: 1,
                row: 2,
                length: 4,
            }
        );
    }

    #[test]
    fn reverse_same_row_drag_normalizes_to_the_lower_column() {
        assert_eq!(
            to_xterm_selection(cell(5, 3), cell(2, 3), (80, 24), 0),
            XtermSelection {
                column: 1,
                row: 2,
                length: 4,
            }
        );
    }

    #[test]
    fn forward_multi_row_drag_uses_the_linear_inclusive_length() {
        assert_eq!(
            to_xterm_selection(cell(79, 2), cell(2, 4), (80, 24), 0),
            XtermSelection {
                column: 78,
                row: 1,
                length: 84,
            }
        );
    }

    #[test]
    fn reverse_multi_row_drag_normalizes_to_the_same_selection() {
        assert_eq!(
            to_xterm_selection(cell(2, 4), cell(79, 2), (80, 24), 0),
            XtermSelection {
                column: 78,
                row: 1,
                length: 84,
            }
        );
    }

    #[test]
    fn visible_coordinates_clamp_to_the_grid() {
        assert_eq!(
            to_xterm_selection(cell(0, 0), cell(999, 999), (80, 24), 0),
            XtermSelection {
                column: 0,
                row: 0,
                length: 80 * 24,
            }
        );
    }

    #[test]
    fn viewport_offset_is_added_to_the_zero_based_xterm_row() {
        assert_eq!(
            to_xterm_selection(cell(3, 4), cell(3, 4), (80, 24), 100),
            XtermSelection {
                column: 2,
                row: 103,
                length: 1,
            }
        );
    }

    #[test]
    fn zero_dimensions_are_treated_as_a_one_cell_grid() {
        assert_eq!(
            to_xterm_selection(cell(0, 0), cell(u32::MAX, u32::MAX), (0, 0), 7),
            XtermSelection {
                column: 0,
                row: 7,
                length: 1,
            }
        );
    }
}
