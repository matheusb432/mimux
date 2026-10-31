//! Content zoom inside one scroller.
//!
//! The document disables browser page zoom because it breaks the fixed-height
//! layout and keyboard tracking, so content that benefits from magnification
//! zooms itself from two-finger pinches, double taps, and Ctrl+wheel steps.

use leptos::{html, prelude::*};
use leptos_use_event_listener::{UseEventListenerOptions, use_event_listener_with_options};
use num_traits::ToPrimitive as _;

const DOUBLE_TAP_INTERVAL_MS_MAX: f64 = 300.0;
const TAP_DURATION_MS_MAX: f64 = 250.0;
const TAP_SLOP_PX_MAX: f64 = 12.0;
const DOUBLE_TAP_DISTANCE_PX_MAX: f64 = 32.0;
const PINCH_DISTANCE_PX_MIN: f64 = 8.0;
const WHEEL_DELTA_PX_MAX: f64 = 50.0;
const WHEEL_ZOOM_PER_PX: f64 = 0.01;
const WHEEL_LINE_PX: f64 = 16.0;

/// A point relative to the zooming scroller's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ZoomFocus {
    pub(crate) x_px: f64,
    pub(crate) y_px: f64,
}

impl ZoomFocus {
    fn midpoint(self, other: Self) -> Self {
        Self {
            x_px: f64::midpoint(self.x_px, other.x_px),
            y_px: f64::midpoint(self.y_px, other.y_px),
        }
    }

