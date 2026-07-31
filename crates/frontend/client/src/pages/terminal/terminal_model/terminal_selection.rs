//! Pure terminal-selection drag state and visible-grid to xterm conversion.

/// One-based cell coordinates inside the currently visible terminal grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TerminalGridCell {
    pub(crate) column: u32,
    pub(crate) row: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::pages::terminal) struct TerminalSelectionEndpoints {
    pub anchor: TerminalGridCell,
    pub focus: TerminalGridCell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveTerminalSelectionDrag {
    pointer_id: i32,
    endpoints: TerminalSelectionEndpoints,
}

#[derive(Default)]
pub(in crate::pages::terminal) struct TerminalSelectionDrag {
    active: Option<ActiveTerminalSelectionDrag>,
}

impl TerminalSelectionDrag {
    pub fn is_idle(&self) -> bool {
        self.active.is_none()
    }

    pub fn owns_pointer(&self, pointer_id: i32) -> bool {
        self.active
            .is_some_and(|active| active.pointer_id == pointer_id)
    }

    pub fn begin(
        &mut self,
        pointer_id: i32,
        anchor: TerminalGridCell,
    ) -> Option<TerminalSelectionEndpoints> {
        if self.active.is_some() {
            return None;
        }
        let endpoints = TerminalSelectionEndpoints {
            anchor,
            focus: anchor,
        };
        self.active = Some(ActiveTerminalSelectionDrag {
            pointer_id,
            endpoints,
        });
        Some(endpoints)
    }

    pub fn update(
        &mut self,
        pointer_id: i32,
        focus: TerminalGridCell,
    ) -> Option<TerminalSelectionEndpoints> {
        let active = self
            .active
            .as_mut()
            .filter(|active| active.pointer_id == pointer_id)?;
        active.endpoints.focus = focus;
        Some(active.endpoints)
    }

    pub fn finish(
        &mut self,
        pointer_id: i32,
        focus: TerminalGridCell,
    ) -> Option<TerminalSelectionEndpoints> {
        let endpoints = self.update(pointer_id, focus)?;
        self.active = None;
        Some(endpoints)
    }

    pub fn cancel(&mut self, pointer_id: i32) -> Option<i32> {
        self.active
            .filter(|active| active.pointer_id == pointer_id)?;
        self.active = None;
        Some(pointer_id)
    }

    pub fn reset(&mut self) -> Option<i32> {
        self.active.take().map(|active| active.pointer_id)
    }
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
    anchor: TerminalGridCell,
    focus: TerminalGridCell,
    (columns, rows): (u16, u16),
    viewport_y: u32,
) -> XtermSelection {
    let columns = u32::from(columns.max(1));
    let rows = u32::from(rows.max(1));
    let endpoint = |cell: TerminalGridCell| {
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

    fn cell(column: u32, row: u32) -> TerminalGridCell {
        TerminalGridCell { column, row }
    }

    #[test]
    fn drag_accepts_transitions_only_from_its_starting_pointer() {
        let mut drag = TerminalSelectionDrag::default();

        assert_eq!(
            drag.begin(7, cell(2, 3)),
            Some(TerminalSelectionEndpoints {
                anchor: cell(2, 3),
                focus: cell(2, 3),
            })
        );
        assert_eq!(drag.begin(9, cell(5, 6)), None);
        assert_eq!(drag.update(9, cell(5, 6)), None);
        assert_eq!(drag.finish(9, cell(5, 6)), None);
        assert_eq!(drag.cancel(9), None);
        assert_eq!(
            drag.update(7, cell(4, 5)),
            Some(TerminalSelectionEndpoints {
                anchor: cell(2, 3),
                focus: cell(4, 5),
            })
        );
    }

    #[test]
    fn finishing_cancelling_and_resetting_allow_a_new_pointer() {
        let mut drag = TerminalSelectionDrag::default();

        assert_eq!(
            drag.begin(7, cell(1, 2)),
            Some(TerminalSelectionEndpoints {
                anchor: cell(1, 2),
                focus: cell(1, 2),
            })
        );
        assert_eq!(
            drag.finish(7, cell(3, 4)),
            Some(TerminalSelectionEndpoints {
                anchor: cell(1, 2),
                focus: cell(3, 4),
            })
        );
        assert_eq!(drag.begin(8, cell(5, 6)).map(|_| ()), Some(()));
        assert_eq!(drag.cancel(8), Some(8));
        assert_eq!(drag.begin(9, cell(7, 8)).map(|_| ()), Some(()));
        assert_eq!(drag.reset(), Some(9));
        assert_eq!(drag.reset(), None);
        assert_eq!(drag.begin(10, cell(9, 10)).map(|_| ()), Some(()));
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
