//! Pure terminal-selection drag state, grid geometry, and xterm range conversion.

use super::terminal_pointer_input::{CellRect, point_to_cell};

const SELECTION_TOOLBAR_GAP_PX: f64 = 8.0;

/// Zero-based cell in xterm's buffer, stable while the viewport scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct TerminalBufferCell {
    pub column: u32,
    pub row: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct TerminalSelectionEndpoints {
    pub anchor: TerminalBufferCell,
    pub focus: TerminalBufferCell,
}

impl TerminalSelectionEndpoints {
    pub const fn collapsed(cell: TerminalBufferCell) -> Self {
        Self {
            anchor: cell,
            focus: cell,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveTerminalSelectionDrag {
    pointer_id: i32,
    endpoints: TerminalSelectionEndpoints,
}

#[derive(Default)]
pub(in crate::views::terminal) struct TerminalSelectionDrag {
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
        endpoints: TerminalSelectionEndpoints,
    ) -> Option<TerminalSelectionEndpoints> {
        if self.active.is_some() {
            return None;
        }
        self.active = Some(ActiveTerminalSelectionDrag {
            pointer_id,
            endpoints,
        });
        Some(endpoints)
    }

    pub fn update(
        &mut self,
        pointer_id: i32,
        focus: TerminalBufferCell,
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
        focus: TerminalBufferCell,
    ) -> Option<TerminalSelectionEndpoints> {
        let endpoints = self.update(pointer_id, focus)?;
        self.active = None;
        Some(endpoints)
    }

    pub fn cancel(&mut self, pointer_id: i32) -> Option<i32> {
        if !self.owns_pointer(pointer_id) {
            return None;
        }
        self.active = None;
        Some(pointer_id)
    }

    pub fn reset(&mut self) -> Option<i32> {
        self.active.take().map(|active| active.pointer_id)
    }
}

/// Placement of the visible grid in one pixel space and its first buffer row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views::terminal) struct TerminalGridLayout {
    pub screen: CellRect,
    pub columns: u16,
    pub rows: u16,
    pub viewport_y: u32,
}

impl TerminalGridLayout {
    /// Maps a point to the buffer cell under it, clamped to the visible grid.
    pub fn cell_at(&self, x_px: f64, y_px: f64) -> TerminalBufferCell {
        let (column, row) = point_to_cell(x_px, y_px, self.screen, self.columns, self.rows);
        TerminalBufferCell {
            column: u32::from(column) - 1,
            row: self.viewport_y.saturating_add(u32::from(row) - 1),
        }
    }

    /// Expresses the layout relative to an origin in the same pixel space.
    #[must_use]
    pub fn relative_to(self, left_px: f64, top_px: f64) -> Self {
        Self {
            screen: CellRect {
                left: self.screen.left - left_px,
                top: self.screen.top - top_px,
                ..self.screen
            },
            ..self
        }
    }

    fn cell_width_px(&self) -> f64 {
        self.screen.width / f64::from(self.columns.max(1))
    }

    fn cell_height_px(&self) -> f64 {
        self.screen.height / f64::from(self.rows.max(1))
    }

    fn column_left_px(&self, column: u32) -> f64 {
        self.screen.left + f64::from(column) * self.cell_width_px()
    }

    /// Rows outside the viewport lie beyond the screen's edges.
    fn row_top_px(&self, row: u32) -> f64 {
        self.screen.top + (f64::from(row) - f64::from(self.viewport_y)) * self.cell_height_px()
    }

    fn last_visible_row(&self) -> u32 {
        self.viewport_y
            .saturating_add(u32::from(self.rows.max(1)) - 1)
    }

    fn row_is_visible(&self, row: u32) -> bool {
        (self.viewport_y..=self.last_visible_row()).contains(&row)
    }

    fn cell_center_px(&self, cell: TerminalBufferCell) -> (f64, f64) {
        (
            self.column_left_px(cell.column) + self.cell_width_px() / 2.0,
            self.row_top_px(cell.row) + self.cell_height_px() / 2.0,
        )
    }

