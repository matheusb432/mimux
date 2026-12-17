//! Synthetic cursor motion for shader previews: the cursor custom shaders read hops between cells
//! near the drawn cursor at a steady interval, typing three cells and then jumping, so cursor and
//! trail shaders have movement to draw. Only the shaders' uniforms move; the drawn cells, the
//! terminal's cursor, and the program stay as they are.

use std::time::{Duration, Instant};

use super::uniforms::CursorGlyph;

/// Columns and rows from the drawn cursor in hop order: three typed cells, a jump to two lines
/// below, three more, and a jump back.
const HOPS: [[u16; 2]; 8] = [
    [0, 0],
    [1, 0],
    [2, 0],
    [3, 0],
    [0, 2],
    [1, 2],
    [2, 2],
    [3, 2],
];

/// Moves the cursor custom shaders read from the moment it starts until it is dropped.
#[derive(Clone, Copy, Debug)]
pub struct CursorMotion {
    started_at: Instant,
    /// The last drawn cursor, whose look the motion keeps and near which it hops.
    anchor: Option<CursorGlyph>,
}

impl CursorMotion {
    /// How long the cursor rests on each cell, from the moment the motion starts.
    pub const HOP_INTERVAL: Duration = Duration::from_millis(300);

    #[must_use]
    pub const fn new(started_at: Instant) -> Self {
        Self {
            started_at,
            anchor: None,
        }
    }

    /// The cursor shaders read at `now`: `drawn`'s look, or the last drawn cursor's while none
    /// is drawn, on the current hop's cell, kept within a grid of `grid_size` columns and rows.
    /// `stand_in` takes the place of a cursor never drawn, as while a program hides it.
    pub(crate) fn cursor_at(
        &mut self,
        now: Instant,
        drawn: Option<CursorGlyph>,
        stand_in: CursorGlyph,
        grid_size: [u16; 2],
    ) -> CursorGlyph {
        if drawn.is_some() {
            self.anchor = drawn;
        }
        let anchor = self.anchor.unwrap_or(stand_in);
        let hop = HOPS[self.hop_at(now) % HOPS.len()];
        let [column, row] = [0, 1].map(|axis| {
            let start = anchor.grid_position[axis];
            let last = grid_size[axis].saturating_sub(1);
            let span = HOPS.iter().map(|hop| hop[axis]).max().unwrap_or(0);
            // Toward the far side when the near one lacks room, so the hops stay distinct.
            let shifted = if start.saturating_add(span) <= last {
                start.saturating_add(hop[axis])
            } else {
                start.saturating_sub(hop[axis])
            };
            shifted.min(last)
        });
        CursorGlyph {
            grid_position: [column, row],
            ..anchor
        }
    }

    /// A block cursor in `color` on the middle row, a quarter into a grid of `grid_size` columns
    /// and rows of `cell_size` pixels, for motion over a program that hides its cursor.
    pub(crate) fn hidden_cursor_stand_in(
        grid_size: [u16; 2],
        cell_size: [u32; 2],
        color: [u8; 4],
    ) -> CursorGlyph {
        CursorGlyph {
            grid_position: [grid_size[0] / 4, grid_size[1] / 2],
            glyph_size: cell_size,
            bearings: [0, i16::try_from(cell_size[1]).unwrap_or(i16::MAX)],
            color,
        }
    }