    fn distance_px(self, other: Self) -> f64 {
        (self.x_px - other.x_px).hypot(self.y_px - other.y_px)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ZoomGesture {
    /// Two fingers touched down; later pinch ratios compare against this moment.
    PinchStarted,
    Pinched {
        ratio_from_start: f64,
        focus: ZoomFocus,
    },
    /// Fewer than two fingers remain, or the browser cancelled the touches.
    PinchEnded,
    /// One Ctrl+wheel or trackpad pinch step.
    Stepped {
        ratio: f64,
        focus: ZoomFocus,
    },
    DoubleTapped {
        focus: ZoomFocus,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Tap {
    focus: ZoomFocus,
    time_ms: f64,
}

/// Turns touch samples into zoom gestures.
#[derive(Debug, Default)]
struct ZoomGestureTracker {
    pinch_distance_px_start: Option<f64>,
    tap_candidate: Option<Tap>,
    tap_last: Option<Tap>,
    /// Lifting fingers after a pinch must not count as a tap.
    multi_touch_seen: bool,
}

impl ZoomGestureTracker {
    fn touch_start(&mut self, touches: &[ZoomFocus], time_ms: f64) -> Option<ZoomGesture> {
        match touches {
            [focus] => {
                self.multi_touch_seen = false;
                self.tap_candidate = Some(Tap {
                    focus: *focus,
                    time_ms,
                });
                None
            }
            [first, second] => {
                self.multi_touch_seen = true;
                self.tap_candidate = None;
                self.tap_last = None;
                let distance_px = first.distance_px(*second);
                self.pinch_distance_px_start =
                    (distance_px >= PINCH_DISTANCE_PX_MIN).then_some(distance_px);
                self.pinch_distance_px_start
                    .map(|_| ZoomGesture::PinchStarted)
            }
            _ => {
                self.multi_touch_seen = true;
                self.tap_candidate = None;
                self.pinch_distance_px_start = None;
                None
            }
        }
    }

    fn touch_move(&mut self, touches: &[ZoomFocus]) -> Option<ZoomGesture> {
        if let (Some(candidate), [focus]) = (self.tap_candidate, touches)
            && candidate.focus.distance_px(*focus) > TAP_SLOP_PX_MAX
        {
            self.tap_candidate = None;
            self.tap_last = None;
        }
        let distance_px_start = self.pinch_distance_px_start?;
        let [first, second] = touches else {
            return None;
        };
        Some(ZoomGesture::Pinched {
            ratio_from_start: first.distance_px(*second) / distance_px_start,
            focus: first.midpoint(*second),
        })
    }

    fn touch_end(&mut self, touches_remaining: usize, time_ms: f64) -> Option<ZoomGesture> {
        if touches_remaining < 2 && self.pinch_distance_px_start.take().is_some() {
            return Some(ZoomGesture::PinchEnded);
        }
        if touches_remaining > 0 || self.multi_touch_seen {
            self.tap_candidate = None;
            return None;
        }
        let tap = self
            .tap_candidate
            .take()
            .filter(|tap| time_ms - tap.time_ms <= TAP_DURATION_MS_MAX)?;
        match self.tap_last.take() {
            Some(last)
                if tap.time_ms - last.time_ms <= DOUBLE_TAP_INTERVAL_MS_MAX
                    && tap.focus.distance_px(last.focus) <= DOUBLE_TAP_DISTANCE_PX_MAX =>
            {
                Some(ZoomGesture::DoubleTapped { focus: tap.focus })
            }
            _ => {
                self.tap_last = Some(tap);
                None
            }
        }
    }

    fn touch_cancel(&mut self) -> Option<ZoomGesture> {
        let pinching = self.pinching();
        *self = Self::default();
        pinching.then_some(ZoomGesture::PinchEnded)
    }

    const fn pinching(&self) -> bool {
        self.pinch_distance_px_start.is_some()
    }
}

/// Converts one wheel delta into a zoom ratio, bounding single-event jumps.
fn wheel_zoom_ratio(delta_y: f64, delta_mode: u32) -> f64 {
    let delta_px = if delta_mode == web_sys::WheelEvent::DOM_DELTA_PIXEL {
        delta_y
    } else {
        delta_y * WHEEL_LINE_PX
    };
    (-delta_px.clamp(-WHEEL_DELTA_PX_MAX, WHEEL_DELTA_PX_MAX) * WHEEL_ZOOM_PER_PX).exp()
}

/// Reports zoom gestures over `target` and keeps the browser from scrolling during a pinch.
pub(crate) fn use_zoom_gestures(target: NodeRef<html::Div>, on_gesture: Callback<ZoomGesture>) {
    let tracker = StoredValue::new(ZoomGestureTracker::default());
    let track = move |update: &dyn Fn(&mut ZoomGestureTracker) -> Option<ZoomGesture>| {
        if let Some(gesture) = tracker
            .try_update_value(|tracker| update(tracker))
            .flatten()
        {
            on_gesture.run(gesture);
        }
    };
    let options = UseEventListenerOptions::default().passive(false);
    let _ = use_event_listener_with_options(
        target,
        leptos::ev::touchstart,
        move |event| {
            let touches = touch_focuses(target, &event.touches());
            track(&|tracker| tracker.touch_start(&touches, event.time_stamp()));
        },
        options,
    );
    let _ = use_event_listener_with_options(
        target,
        leptos::ev::touchmove,
        move |event| {
            let touches = touch_focuses(target, &event.touches());
            track(&|tracker| tracker.touch_move(&touches));
            if tracker.with_value(ZoomGestureTracker::pinching) && event.cancelable() {
                event.prevent_default();
            }
        },
        options,
    );
    let _ = use_event_listener_with_options(
        target,
        leptos::ev::touchend,
        move |event| {
            let touches_remaining = event.touches().length().to_usize().unwrap_or(usize::MAX);
            track(&|tracker| tracker.touch_end(touches_remaining, event.time_stamp()));
        },
        options,
    );
    let _ = use_event_listener_with_options(
        target,
        leptos::ev::touchcancel,
        move |_| track(&ZoomGestureTracker::touch_cancel),
        options,
    );
    let _ = use_event_listener_with_options(
        target,
        leptos::ev::wheel,
        move |event| {
            // Trackpad pinches arrive as Ctrl+wheel events.
            if !event.ctrl_key() {
                return;
            }
            event.prevent_default();
            let Some(focus) = client_focus(
                target,
                f64::from(event.client_x()),
                f64::from(event.client_y()),
            ) else {
                return;
            };
            on_gesture.run(ZoomGesture::Stepped {
                ratio: wheel_zoom_ratio(event.delta_y(), event.delta_mode()),
                focus,
            });
        },
        options,
    );
}

fn touch_focuses(target: NodeRef<html::Div>, touches: &web_sys::TouchList) -> Vec<ZoomFocus> {
    (0..touches.length())
        .filter_map(|index| touches.item(index))
        .filter_map(|touch| {
            client_focus(
                target,
                f64::from(touch.client_x()),
                f64::from(touch.client_y()),
            )
        })
        .collect()
}

fn client_focus(target: NodeRef<html::Div>, client_x: f64, client_y: f64) -> Option<ZoomFocus> {
    let rect = target.get_untracked()?.get_bounding_client_rect();
    Some(ZoomFocus {
        x_px: client_x - rect.left(),
        y_px: client_y - rect.top(),
    })
}

/// Magnification relative to the content's fitted size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomScale(f64);

impl ZoomScale {
    pub(crate) const ACTUAL: Self = Self(1.0);

    pub(crate) const fn value(self) -> f64 {
        self.0
    }

    pub(crate) fn is_actual(self) -> bool {
        (self.0 - 1.0).abs() < 0.005
    }

    pub(crate) fn percent(self) -> u32 {
        (self.0 * 100.0).round().to_u32().unwrap_or(u32::MAX)
    }
}

/// Bounds for one kind of zoomable content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomRange {
    scale_min: f64,
    scale_max: f64,
    /// Double taps toggle between the fitted size and this scale; `None` ignores them.
    scale_double_tap: Option<f64>,
}

impl ZoomRange {
    pub(crate) const fn new(scale_min: f64, scale_max: f64, scale_double_tap: Option<f64>) -> Self {
        Self {
            scale_min,
            scale_max,
            scale_double_tap,
        }
    }

    pub(crate) fn clamp(self, scale: f64) -> ZoomScale {
        if scale.is_finite() {
            ZoomScale(scale.clamp(self.scale_min, self.scale_max))
        } else {
            ZoomScale::ACTUAL
        }
    }

    fn double_tap_target(self, current: ZoomScale) -> Option<ZoomScale> {
        let scale_double_tap = self.scale_double_tap?;
        Some(if current.is_actual() {
            self.clamp(scale_double_tap)
        } else {
            ZoomScale::ACTUAL
        })
    }
}

/// Keeps the content point under `focus` in place while its scrollable size changes.
fn scroll_offset_px_kept(
    offset_px: f64,
    focus_px: f64,
    size_px_before: f64,
    size_px_after: f64,
) -> f64 {
    if size_px_before <= 0.0 {
        return offset_px;
    }
    ((offset_px + focus_px) * size_px_after / size_px_before - focus_px).max(0.0)
}

/// Zooms the content of `scroller` from gestures and from writes to `scale`.
///
/// `zoom_content` applies a scale to the DOM synchronously so the scroller can
/// measure the new layout and keep the gesture's focus point in place. The
/// scale returns to [`ZoomScale::ACTUAL`] when the content unmounts.
pub(crate) fn use_scroll_zoom(
    scroller: NodeRef<html::Div>,
    range: ZoomRange,
    scale: RwSignal<ZoomScale>,
    zoom_content: Callback<ZoomScale>,
) {
    let applied = StoredValue::new(ZoomScale::ACTUAL);
    let pinch_scale_start = StoredValue::new(ZoomScale::ACTUAL);
    let zoom_to = move |next: ZoomScale, focus: Option<ZoomFocus>| {
        let Some(scroller) = scroller.get_untracked() else {
            return;
        };
        if next == applied.get_value() {
            return;
        }
        let focus = focus.unwrap_or_else(|| ZoomFocus {
            x_px: f64::from(scroller.client_width()) / 2.0,
            y_px: f64::from(scroller.client_height()) / 2.0,
        });
        let left_px = f64::from(scroller.scroll_left());
        let top_px = f64::from(scroller.scroll_top());
        let width_px_before = f64::from(scroller.scroll_width());
        let height_px_before = f64::from(scroller.scroll_height());
        zoom_content.run(next);
        applied.set_value(next);
        let left_px = scroll_offset_px_kept(
            left_px,
            focus.x_px,
            width_px_before,
            f64::from(scroller.scroll_width()),
        );
        let top_px = scroll_offset_px_kept(
            top_px,
            focus.y_px,
            height_px_before,
            f64::from(scroller.scroll_height()),
        );
        scroller.set_scroll_left(left_px.round().to_i32().unwrap_or(0));
        scroller.set_scroll_top(top_px.round().to_i32().unwrap_or(0));
        scale.set(next);
    };
    use_zoom_gestures(
        scroller,
        Callback::new(move |gesture| match gesture {
            ZoomGesture::PinchStarted => pinch_scale_start.set_value(applied.get_value()),
            ZoomGesture::Pinched {
                ratio_from_start,
                focus,
            } => zoom_to(
                range.clamp(pinch_scale_start.get_value().value() * ratio_from_start),
                Some(focus),
            ),
            ZoomGesture::Stepped { ratio, focus } => {
                zoom_to(
                    range.clamp(applied.get_value().value() * ratio),
                    Some(focus),
                );
            }
            ZoomGesture::PinchEnded => {}
            ZoomGesture::DoubleTapped { focus } => {
                if let Some(next) = range.double_tap_target(applied.get_value()) {
                    zoom_to(next, Some(focus));
                }
            }
        }),
    );
    Effect::new(move |_| {
        let requested = scale.get();
        if requested != applied.get_value() {
            zoom_to(requested, None);
        }
    });
    on_cleanup(move || {
        let _ = scale.try_set(ZoomScale::ACTUAL);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    type TapScenario = fn(&mut ZoomGestureTracker) -> Option<ZoomGesture>;

    const fn at(x_px: f64, y_px: f64) -> ZoomFocus {
        ZoomFocus { x_px, y_px }
    }

    #[test]
    fn pinches_report_distance_ratios_around_their_midpoint() {
        let mut tracker = ZoomGestureTracker::default();
        assert_eq!(
            tracker.touch_start(&[at(100.0, 100.0), at(200.0, 100.0)], 0.0),
            Some(ZoomGesture::PinchStarted)
        );
        assert_eq!(
            tracker.touch_move(&[at(50.0, 100.0), at(250.0, 100.0)]),
            Some(ZoomGesture::Pinched {
                ratio_from_start: 2.0,
                focus: at(150.0, 100.0),
            })
        );
        assert_eq!(tracker.touch_end(1, 100.0), Some(ZoomGesture::PinchEnded));
        assert_eq!(tracker.touch_move(&[at(60.0, 100.0)]), None);
        assert_eq!(tracker.touch_end(0, 120.0), None);
    }

    #[test]
    fn touching_fingers_cannot_start_a_pinch_without_a_measurable_distance() {
        let mut tracker = ZoomGestureTracker::default();
        assert_eq!(
            tracker.touch_start(&[at(10.0, 10.0), at(11.0, 10.0)], 0.0),
            None
        );
        assert_eq!(tracker.touch_move(&[at(0.0, 10.0), at(400.0, 10.0)]), None);
    }

    #[test]
    fn two_quick_nearby_taps_double_tap_once() {
        let mut tracker = ZoomGestureTracker::default();
        tracker.touch_start(&[at(40.0, 40.0)], 0.0);
        assert_eq!(tracker.touch_end(0, 80.0), None);
        tracker.touch_start(&[at(50.0, 45.0)], 200.0);
        assert_eq!(
            tracker.touch_end(0, 260.0),
            Some(ZoomGesture::DoubleTapped {
                focus: at(50.0, 45.0)
            })
        );
        tracker.touch_start(&[at(50.0, 45.0)], 400.0);
        assert_eq!(tracker.touch_end(0, 450.0), None);
    }

    #[test]
    fn slow_distant_dragged_or_pinch_ending_taps_do_not_double_tap() {
        let tap_pairs: [TapScenario; 4] = [
            |tracker| {
                tracker.touch_start(&[at(40.0, 40.0)], 0.0);
                tracker.touch_end(0, 50.0);
                tracker.touch_start(&[at(40.0, 40.0)], 500.0);
                tracker.touch_end(0, 550.0)
            },
            |tracker| {
                tracker.touch_start(&[at(40.0, 40.0)], 0.0);
                tracker.touch_end(0, 50.0);
                tracker.touch_start(&[at(140.0, 40.0)], 150.0);
                tracker.touch_end(0, 200.0)
            },
            |tracker| {
                tracker.touch_start(&[at(40.0, 40.0)], 0.0);
                tracker.touch_end(0, 50.0);
                tracker.touch_start(&[at(40.0, 40.0)], 150.0);
                tracker.touch_move(&[at(40.0, 90.0)]);
                tracker.touch_end(0, 200.0)
            },
            |tracker| {
                tracker.touch_start(&[at(40.0, 40.0)], 0.0);
                tracker.touch_end(0, 50.0);
                tracker.touch_start(&[at(40.0, 40.0), at(140.0, 40.0)], 100.0);
                tracker.touch_end(1, 150.0);
                tracker.touch_end(0, 160.0)
            },
        ];
        for (index, taps) in tap_pairs.iter().enumerate() {
            assert_eq!(
                taps(&mut ZoomGestureTracker::default()),
                None,
                "case {index}"
            );
        }
    }

    #[test]
    fn wheel_steps_zoom_in_on_upward_deltas_and_bound_large_ones() {
        assert!(wheel_zoom_ratio(-10.0, web_sys::WheelEvent::DOM_DELTA_PIXEL) > 1.0);
        assert!(wheel_zoom_ratio(10.0, web_sys::WheelEvent::DOM_DELTA_PIXEL) < 1.0);
        assert_eq!(
            wheel_zoom_ratio(-1_000.0, web_sys::WheelEvent::DOM_DELTA_PIXEL),
            wheel_zoom_ratio(-WHEEL_DELTA_PX_MAX, web_sys::WheelEvent::DOM_DELTA_PIXEL)
        );
    }

    #[test]
    fn ranges_clamp_scales_and_toggle_double_taps_from_the_fitted_size() {
        let range = ZoomRange::new(1.0, 4.0, Some(2.5));
        assert_eq!(range.clamp(9.0), ZoomScale(4.0));
        assert_eq!(range.clamp(0.2), ZoomScale::ACTUAL);
        assert_eq!(range.clamp(f64::NAN), ZoomScale::ACTUAL);
        assert_eq!(
            range.double_tap_target(ZoomScale::ACTUAL),
            Some(ZoomScale(2.5))
        );
        assert_eq!(
            range.double_tap_target(ZoomScale(1.7)),
            Some(ZoomScale::ACTUAL)
        );
        assert_eq!(
            ZoomRange::new(0.5, 3.0, None).double_tap_target(ZoomScale::ACTUAL),
            None
        );
    }

    #[test]
    fn scroll_offsets_keep_the_focused_content_point_in_place() {
        assert_eq!(scroll_offset_px_kept(100.0, 50.0, 1_000.0, 2_000.0), 250.0);
        assert_eq!(scroll_offset_px_kept(0.0, 50.0, 2_000.0, 1_000.0), 0.0);
        assert_eq!(scroll_offset_px_kept(30.0, 50.0, 0.0, 1_000.0), 30.0);
    }
}
