//! Pure terminal pointer gestures and SGR mouse-protocol calculations.

/// A mouse button in an SGR report. Codes 64 and 65 represent wheel movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    WheelUp,
    WheelDown,
}

impl MouseButton {
    fn code(self) -> u16 {
        match self {
            Self::Left => 0,
            Self::WheelUp => 64,
            Self::WheelDown => 65,
        }
    }
}

/// The terminal host's pixel rect, used to map a touch point to a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Encodes an SGR mouse report with 1-based coordinates.
pub fn sgr_mouse(button: MouseButton, col: u16, row: u16, press: bool) -> Vec<u8> {
    let fin = if press { 'M' } else { 'm' };
    format!("\x1b[<{};{};{}{}", button.code(), col, row, fin).into_bytes()
}

/// Maps a viewport point to a 1-based terminal cell, clamped to the grid.
///
/// Degenerate rectangles and grids return `(1, 1)`.
pub fn touch_to_cell(x: f64, y: f64, rect: CellRect, cols: u16, rows: u16) -> (u16, u16) {
    if cols == 0 || rows == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return (1, 1);
    }
    let cell_w = rect.width / f64::from(cols);
    let cell_h = rect.height / f64::from(rows);
    let col = axis_to_cell(x, rect.left, cell_w, cols);
    let row = axis_to_cell(y, rect.top, cell_h, rows);
    (col, row)
}

fn axis_to_cell(pos: f64, origin: f64, cell_px: f64, max: u16) -> u16 {
    let raw = ((pos - origin) / cell_px).floor() + 1.0;
    let clamped = if raw.is_finite() { raw } else { 1.0 }.clamp(1.0, f64::from(max));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and clamped into the u16 terminal grid range"
    )]
    let cell = clamped as u16;
    cell
}

/// A completed touch interaction on the terminal host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    Tap { x: f64, y: f64 },
    Scroll { dy: f64 },
    None,
}

/// Classifies a completed touch as a tap, two-finger scroll, or ignored gesture.
pub fn classify(fingers: usize, start: (f64, f64), end: (f64, f64), tap_px: f64) -> Gesture {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    match fingers {
        2 => Gesture::Scroll { dy },
        1 if dx.hypot(dy) <= tap_px => Gesture::Tap { x: end.0, y: end.1 },
        _ => Gesture::None,
    }
}

/// Converts a roller offset to `-1.0..=1.0`, with a center dead zone.
pub fn roller_velocity(offset_px: f64, track_half_px: f64, deadzone_px: f64) -> f64 {
    if track_half_px <= 0.0 {
        return 0.0;
    }
    let mag = offset_px.abs();
    if mag <= deadzone_px {
        return 0.0;
    }
    let usable = (track_half_px - deadzone_px).max(f64::EPSILON);
    ((mag - deadzone_px) / usable)
        .clamp(0.0, 1.0)
        .copysign(offset_px)
}

/// Converts velocity to whole wheel ticks while preserving the fractional remainder.
pub fn velocity_to_ticks(
    velocity: f64,
    max_ticks_per_sec: f64,
    frame_ms: f64,
    acc: &mut f64,
) -> i32 {
    *acc += velocity * max_ticks_per_sec * (frame_ms / 1000.0);
    let whole = acc.trunc();
    *acc -= whole;
    let clamped = whole.clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "wheel tick count is truncated intentionally after carrying the fractional remainder"
    )]
    let ticks = clamped as i32;
    ticks
}

/// Local scrollback lines per wheel tick when mouse reporting is disabled.
pub const LINES_PER_WHEEL_TICK: i32 = 3;

/// Whether the foreground program has enabled mouse reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseTracking {
    Active,
    Inactive,
}