    /// Places a handle on the left edge of `column`, spanning `row`, when the row is visible.
    fn handle(&self, column: u32, row: u32) -> Option<TerminalSelectionHandle> {
        self.row_is_visible(row).then(|| TerminalSelectionHandle {
            x_px: self.column_left_px(column),
            top_px: self.row_top_px(row),
            height_px: self.cell_height_px(),
        })
    }
}

/// Distance from a finger to the selection endpoint it drags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::views::terminal) struct TerminalPointerOffset {
    pub x_px: f64,
    pub y_px: f64,
}

/// A drag that moves one selection endpoint while keeping the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views::terminal) struct TerminalSelectionAdjustment {
    pub endpoints: TerminalSelectionEndpoints,
    pub focus_offset: TerminalPointerOffset,
}

/// A visible selection edge marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views::terminal) struct TerminalSelectionHandle {
    pub x_px: f64,
    pub top_px: f64,
    pub height_px: f64,
}

impl TerminalSelectionHandle {
    fn grip_distance_squared(self, x_px: f64, y_px: f64) -> f64 {
        let horizontal = self.x_px - x_px;
        let vertical = self.top_px + self.height_px / 2.0 - y_px;
        horizontal * horizontal + vertical * vertical
    }
}

/// Visible handles and the vertical extent of a selection's visible rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views::terminal) struct TerminalSelectionMarks {
    pub start: Option<TerminalSelectionHandle>,
    pub end: Option<TerminalSelectionHandle>,
    pub top_px: f64,
    pub bottom_px: f64,
}

/// Inclusive buffer cells covered by a selection, in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct TerminalSelectionRange {
    first: TerminalBufferCell,
    last: TerminalBufferCell,
}

impl TerminalSelectionRange {
    /// Converts xterm's ordered selection position, whose end is exclusive.
    pub fn from_xterm(
        start: TerminalBufferCell,
        end_exclusive: TerminalBufferCell,
        columns: u16,
    ) -> Option<Self> {
        let last = match end_exclusive.column.checked_sub(1) {
            Some(column) => TerminalBufferCell {
                column,
                row: end_exclusive.row,
            },
            None => TerminalBufferCell {
                column: u32::from(columns.max(1)) - 1,
                row: end_exclusive.row.checked_sub(1)?,
            },
        };
        ((last.row, last.column) >= (start.row, start.column))
            .then_some(Self { first: start, last })
    }

    /// The cells of `row` from `first_column` through `last_column`.
    pub fn within_row(row: u32, first_column: u32, last_column: u32) -> Option<Self> {
        (first_column <= last_column).then_some(Self {
            first: TerminalBufferCell {
                column: first_column,
                row,
            },
            last: TerminalBufferCell {
                column: last_column,
                row,
            },
        })
    }

    /// Whether every cell of `other` lies within this range.
    pub fn contains(self, other: Self) -> bool {
        let order = |cell: TerminalBufferCell| (cell.row, cell.column);
        order(self.first) <= order(other.first) && order(other.last) <= order(self.last)
    }

    /// Returns endpoints that select this range again.
    pub const fn endpoints(self) -> TerminalSelectionEndpoints {
        TerminalSelectionEndpoints {
            anchor: self.first,
            focus: self.last,
        }
    }

    /// Locates the handles of visible endpoints; `None` when no selected row is visible.
    pub fn marks(self, layout: &TerminalGridLayout) -> Option<TerminalSelectionMarks> {
        if self.last.row < layout.viewport_y || self.first.row > layout.last_visible_row() {
            return None;
        }
        Some(TerminalSelectionMarks {
            start: layout.handle(self.first.column, self.first.row),
            end: layout.handle(self.last.column.saturating_add(1), self.last.row),
            top_px: layout.row_top_px(self.first.row.max(layout.viewport_y)),
            bottom_px: layout.row_top_px(
                self.last
                    .row
                    .min(layout.last_visible_row())
                    .saturating_add(1),
            ),
        })
    }

