use super::terminal_tabs::TerminalTabDirection;

const SWIPE_DISTANCE_PX_MIN: f64 = 48.0;
const SWIPE_HORIZONTAL_DOMINANCE_MIN: f64 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views::terminal) struct TerminalSwipeTouch {
    identifier: i32,
    x_px: f64,
    y_px: f64,
}

impl TerminalSwipeTouch {
    pub(in crate::views::terminal) fn new(identifier: i32, x_px: f64, y_px: f64) -> Option<Self> {
        (x_px.is_finite() && y_px.is_finite()).then_some(Self {
            identifier,
            x_px,
            y_px,
        })
    }
}

#[derive(Debug, Default)]
pub(in crate::views::terminal) struct TerminalSwipeGesture {
    start: Option<TerminalSwipeTouch>,
}

impl TerminalSwipeGesture {
    pub(in crate::views::terminal) fn begin(&mut self, touch: Option<TerminalSwipeTouch>) {
        self.start = touch;
    }

    pub(in crate::views::terminal) fn update(&mut self, touch: Option<TerminalSwipeTouch>) {
        let Some(start) = self.start else {
            return;
        };
        if touch.is_none_or(|touch| touch.identifier != start.identifier) {
            self.cancel();
        }
    }

    pub(in crate::views::terminal) fn finish(
        &mut self,
        touch: Option<TerminalSwipeTouch>,
    ) -> Option<TerminalTabDirection> {
        let start = self.start.take()?;
        let end = touch.filter(|touch| touch.identifier == start.identifier)?;
        let horizontal_delta_px = end.x_px - start.x_px;
        let vertical_delta_px = end.y_px - start.y_px;
        let horizontal_distance_px = horizontal_delta_px.abs();
        if horizontal_distance_px < SWIPE_DISTANCE_PX_MIN
            || horizontal_distance_px < vertical_delta_px.abs() * SWIPE_HORIZONTAL_DOMINANCE_MIN
        {
            return None;
        }
        Some(if horizontal_delta_px < 0.0 {
            TerminalTabDirection::Next
        } else {
            TerminalTabDirection::Previous
        })
    }

    pub(in crate::views::terminal) fn cancel(&mut self) {
        self.start = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(identifier: i32, x_px: f64, y_px: f64) -> TerminalSwipeTouch {
        TerminalSwipeTouch::new(identifier, x_px, y_px).expect("finite touch")
    }

    #[test]
    fn horizontal_swipes_select_the_matching_tab_direction() {
        let mut gesture = TerminalSwipeGesture::default();
        gesture.begin(Some(touch(1, 120.0, 80.0)));
        assert_eq!(
            gesture.finish(Some(touch(1, 60.0, 84.0))),
            Some(TerminalTabDirection::Next)
        );

        gesture.begin(Some(touch(2, 60.0, 80.0)));
        assert_eq!(
            gesture.finish(Some(touch(2, 120.0, 76.0))),
            Some(TerminalTabDirection::Previous)
        );
    }

    #[test]
    fn short_and_vertical_drags_do_not_navigate() {
        let mut gesture = TerminalSwipeGesture::default();
        gesture.begin(Some(touch(1, 100.0, 100.0)));
        assert_eq!(gesture.finish(Some(touch(1, 60.0, 100.0))), None);

        gesture.begin(Some(touch(1, 100.0, 100.0)));
        assert_eq!(gesture.finish(Some(touch(1, 40.0, 160.0))), None);
    }

    #[test]
    fn changed_touch_identity_and_cancellation_discard_the_gesture() {
        let mut gesture = TerminalSwipeGesture::default();
        gesture.begin(Some(touch(1, 120.0, 80.0)));
        gesture.update(Some(touch(2, 100.0, 80.0)));
        assert_eq!(gesture.finish(Some(touch(1, 20.0, 80.0))), None);

        gesture.begin(Some(touch(1, 120.0, 80.0)));
        gesture.cancel();
        assert_eq!(gesture.finish(Some(touch(1, 20.0, 80.0))), None);
    }

    #[test]
    fn non_finite_touch_coordinates_are_rejected() {
        assert_eq!(TerminalSwipeTouch::new(1, f64::NAN, 0.0), None);
        assert_eq!(TerminalSwipeTouch::new(1, 0.0, f64::INFINITY), None);
    }
}