impl MouseTracking {
    /// Reports whether touch input should emit SGR mouse sequences.
    pub fn reports_enabled(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Signed wheel ticks: negative moves toward older content, positive toward newer content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WheelTicks(pub i32);

impl WheelTicks {
    pub fn is_idle(self) -> bool {
        self.0 == 0
    }

    /// The scroll button this delta maps to.
    pub fn button(self) -> MouseButton {
        if self.0 < 0 {
            MouseButton::WheelUp
        } else {
            MouseButton::WheelDown
        }
    }

    /// Returns the direction-independent report count.
    pub fn magnitude(self) -> u32 {
        self.0.unsigned_abs()
    }

    /// Converts the ticks to local scrollback lines.
    pub fn scrollback_lines(self) -> i32 {
        self.0 * LINES_PER_WHEEL_TICK
    }
}

/// What a wheel delta should do, given the live tracking state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WheelAction {
    /// Emit SGR wheel reports.
    Report(WheelTicks),
    /// Scroll local history by the signed line count.
    Scrollback(i32),
    /// Ignore a zero delta.
    Idle,
}

/// Selects SGR reporting or local scrollback from the current mouse mode.
pub fn wheel_action(tracking: MouseTracking, ticks: WheelTicks) -> WheelAction {
    if ticks.is_idle() {
        WheelAction::Idle
    } else if tracking.reports_enabled() {
        WheelAction::Report(ticks)
    } else {
        WheelAction::Scrollback(ticks.scrollback_lines())
    }
}

/// Returns the 1-based center cell, clamped for a degenerate grid.
pub fn grid_center(cols: u16, rows: u16) -> (u16, u16) {
    ((cols / 2).max(1), (rows / 2).max(1))
}

/// Encodes one wheel report targeting the grid center.
pub fn wheel_report_bytes(ticks: WheelTicks, cols: u16, rows: u16) -> Vec<u8> {
    let (col, row) = grid_center(cols, rows);
    sgr_mouse(ticks.button(), col, row, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_left_click_press_and_release() {
        assert_eq!(
            sgr_mouse(MouseButton::Left, 3, 7, true),
            b"\x1b[<0;3;7M".to_vec()
        );
        assert_eq!(
            sgr_mouse(MouseButton::Left, 3, 7, false),
            b"\x1b[<0;3;7m".to_vec()
        );
    }

    #[test]
    fn sgr_wheel_up_and_down_buttons() {
        assert_eq!(
            sgr_mouse(MouseButton::WheelUp, 1, 1, true),
            b"\x1b[<64;1;1M".to_vec()
        );
        assert_eq!(
            sgr_mouse(MouseButton::WheelDown, 1, 1, true),
            b"\x1b[<65;1;1M".to_vec()
        );
    }

    #[test]
    fn touch_maps_to_one_based_cell() {
        let rect = CellRect {
            left: 0.0,
            top: 0.0,
            width: 100.0,
            height: 40.0,
        };
        assert_eq!(touch_to_cell(25.0, 15.0, rect, 10, 4), (3, 2));
        assert_eq!(touch_to_cell(0.0, 0.0, rect, 10, 4), (1, 1));
    }

    #[test]
    fn touch_clamps_out_of_bounds_and_offset_rect() {
        let rect = CellRect {
            left: 50.0,
            top: 20.0,
            width: 100.0,
            height: 40.0,
        };
        assert_eq!(touch_to_cell(9_999.0, 9_999.0, rect, 10, 4), (10, 4));
        assert_eq!(touch_to_cell(-9_999.0, -9_999.0, rect, 10, 4), (1, 1));
        assert_eq!(touch_to_cell(60.0, 25.0, rect, 10, 4), (2, 1));
    }

    #[test]
    fn touch_to_cell_is_safe_for_degenerate_grid() {
        let rect = CellRect {
            left: 0.0,
            top: 0.0,
            width: 0.0,
            height: 0.0,
        };
        assert_eq!(touch_to_cell(5.0, 5.0, rect, 0, 0), (1, 1));
    }

    #[test]
    fn mouse_tracking_reports_enabled_only_when_active() {
        assert!(MouseTracking::Active.reports_enabled());
        assert!(!MouseTracking::Inactive.reports_enabled());
    }

    #[test]
    fn wheel_ticks_direction_magnitude_and_scrollback() {
        assert_eq!(WheelTicks(-2).button(), MouseButton::WheelUp);
        assert_eq!(WheelTicks(3).button(), MouseButton::WheelDown);
        assert_eq!(WheelTicks(-2).magnitude(), 2);
        assert!(WheelTicks(0).is_idle());
        assert_eq!(WheelTicks(-2).scrollback_lines(), -2 * LINES_PER_WHEEL_TICK);
    }

    #[test]
    fn wheel_action_idle_reports_or_scrolls() {
        assert_eq!(
            wheel_action(MouseTracking::Active, WheelTicks(0)),
            WheelAction::Idle
        );
        assert_eq!(
            wheel_action(MouseTracking::Active, WheelTicks(3)),
            WheelAction::Report(WheelTicks(3))
        );
        assert_eq!(
            wheel_action(MouseTracking::Inactive, WheelTicks(-2)),
            WheelAction::Scrollback(-2 * LINES_PER_WHEEL_TICK)
        );
    }

    #[test]
    fn grid_center_is_the_clamped_midpoint() {
        assert_eq!(grid_center(120, 30), (60, 15));
        assert_eq!(grid_center(0, 0), (1, 1)); // degenerate grid never yields 0
    }

    #[test]
    fn wheel_report_bytes_encode_direction_at_the_centre() {
        assert_eq!(
            wheel_report_bytes(WheelTicks(1), 120, 30),
            sgr_mouse(MouseButton::WheelDown, 60, 15, true)
        );
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    #[test]
    fn one_finger_small_move_is_tap() {
        assert_eq!(
            classify(1, (10.0, 10.0), (13.0, 12.0), 8.0),
            Gesture::Tap { x: 13.0, y: 12.0 }
        );
    }

    #[test]
    fn one_finger_large_move_is_none() {
        assert_eq!(classify(1, (10.0, 10.0), (60.0, 80.0), 8.0), Gesture::None);
    }

    #[test]
    fn two_fingers_is_scroll_with_dy() {
        assert_eq!(
            classify(2, (10.0, 100.0), (12.0, 40.0), 8.0),
            Gesture::Scroll { dy: -60.0 }
        );
    }

    #[test]
    fn roller_velocity_deadzone_sign_and_clamp() {
        assert_close(roller_velocity(3.0, 100.0, 8.0), 0.0); // inside deadzone
        assert_close(roller_velocity(100.0, 100.0, 8.0), 1.0); // full down
        assert_close(roller_velocity(-100.0, 100.0, 8.0), -1.0); // full up
        assert_close(roller_velocity(54.0, 100.0, 8.0), 0.5); // halfway past deadzone
        assert_close(roller_velocity(5.0, 0.0, 8.0), 0.0); // degenerate track
    }

    #[test]
    fn velocity_to_ticks_accumulates_remainder() {
        let mut acc = 0.0;
        // Each nonzero call contributes half a tick; zero velocity does not consume the remainder.
        assert_eq!(velocity_to_ticks(0.5, 10.0, 100.0, &mut acc), 0);
        assert_eq!(velocity_to_ticks(0.5, 10.0, 100.0, &mut acc), 1);
        assert_eq!(velocity_to_ticks(0.0, 10.0, 100.0, &mut acc), 0);
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }
}