    /// Grabs the visible endpoint whose handle is nearest the touch, offsetting the finger so
    /// the endpoint does not jump to it.
    pub fn grab_nearest_endpoint(
        self,
        x_px: f64,
        y_px: f64,
        layout: &TerminalGridLayout,
    ) -> Option<TerminalSelectionAdjustment> {
        let marks = self.marks(layout)?;
        let start = marks.start.map(|handle| (handle, self.first, self.last));
        let end = marks.end.map(|handle| (handle, self.last, self.first));
        let (_, moved, kept) = match (start, end) {
            (Some(start), Some(end)) => {
                if start.0.grip_distance_squared(x_px, y_px)
                    < end.0.grip_distance_squared(x_px, y_px)
                {
                    start
                } else {
                    end
                }
            }
            (Some(handle), None) | (None, Some(handle)) => handle,
            (None, None) => return None,
        };
        let (column_center_px, row_center_px) = layout.cell_center_px(moved);
        Some(TerminalSelectionAdjustment {
            endpoints: TerminalSelectionEndpoints {
                anchor: kept,
                focus: moved,
            },
            focus_offset: TerminalPointerOffset {
                x_px: column_center_px - x_px,
                y_px: row_center_px - y_px,
            },
        })
    }
}

/// Places the selection toolbar above the selection, else below it, else at the container's
/// bottom edge.
pub(in crate::views::terminal) fn selection_toolbar_top_px(
    marks: Option<TerminalSelectionMarks>,
    toolbar_height_px: f64,
    container_height_px: f64,
) -> f64 {
    let bottom_edge = (container_height_px - SELECTION_TOOLBAR_GAP_PX - toolbar_height_px)
        .max(SELECTION_TOOLBAR_GAP_PX);
    let Some(marks) = marks else {
        return bottom_edge;
    };
    let above = marks.top_px - SELECTION_TOOLBAR_GAP_PX - toolbar_height_px;
    if above >= SELECTION_TOOLBAR_GAP_PX {
        return above;
    }
    let below = marks.bottom_px + SELECTION_TOOLBAR_GAP_PX;
    if below <= bottom_edge {
        return below;
    }
    bottom_edge
}

/// Zero-based xterm selection arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct XtermSelection {
    pub column: u32,
    pub row: u32,
    pub length: u32,
}

