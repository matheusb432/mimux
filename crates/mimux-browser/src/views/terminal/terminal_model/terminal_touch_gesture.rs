use std::mem;

use super::terminal_tabs::TerminalTabDirection;

pub(in crate::views::terminal) const TERMINAL_TOUCH_HOLD_DURATION_MS: u32 = 500;

const TOUCH_MOVEMENT_PX_MAX: i64 = 10;
const SWIPE_DISTANCE_PX_MIN: i64 = 48;
const SCROLL_DISTANCE_PX_PER_TICK: i64 = 24;
const AXIS_DOMINANCE_NUMERATOR: i64 = 5;
const AXIS_DOMINANCE_DENOMINATOR: i64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) struct TerminalTouchPoint {
    pointer_id: i32,
    x_px: i32,
    y_px: i32,
}

impl TerminalTouchPoint {
    pub(in crate::views::terminal) const fn new(pointer_id: i32, x_px: i32, y_px: i32) -> Self {
        Self {
            pointer_id,
            x_px,
            y_px,
        }
    }

    pub(in crate::views::terminal) const fn x_px(self) -> i32 {
        self.x_px
    }

    pub(in crate::views::terminal) const fn y_px(self) -> i32 {
        self.y_px
    }

    fn delta_from(self, start: Self) -> TerminalTouchDelta {
        TerminalTouchDelta {
            x_px: i64::from(self.x_px) - i64::from(start.x_px),
            y_px: i64::from(self.y_px) - i64::from(start.y_px),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum TerminalTouchGestureAction {
    FocusKeyboard,
    Scroll(i32),
    EndScroll,
    Navigate(TerminalTabDirection),
    StartSwipe(i32),
    UpdateSwipe(i32),
    FinishSwipe(i32),
    CancelSwipe,
    BeginSelection {
        pointer_id: i32,
        anchor: TerminalTouchPoint,
        focus: TerminalTouchPoint,
    },
    AdjustSelection {
        pointer_id: i32,
        start: TerminalTouchPoint,
        focus: TerminalTouchPoint,
    },
    UpdateSelection {
        pointer_id: i32,
        focus: TerminalTouchPoint,
    },
    FinishSelection {
        pointer_id: i32,
        focus: TerminalTouchPoint,
    },
    CancelSelectionDrag(i32),
}

#[derive(Debug, Default)]
pub(in crate::views::terminal) struct TerminalTouchGesture {
    state: TerminalTouchState,
}

impl TerminalTouchGesture {
    pub(in crate::views::terminal) fn pointer_down(
        &mut self,
        point: TerminalTouchPoint,
        selection_active: bool,
    ) -> Option<TerminalTouchGestureAction> {
        let state = mem::take(&mut self.state);
        let (state, action) = match state {
            TerminalTouchState::Idle => {
                let (one, action) = OneTouchGesture::new(point, selection_active);
                (TerminalTouchState::One(one), action)
            }
            TerminalTouchState::One(one) if one.pointer_id() == point.pointer_id => {
                (TerminalTouchState::One(one), None)
            }
            TerminalTouchState::One(one) => (
                TerminalTouchState::Suppressed { pointers_active: 2 },
                one.cancel_action(),
            ),
            TerminalTouchState::Suppressed { pointers_active } => (
                TerminalTouchState::Suppressed {
                    pointers_active: pointers_active.saturating_add(1),
                },
                None,
            ),
        };
        self.state = state;
        action
    }

    pub(in crate::views::terminal) fn pointer_move(
        &mut self,
        point: TerminalTouchPoint,
    ) -> Option<TerminalTouchGestureAction> {
        match &mut self.state {
            TerminalTouchState::One(one) => one.move_to(point),
            TerminalTouchState::Idle | TerminalTouchState::Suppressed { .. } => None,
        }
    }

    pub(in crate::views::terminal) fn pointer_up(
        &mut self,
        point: TerminalTouchPoint,
    ) -> Option<TerminalTouchGestureAction> {
        self.release_pointer(point.pointer_id, |one| one.finish(point))
    }

    pub(in crate::views::terminal) fn pointer_cancel(
        &mut self,
        pointer_id: i32,
    ) -> Option<TerminalTouchGestureAction> {
        self.release_pointer(pointer_id, OneTouchGesture::cancel_action)
    }

    fn release_pointer(
        &mut self,
        pointer_id: i32,
        end: impl FnOnce(OneTouchGesture) -> Option<TerminalTouchGestureAction>,
    ) -> Option<TerminalTouchGestureAction> {
        let state = mem::take(&mut self.state);
        let (state, action) = match state {
            TerminalTouchState::One(one) if one.pointer_id() == pointer_id => {
                (TerminalTouchState::Idle, end(one))
            }
            TerminalTouchState::One(one) => (TerminalTouchState::One(one), None),
            TerminalTouchState::Suppressed { pointers_active } => {
                (suppressed_after_pointer_release(pointers_active), None)
            }
            TerminalTouchState::Idle => (TerminalTouchState::Idle, None),
        };
        self.state = state;
        action
    }

    pub(in crate::views::terminal) fn hold(
        &mut self,
        pointer_id: i32,
    ) -> Option<TerminalTouchGestureAction> {
        let TerminalTouchState::One(one) = &mut self.state else {
            return None;
        };
        one.hold(pointer_id)
    }

    pub(in crate::views::terminal) fn hold_pointer_id(&self) -> Option<i32> {
        let TerminalTouchState::One(one) = &self.state else {
            return None;
        };
        one.hold_pointer_id()
    }

    pub(in crate::views::terminal) fn cancel_all(&mut self) -> Option<TerminalTouchGestureAction> {
        match mem::take(&mut self.state) {
            TerminalTouchState::One(one) => one.cancel_action(),
            TerminalTouchState::Idle | TerminalTouchState::Suppressed { .. } => None,
        }
    }
}

#[derive(Debug, Default)]
enum TerminalTouchState {
    #[default]
    Idle,
    One(OneTouchGesture),
    Suppressed {
        pointers_active: u8,
    },
}

fn suppressed_after_pointer_release(pointers_active: u8) -> TerminalTouchState {
    match pointers_active.saturating_sub(1) {
        0 => TerminalTouchState::Idle,
        pointers_active => TerminalTouchState::Suppressed { pointers_active },
    }
}

#[derive(Debug)]
struct OneTouchGesture {
    start: TerminalTouchPoint,
    current: TerminalTouchPoint,
    mode: OneTouchMode,
}

impl OneTouchGesture {
    /// While selecting, every touch grabs the nearest endpoint at once, so lifting a finger or a
    /// small correction never dismisses the selection.
    fn new(
        point: TerminalTouchPoint,
        selection_active: bool,
    ) -> (Self, Option<TerminalTouchGestureAction>) {
        let (mode, action) = if selection_active {
            (
                OneTouchMode::Selecting,
                Some(TerminalTouchGestureAction::AdjustSelection {
                    pointer_id: point.pointer_id,
                    start: point,
                    focus: point,
                }),
            )
        } else {
            (
                OneTouchMode::Pending {
                    hold_eligible: true,
                },
                None,
            )
        };
        (
            Self {
                start: point,
                current: point,
                mode,
            },
            action,
        )
    }

    fn pointer_id(&self) -> i32 {
        self.current.pointer_id
    }

    fn horizontal_displacement_px(&self) -> i32 {
        self.current.x_px.saturating_sub(self.start.x_px)
    }

    fn move_to(&mut self, point: TerminalTouchPoint) -> Option<TerminalTouchGestureAction> {
        if self.pointer_id() != point.pointer_id {
            return None;
        }
        let previous = self.current;
        self.current = point;
        let mode = mem::replace(&mut self.mode, OneTouchMode::Horizontal);
        let (mode, action) = match mode {
            OneTouchMode::Pending { hold_eligible }
                if !movement_exceeds_hold_tolerance(self.start, self.current) =>
            {
                (OneTouchMode::Pending { hold_eligible }, None)
            }
            OneTouchMode::Pending { .. } => {
                match dominant_axis(self.current.delta_from(self.start)) {
                    Some(TerminalTouchAxis::Horizontal) => (
                        OneTouchMode::Horizontal,
                        Some(TerminalTouchGestureAction::StartSwipe(
                            self.horizontal_displacement_px(),
                        )),
                    ),
                    Some(TerminalTouchAxis::Vertical) => {
                        let mut distance_remainder_px = 0;
                        let ticks = scroll_ticks(
                            self.current.delta_from(self.start).y_px,
                            &mut distance_remainder_px,
                        );
                        (
                            OneTouchMode::Vertical {
                                distance_remainder_px,
                            },
                            Some(TerminalTouchGestureAction::Scroll(ticks)),
                        )
                    }
                    None => (
                        OneTouchMode::Pending {
                            hold_eligible: false,
                        },
                        None,
                    ),
                }
            }
            OneTouchMode::Horizontal => (
                OneTouchMode::Horizontal,
                Some(TerminalTouchGestureAction::UpdateSwipe(
                    self.horizontal_displacement_px(),
                )),
            ),
            OneTouchMode::Vertical {
                mut distance_remainder_px,
            } => {
                let ticks = scroll_ticks(
                    self.current.delta_from(previous).y_px,
                    &mut distance_remainder_px,
                );
                (
                    OneTouchMode::Vertical {
                        distance_remainder_px,
                    },
                    Some(TerminalTouchGestureAction::Scroll(ticks)),
                )
            }
            OneTouchMode::Selecting => (
                OneTouchMode::Selecting,
                Some(TerminalTouchGestureAction::UpdateSelection {
                    pointer_id: point.pointer_id,
                    focus: point,
                }),
            ),
        };
        self.mode = mode;
        action
    }

    fn finish(mut self, point: TerminalTouchPoint) -> Option<TerminalTouchGestureAction> {
        self.current = point;
        match self.mode {
            OneTouchMode::Pending { .. }
                if !movement_exceeds_hold_tolerance(self.start, self.current) =>
            {
                Some(TerminalTouchGestureAction::FocusKeyboard)
            }
            OneTouchMode::Pending { .. } => session_navigation(self.start, self.current),
            OneTouchMode::Horizontal => Some(TerminalTouchGestureAction::FinishSwipe(
                self.horizontal_displacement_px(),
            )),
            OneTouchMode::Vertical { .. } => Some(TerminalTouchGestureAction::EndScroll),
            OneTouchMode::Selecting => Some(TerminalTouchGestureAction::FinishSelection {
                pointer_id: point.pointer_id,
                focus: point,
            }),
        }
    }

    fn hold(&mut self, pointer_id: i32) -> Option<TerminalTouchGestureAction> {
        if self.pointer_id() != pointer_id
            || self.hold_pointer_id().is_none()
            || movement_exceeds_hold_tolerance(self.start, self.current)
        {
            return None;
        }
        self.mode = OneTouchMode::Selecting;
        Some(TerminalTouchGestureAction::BeginSelection {
            pointer_id,
            anchor: self.current,
            focus: self.current,
        })
    }

    fn hold_pointer_id(&self) -> Option<i32> {
        matches!(
            self.mode,
            OneTouchMode::Pending {
                hold_eligible: true,
            }
        )
        .then_some(self.pointer_id())
    }

    fn cancel_action(self) -> Option<TerminalTouchGestureAction> {
        match self.mode {
            OneTouchMode::Vertical { .. } => Some(TerminalTouchGestureAction::EndScroll),
            OneTouchMode::Selecting => Some(TerminalTouchGestureAction::CancelSelectionDrag(
                self.pointer_id(),
            )),
            OneTouchMode::Pending { .. } => None,
            OneTouchMode::Horizontal => Some(TerminalTouchGestureAction::CancelSwipe),
        }
    }
}

#[derive(Debug)]
enum OneTouchMode {
    Pending { hold_eligible: bool },
    Horizontal,
    Vertical { distance_remainder_px: i64 },
    Selecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TerminalTouchDelta {
    x_px: i64,
    y_px: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalTouchAxis {
    Horizontal,
    Vertical,
}

fn movement_exceeds_hold_tolerance(start: TerminalTouchPoint, current: TerminalTouchPoint) -> bool {
    movement_exceeds_tolerance(current.delta_from(start), TOUCH_MOVEMENT_PX_MAX)
}

fn movement_exceeds_tolerance(delta: TerminalTouchDelta, tolerance_px: i64) -> bool {
    let horizontal = i128::from(delta.x_px);
    let vertical = i128::from(delta.y_px);
    let tolerance = i128::from(tolerance_px);
    horizontal * horizontal + vertical * vertical > tolerance * tolerance
}

fn dominant_axis(delta: TerminalTouchDelta) -> Option<TerminalTouchAxis> {
    let horizontal = delta.x_px.abs();
    let vertical = delta.y_px.abs();
    if horizontal * AXIS_DOMINANCE_DENOMINATOR >= vertical * AXIS_DOMINANCE_NUMERATOR {
        return Some(TerminalTouchAxis::Horizontal);
    }
    (vertical * AXIS_DOMINANCE_DENOMINATOR >= horizontal * AXIS_DOMINANCE_NUMERATOR)
        .then_some(TerminalTouchAxis::Vertical)
}

fn session_navigation(
    start: TerminalTouchPoint,
    current: TerminalTouchPoint,
) -> Option<TerminalTouchGestureAction> {
    let delta = current.delta_from(start);
    (dominant_axis(delta) == Some(TerminalTouchAxis::Horizontal)
        && delta.x_px.abs() >= SWIPE_DISTANCE_PX_MIN)
        .then(|| TerminalTouchGestureAction::Navigate(direction_for_delta(delta.x_px)))
}

fn direction_for_delta(delta_px: i64) -> TerminalTabDirection {
    if delta_px < 0 {
        TerminalTabDirection::Next
    } else {
        TerminalTabDirection::Previous
    }
}

fn scroll_ticks(finger_delta_y_px: i64, distance_remainder_px: &mut i64) -> i32 {
    *distance_remainder_px = distance_remainder_px.saturating_sub(finger_delta_y_px);
    let ticks = *distance_remainder_px / SCROLL_DISTANCE_PX_PER_TICK;
    *distance_remainder_px %= SCROLL_DISTANCE_PX_PER_TICK;
    i32::try_from(ticks).unwrap_or_else(|_| {
        if ticks.is_negative() {
            i32::MIN
        } else {
            i32::MAX
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(pointer_id: i32, x_px: i32, y_px: i32) -> TerminalTouchPoint {
        TerminalTouchPoint::new(pointer_id, x_px, y_px)
    }

    #[test]
    fn tap_focuses_and_ten_pixel_drift_remains_hold_eligible() {
        let mut gesture = TerminalTouchGesture::default();
        assert_eq!(gesture.pointer_down(point(1, 100, 100), false), None);
        assert_eq!(gesture.hold_pointer_id(), Some(1));
        assert_eq!(gesture.pointer_move(point(1, 106, 108)), None);
        assert_eq!(gesture.hold_pointer_id(), Some(1));
        assert_eq!(
            gesture.pointer_up(point(1, 106, 108)),
            Some(TerminalTouchGestureAction::FocusKeyboard)
        );
    }

    #[test]
    fn hold_begins_updates_and_finishes_selection() {
        let mut gesture = TerminalTouchGesture::default();
        gesture.pointer_down(point(7, 20, 30), false);
        assert_eq!(
            gesture.hold(7),
            Some(TerminalTouchGestureAction::BeginSelection {
                pointer_id: 7,
                anchor: point(7, 20, 30),
                focus: point(7, 20, 30),
            })
        );
        assert_eq!(
            gesture.pointer_move(point(7, 50, 60)),
            Some(TerminalTouchGestureAction::UpdateSelection {
                pointer_id: 7,
                focus: point(7, 50, 60),
            })
        );
        assert_eq!(
            gesture.pointer_up(point(7, 70, 80)),
            Some(TerminalTouchGestureAction::FinishSelection {
                pointer_id: 7,
                focus: point(7, 70, 80),
            })
        );
    }

    #[test]
    fn vertical_drag_scrolls_in_native_direction_and_stops_on_release() {
        let mut gesture = TerminalTouchGesture::default();
        gesture.pointer_down(point(1, 100, 100), false);
        assert_eq!(
            gesture.pointer_move(point(1, 100, 76)),
            Some(TerminalTouchGestureAction::Scroll(1))
        );
        assert_eq!(
            gesture.pointer_move(point(1, 100, 52)),
            Some(TerminalTouchGestureAction::Scroll(1))
        );
        assert_eq!(
            gesture.pointer_up(point(1, 100, 52)),
            Some(TerminalTouchGestureAction::EndScroll)
        );

        gesture.pointer_down(point(2, 100, 100), false);
        assert_eq!(
            gesture.pointer_move(point(2, 100, 148)),
            Some(TerminalTouchGestureAction::Scroll(-2))
        );
    }

    #[test]
    fn horizontal_axis_lock_preserves_session_navigation() {
        let mut gesture = TerminalTouchGesture::default();
        gesture.pointer_down(point(1, 120, 80), false);
        assert_eq!(
            gesture.pointer_move(point(1, 100, 84)),
            Some(TerminalTouchGestureAction::StartSwipe(-20))
        );
        assert_eq!(gesture.hold_pointer_id(), None);
        assert_eq!(
            gesture.pointer_move(point(1, 60, 160)),
            Some(TerminalTouchGestureAction::UpdateSwipe(-60))
        );
        assert_eq!(
            gesture.pointer_up(point(1, 40, 200)),
            Some(TerminalTouchGestureAction::FinishSwipe(-80))
        );
    }

    #[test]
    fn adding_a_finger_after_scroll_lock_ends_and_suppresses_the_gesture() {
        let mut gesture = TerminalTouchGesture::default();
        gesture.pointer_down(point(1, 100, 140), false);
        assert_eq!(
            gesture.pointer_move(point(1, 100, 90)),
            Some(TerminalTouchGestureAction::Scroll(2))
        );
        assert_eq!(
            gesture.pointer_down(point(2, 120, 90), false),
            Some(TerminalTouchGestureAction::EndScroll)
        );
        assert_eq!(gesture.pointer_move(point(1, 100, 20)), None);
        assert_eq!(gesture.pointer_move(point(2, 120, 20)), None);
        assert_eq!(gesture.pointer_up(point(1, 100, 20)), None);
        assert_eq!(gesture.pointer_up(point(2, 120, 20)), None);
    }

    #[test]
    fn selection_mode_touches_adjust_at_once_and_never_dismiss() {
        let mut gesture = TerminalTouchGesture::default();
        assert_eq!(
            gesture.pointer_down(point(1, 20, 30), true),
            Some(TerminalTouchGestureAction::AdjustSelection {
                pointer_id: 1,
                start: point(1, 20, 30),
                focus: point(1, 20, 30),
            })
        );
        assert_eq!(gesture.hold_pointer_id(), None);
        assert_eq!(
            gesture.pointer_up(point(1, 22, 32)),
            Some(TerminalTouchGestureAction::FinishSelection {
                pointer_id: 1,
                focus: point(1, 22, 32),
            })
        );

        gesture.pointer_down(point(2, 20, 30), true);
        assert_eq!(
            gesture.pointer_move(point(2, 24, 30)),
            Some(TerminalTouchGestureAction::UpdateSelection {
                pointer_id: 2,
                focus: point(2, 24, 30),
            })
        );
        assert_eq!(
            gesture.pointer_down(point(3, 80, 30), true),
            Some(TerminalTouchGestureAction::CancelSelectionDrag(2))
        );
    }

    #[test]
    fn cancellation_ends_active_scroll_and_selection_drag() {
        let mut gesture = TerminalTouchGesture::default();
        gesture.pointer_down(point(1, 100, 100), false);
        gesture.pointer_move(point(1, 100, 50));
        assert_eq!(
            gesture.pointer_cancel(1),
            Some(TerminalTouchGestureAction::EndScroll)
        );

        gesture.pointer_down(point(2, 20, 30), false);
        gesture.hold(2);
        assert_eq!(
            gesture.cancel_all(),
            Some(TerminalTouchGestureAction::CancelSelectionDrag(2))
        );
    }
}