    fn hop_at(&self, now: Instant) -> usize {
        let elapsed = now.saturating_duration_since(self.started_at);
        usize::try_from(elapsed.as_nanos() / Self::HOP_INTERVAL.as_nanos()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shadertoy::uniforms::{ShaderSurface, ShaderUniformState};

    const GRID: [u16; 2] = [40, 20];

    fn surface() -> ShaderSurface {
        ShaderSurface {
            glyph_scale: [1.0; 2],
            width: 400,
            height: 400,
            cell_width: 10,
            cell_height: 20,
            padding_left: 0,
            padding_top: 0,
        }
    }

    fn cursor(column: u16, row: u16) -> CursorGlyph {
        CursorGlyph {
            grid_position: [column, row],
            glyph_size: [10, 20],
            bearings: [0, 20],
            color: [200, 200, 200, 255],
        }
    }

    /// The cursor rectangle a cursor at `column` and `row` gives on [`surface`].
    fn rectangle(column: u16, row: u16) -> [f32; 4] {
        let mut state = ShaderUniformState::new();
        state.update_for_frame(Instant::now(), surface(), Some(cursor(column, row)));
        state.uniforms().current_cursor
    }

    fn real_stand_in() -> CursorGlyph {
        CursorMotion::hidden_cursor_stand_in(GRID, [10, 20], [0, 0, 0, 255])
    }

    fn after(start: Instant, milliseconds: u64) -> Instant {
        start + Duration::from_millis(milliseconds)
    }

    #[test]
    fn hops_type_three_cells_jump_down_and_return_in_a_steady_loop() {
        let start = Instant::now();
        let mut motion = CursorMotion::new(start);
        let cells: Vec<[u16; 2]> = (0..10)
            .map(|hop| {
                motion
                    .cursor_at(
                        after(start, hop * 300 + 10),
                        Some(cursor(5, 3)),
                        real_stand_in(),
                        GRID,
                    )
                    .grid_position
            })
            .collect();
        assert_eq!(
            cells,
            [
                [5, 3],
                [6, 3],
                [7, 3],
                [8, 3],
                [5, 5],
                [6, 5],
                [7, 5],
                [8, 5],
                [5, 3],
                [6, 3]
            ]
        );
    }

    #[test]
    fn hops_stay_in_the_grid_and_keep_the_last_drawn_cursor() {
        let start = Instant::now();
        let mut motion = CursorMotion::new(start);
        let stand_in = CursorMotion::hidden_cursor_stand_in(GRID, [10, 20], [1, 2, 3, 255]);
        // A program hid the cursor before the motion started; the stand-in hops instead.
        let hidden = motion.cursor_at(after(start, 300), None, stand_in, GRID);
        assert_eq!(hidden.grid_position, [11, 10]);
        assert_eq!(hidden.color, [1, 2, 3, 255]);
        let corner = cursor(39, 19);
        motion.cursor_at(start, Some(corner), stand_in, GRID);
        // The cursor blinked off; the motion keeps its look and place.
        let jumped = motion.cursor_at(after(start, 7 * 300), None, stand_in, GRID);
        assert_eq!(jumped.grid_position, [36, 17]);
        assert_eq!(jumped.color, corner.color);
        let tiny = motion.cursor_at(after(start, 7 * 300), Some(cursor(1, 0)), stand_in, [2, 1]);
        assert_eq!(tiny.grid_position, [0, 0]);
    }

    #[test]
    fn shaders_see_a_moving_cursor_until_the_motion_ends() {
        let mut state = ShaderUniformState::new();
        state.set_cursor_moving(true);
        assert_eq!(state.uniforms().cursor_visible, 1);
        state.set_cursor_moving(false);
        assert_eq!(state.uniforms().cursor_visible, 0);
    }

    #[test]
    fn shaders_read_each_hop_as_a_cursor_change_and_the_real_cursor_after_the_motion() {
        let start = Instant::now();
        let mut state = ShaderUniformState::new();
        let real = cursor(5, 3);
        state.update_for_frame(start, surface(), Some(real));
        let mut motion = CursorMotion::new(start);
        let mut frame = |state: &mut ShaderUniformState, milliseconds| {
            let now = after(start, milliseconds);
            let shown = motion.cursor_at(now, Some(real), real_stand_in(), GRID);
            state.update_for_frame(now, surface(), Some(shown));
        };

        frame(&mut state, 16);
        let uniforms = state.uniforms();
        assert_eq!(uniforms.current_cursor, rectangle(5, 3));
        assert_eq!(uniforms.cursor_change_time, 0.0);

        frame(&mut state, 310);
        let uniforms = state.uniforms();
        assert_eq!(
            (uniforms.previous_cursor, uniforms.current_cursor),
            (rectangle(5, 3), rectangle(6, 3))
        );
        assert_eq!(uniforms.cursor_change_time, 0.31);

        frame(&mut state, 450);
        assert_eq!(state.uniforms().cursor_change_time, 0.31);

        frame(&mut state, 1210);
        let uniforms = state.uniforms();
        assert_eq!(
            (uniforms.previous_cursor, uniforms.current_cursor),
            (rectangle(6, 3), rectangle(5, 5))
        );
        assert_eq!(uniforms.cursor_change_time, 1.21);

        // Turned off, the shaders read the drawn cursor again.
        state.update_for_frame(after(start, 1300), surface(), Some(real));
        let uniforms = state.uniforms();
        assert_eq!(
            (uniforms.previous_cursor, uniforms.current_cursor),
            (rectangle(5, 5), rectangle(5, 3))
        );
        assert_eq!(uniforms.cursor_change_time, 1.3);
    }
}