/// Converts two buffer endpoints into one normalized, inclusive xterm range.
#[must_use]
pub(in crate::views::terminal) fn to_xterm_selection(
    endpoints: TerminalSelectionEndpoints,
    columns: u16,
) -> XtermSelection {
    let columns = u32::from(columns.max(1));
    let endpoint = |cell: TerminalBufferCell| {
        let column = cell.column.min(columns - 1);
        let index = u64::from(cell.row) * u64::from(columns) + u64::from(column);
        (index, column, cell.row)
    };

    let anchor = endpoint(endpoints.anchor);
    let focus = endpoint(endpoints.focus);
    let (first, last) = if anchor.0 <= focus.0 {
        (anchor, focus)
    } else {
        (focus, anchor)
    };

    XtermSelection {
        column: first.1,
        row: first.2,
        length: u32::try_from(last.0 - first.0 + 1).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(column: u32, row: u32) -> TerminalBufferCell {
        TerminalBufferCell { column, row }
    }

    fn endpoints(
        anchor: TerminalBufferCell,
        focus: TerminalBufferCell,
    ) -> TerminalSelectionEndpoints {
        TerminalSelectionEndpoints { anchor, focus }
    }

    /// Ten 10px-wide columns by four 20px-tall rows, scrolled to buffer row 100.
    fn layout() -> TerminalGridLayout {
        TerminalGridLayout {
            screen: CellRect {
                left: 5.0,
                top: 40.0,
                width: 100.0,
                height: 80.0,
            },
            columns: 10,
            rows: 4,
            viewport_y: 100,
        }
    }

    fn range(first: TerminalBufferCell, last: TerminalBufferCell) -> TerminalSelectionRange {
        TerminalSelectionRange { first, last }
    }

    #[test]
    fn drag_accepts_transitions_only_from_its_starting_pointer() {
        let mut drag = TerminalSelectionDrag::default();

        assert_eq!(
            drag.begin(7, TerminalSelectionEndpoints::collapsed(cell(2, 3))),
            Some(endpoints(cell(2, 3), cell(2, 3)))
        );
        assert_eq!(drag.begin(9, endpoints(cell(5, 6), cell(5, 6))), None);
        assert_eq!(drag.update(9, cell(5, 6)), None);
        assert_eq!(drag.finish(9, cell(5, 6)), None);
        assert_eq!(drag.cancel(9), None);
        assert_eq!(
            drag.update(7, cell(4, 5)),
            Some(endpoints(cell(2, 3), cell(4, 5)))
        );
    }

    #[test]
    fn finishing_cancelling_and_resetting_allow_a_new_pointer() {
        let mut drag = TerminalSelectionDrag::default();

        drag.begin(7, endpoints(cell(1, 2), cell(1, 2)));
        assert_eq!(
            drag.finish(7, cell(3, 4)),
            Some(endpoints(cell(1, 2), cell(3, 4)))
        );
        assert!(drag.begin(8, endpoints(cell(5, 6), cell(5, 6))).is_some());
        assert_eq!(drag.cancel(8), Some(8));
        assert!(drag.begin(9, endpoints(cell(7, 8), cell(7, 8))).is_some());
        assert_eq!(drag.reset(), Some(9));
        assert_eq!(drag.reset(), None);
        assert!(
            drag.begin(10, endpoints(cell(9, 10), cell(9, 10)))
                .is_some()
        );
    }

    #[test]
    fn layout_maps_points_to_buffer_cells_below_the_viewport_top() {
        assert_eq!(layout().cell_at(5.0, 40.0), cell(0, 100));
        assert_eq!(layout().cell_at(34.0, 79.0), cell(2, 101));
        assert_eq!(layout().cell_at(-50.0, 500.0), cell(0, 103));
    }

    #[test]
    fn xterm_positions_convert_their_exclusive_end_to_the_last_selected_cell() {
        assert_eq!(
            TerminalSelectionRange::from_xterm(cell(2, 5), cell(7, 5), 10),
            Some(range(cell(2, 5), cell(6, 5)))
        );
        assert_eq!(
            TerminalSelectionRange::from_xterm(cell(2, 5), cell(10, 5), 10),
            Some(range(cell(2, 5), cell(9, 5)))
        );
        assert_eq!(
            TerminalSelectionRange::from_xterm(cell(2, 5), cell(0, 6), 10),
            Some(range(cell(2, 5), cell(9, 5)))
        );
        assert_eq!(
            TerminalSelectionRange::from_xterm(cell(2, 5), cell(2, 5), 10),
            None
        );
    }

    #[test]
    fn a_row_range_contains_the_selections_inside_it() {
        let path = TerminalSelectionRange::within_row(5, 2, 9).unwrap();

        assert!(path.contains(range(cell(2, 5), cell(9, 5))));
        assert!(path.contains(range(cell(4, 5), cell(4, 5))));
        assert!(!path.contains(range(cell(1, 5), cell(4, 5))));
        assert!(!path.contains(range(cell(4, 5), cell(10, 5))));
        assert!(!path.contains(range(cell(4, 5), cell(0, 6))));
        assert_eq!(TerminalSelectionRange::within_row(5, 3, 2), None);
    }

    #[test]
    fn marks_place_handles_on_the_outer_edges_of_visible_endpoints() {
        let marks = range(cell(2, 101), cell(4, 102)).marks(&layout());

        assert_eq!(
            marks,
            Some(TerminalSelectionMarks {
                start: Some(TerminalSelectionHandle {
                    x_px: 25.0,
                    top_px: 60.0,
                    height_px: 20.0,
                }),
                end: Some(TerminalSelectionHandle {
                    x_px: 55.0,
                    top_px: 80.0,
                    height_px: 20.0,
                }),
                top_px: 60.0,
                bottom_px: 100.0,
            })
        );
    }

    #[test]
    fn marks_hide_scrolled_out_endpoints_and_clamp_to_visible_rows() {
        let marks = range(cell(2, 90), cell(4, 102)).marks(&layout()).unwrap();

        assert_eq!(marks.start, None);
        assert!(marks.end.is_some());
        assert!((marks.top_px - 40.0).abs() < f64::EPSILON);
        assert_eq!(range(cell(2, 90), cell(4, 99)).marks(&layout()), None);
    }

    #[test]
    fn grabbing_moves_the_nearest_endpoint_without_jumping() {
        let selection = range(cell(2, 101), cell(4, 102));

        let end = selection
            .grab_nearest_endpoint(70.0, 95.0, &layout())
            .unwrap();
        assert_eq!(end.endpoints, endpoints(cell(2, 101), cell(4, 102)));
        assert_eq!(
            layout().cell_at(70.0 + end.focus_offset.x_px, 95.0 + end.focus_offset.y_px),
            cell(4, 102)
        );

        let start = selection
            .grab_nearest_endpoint(10.0, 50.0, &layout())
            .unwrap();
        assert_eq!(start.endpoints, endpoints(cell(4, 102), cell(2, 101)));
    }

    #[test]
    fn grabbing_ignores_a_scrolled_out_endpoint() {
        let adjustment = range(cell(2, 90), cell(4, 102))
            .grab_nearest_endpoint(5.0, 40.0, &layout())
            .unwrap();

        assert_eq!(adjustment.endpoints, endpoints(cell(2, 90), cell(4, 102)));
    }

    #[test]
    fn toolbar_prefers_above_then_below_then_the_bottom_edge() {
        let marks = |top_px, bottom_px| {
            Some(TerminalSelectionMarks {
                start: None,
                end: None,
                top_px,
                bottom_px,
            })
        };

        assert!((selection_toolbar_top_px(marks(200.0, 240.0), 40.0, 500.0) - 152.0).abs() < 1e-9);
        assert!((selection_toolbar_top_px(marks(20.0, 60.0), 40.0, 500.0) - 68.0).abs() < 1e-9);
        assert!((selection_toolbar_top_px(marks(20.0, 480.0), 40.0, 500.0) - 452.0).abs() < 1e-9);
        assert!((selection_toolbar_top_px(None, 40.0, 500.0) - 452.0).abs() < 1e-9);
    }

    #[test]
    fn one_cell_selection_has_length_one() {
        assert_eq!(
            to_xterm_selection(endpoints(cell(2, 3), cell(2, 3)), 80),
            XtermSelection {
                column: 2,
                row: 3,
                length: 1,
            }
        );
    }

    #[test]
    fn reverse_same_row_drag_normalizes_to_the_lower_column() {
        assert_eq!(
            to_xterm_selection(endpoints(cell(4, 2), cell(1, 2)), 80),
            XtermSelection {
                column: 1,
                row: 2,
                length: 4,
            }
        );
    }

    #[test]
    fn multi_row_drags_use_the_linear_inclusive_length_in_either_direction() {
        let expected = XtermSelection {
            column: 78,
            row: 1,
            length: 84,
        };

        assert_eq!(
            to_xterm_selection(endpoints(cell(78, 1), cell(1, 3)), 80),
            expected
        );
        assert_eq!(
            to_xterm_selection(endpoints(cell(1, 3), cell(78, 1)), 80),
            expected
        );
    }

    #[test]
    fn columns_clamp_to_the_grid_and_zero_columns_act_as_one() {
        assert_eq!(
            to_xterm_selection(endpoints(cell(999, 0), cell(999, 0)), 80),
            XtermSelection {
                column: 79,
                row: 0,
                length: 1,
            }
        );
        assert_eq!(
            to_xterm_selection(endpoints(cell(5, 7), cell(5, 7)), 0),
            XtermSelection {
                column: 0,
                row: 7,
                length: 1,
            }
        );
    }
}
