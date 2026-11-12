//! Open and close motion for the window's overlays, cards, panels, and side panels, after the
//! MUX-0315 defaults: a surface fades in while it rises into place and fades out while it sinks
//! back, closing quicker than it opens; a side panel's content slides in from its edge instead.
//! The tab row's tabs grow and shrink, and the glass beneath a surface [fades](fade), over the
//! same durations, timed by [`FrameTime`].
//!
//! GTK's CSS transitions draw the motion, so it follows GNOME's reduce-animations setting
//! (`gtk-enable-animations`) and an interrupted motion turns back from where it stands.
//! [`Motion`] toggles their classes and owns what CSS cannot: the widget's visibility, which
//! outlasts a closing fade, and its clicks and keyboard, which a closing surface gives up at once.

mod fade;

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::side_panel::SidePanelSide;

pub(crate) use self::fade::FadeDriver;
use crate::widget_parts::set_class;

pub(crate) const OPEN_DURATION: Duration = Duration::from_millis(160);
pub(crate) const CLOSE_DURATION: Duration = Duration::from_millis(120);
/// How far a surface sinks below its place while closed.
const RISE_PX: u32 = 8;
/// How far a side panel's content sits beyond its place, toward its edge, while closed.
const SLIDE_PX: i32 = 24;

/// Marks the widget that fades; its phase classes follow.
const MOTION_CLASS: &str = "motion";
const OPEN_CLASS: &str = "motion-open";
const CLOSING_CLASS: &str = "motion-closing";
/// Marks the widget that rises: the fading one, or its direct child, such as a card over a scrim.
const RISE_CLASS: &str = "motion-rise";
const SLIDE_CLASS: &str = "motion-slide";
/// Slides a panel at the window's start in from the left.
const SLIDE_START_CLASS: &str = "motion-slide-start";

/// The rules that draw every [`Motion`] from its classes.
pub(crate) fn stylesheet() -> String {
    let rest_rise = format!("translate(0px, {RISE_PX}px)");
    let rest_slide = format!("translate({SLIDE_PX}px, 0px)");
    let rest_slide_start = format!("translate({}px, 0px)", -SLIDE_PX);
    let opening = format!("{}ms ease-out", OPEN_DURATION.as_millis());
    let closing = format!("{}ms ease-in", CLOSE_DURATION.as_millis());
    format!(
        ".{MOTION_CLASS} {{ opacity: 0; }}
.{MOTION_CLASS}.{OPEN_CLASS} {{ opacity: 1; transition: opacity {opening}, transform {opening}; }}
.{MOTION_CLASS}.{CLOSING_CLASS} {{ transition: opacity {closing}, transform {closing}; }}
.{RISE_CLASS} {{ transform: {rest_rise}; }}
.{SLIDE_CLASS} {{ transform: {rest_slide}; }}
.{SLIDE_START_CLASS} {{ transform: {rest_slide_start}; }}
.{OPEN_CLASS}.{RISE_CLASS}, .{OPEN_CLASS}.{SLIDE_CLASS}, .{OPEN_CLASS}.{SLIDE_START_CLASS},
.{OPEN_CLASS} > .{RISE_CLASS} {{ transform: translate(0px, 0px); }}
.{OPEN_CLASS} > .{RISE_CLASS} {{ transition: transform {opening}; }}
.{CLOSING_CLASS} > .{RISE_CLASS} {{ transition: transform {closing}; }}
"
    )
}

/// Fades and moves one surface as it opens and closes. It starts closed and hidden; opening shows
/// it and gives back its clicks and keyboard, and closing takes them at once and hides it once the
/// fade ends.
#[derive(Clone)]
pub(crate) struct Motion {
    fading: gtk4::Widget,
    moving: gtk4::Widget,
    /// The class that moves `moving` along its path while closed.
    path_class: &'static str,
    state: Rc<Cell<MotionState>>,
    /// Whether the open surface takes clicks, as a drop card over a drag does not.
    targetable: bool,
    /// Whether the open surface may take the keyboard.
    focusable: bool,
}

impl Motion {
    /// `widget` fades while it rises.
    pub(crate) fn rising(widget: &impl IsA<gtk4::Widget>) -> Self {
        Self::new(widget.upcast_ref(), widget.upcast_ref(), RISE_CLASS)
    }

    /// `layer`, such as a scrim, fades while `card`, its direct child, rises.
    pub(crate) fn rising_within(
        layer: &impl IsA<gtk4::Widget>,
        card: &impl IsA<gtk4::Widget>,
    ) -> Self {
        debug_assert_eq!(card.parent().as_ref(), Some(layer.upcast_ref()));
        Self::new(layer.upcast_ref(), card.upcast_ref(), RISE_CLASS)
    }

    /// `panel` fades while it slides in from the edge of `side`.
    pub(crate) fn sliding(panel: &impl IsA<gtk4::Widget>, side: SidePanelSide) -> Self {
        let path_class = match side {
            SidePanelSide::Start => SLIDE_START_CLASS,
            SidePanelSide::End => SLIDE_CLASS,
        };
        Self::new(panel.upcast_ref(), panel.upcast_ref(), path_class)
    }

    fn new(fading: &gtk4::Widget, moving: &gtk4::Widget, path_class: &'static str) -> Self {
        fading.add_css_class(MOTION_CLASS);
        moving.add_css_class(path_class);
        fading.set_visible(false);
        Self {
            fading: fading.clone(),
            moving: moving.clone(),
            path_class,
            state: Rc::default(),
            targetable: fading.can_target(),
            focusable: fading.can_focus(),
        }
    }

    /// Whether the surface is open or opening, rather than closing or closed.
    pub(crate) fn is_open(&self) -> bool {
        self.state.get().phase == MotionPhase::Open
    }

    pub(crate) fn open(&self) {
        self.follow(MotionRequest::Open);
    }

    pub(crate) fn close(&self) {
        self.follow(MotionRequest::Close);
    }

    /// Whether the surface moves along its path as it opens and closes, or only fades in place,
    /// as one side panel replacing another crossfades.
    pub(crate) fn set_travels(&self, travels: bool) {
        set_class(&self.moving, self.path_class, travels);
    }

    fn follow(&self, request: MotionRequest) {
        let animated = animates(&self.fading);
        let (state, step) = self.state.get().follow(request, animated);
        self.state.set(state);
        match step {
            None => {}
            Some(MotionStep::Show) => {
                self.restore_input();
                self.fading.set_visible(true);
                let motion = self.downgrade();
                after_frames(&self.fading, Duration::ZERO, move || {
                    motion.follow(MotionRequest::FrameDrawn);
                });
            }
            Some(MotionStep::ShowOpen) => {
                self.restore_input();
                self.fading.set_visible(true);
                self.fading.add_css_class(OPEN_CLASS);
            }
            Some(MotionStep::Reveal) => {
                self.restore_input();
                self.fading.add_css_class(OPEN_CLASS);
            }
            Some(MotionStep::Fade { ticket }) => {
                self.release_input();
                self.fading.add_css_class(CLOSING_CLASS);
                let motion = self.downgrade();
                after_frames(&self.fading, CLOSE_DURATION, move || {
                    motion.follow(MotionRequest::FadeEnded { ticket });
                });
            }
            Some(MotionStep::Hide) => {
                self.release_input();
                self.fading.remove_css_class(CLOSING_CLASS);
                self.fading.set_visible(false);
            }
        }
    }

    /// Gives the surface its clicks and keyboard back.
    fn restore_input(&self) {
        self.fading.remove_css_class(CLOSING_CLASS);
        self.fading.set_can_target(self.targetable);
        self.fading.set_can_focus(self.focusable);
    }

    /// Takes the surface's clicks and keyboard as it starts to close.
    fn release_input(&self) {
        self.fading.remove_css_class(OPEN_CLASS);
        self.fading.set_can_target(false);
        self.fading.set_can_focus(false);
        release_focus(&self.fading);
    }

    /// A handle for the widget's own frame callbacks, which GTK keeps until the widget is
    /// disposed and so must not keep the widget alive.
    fn downgrade(&self) -> WeakMotion {
        WeakMotion {
            fading: self.fading.downgrade(),
            moving: self.moving.downgrade(),
            path_class: self.path_class,
            state: Rc::clone(&self.state),
            targetable: self.targetable,
            focusable: self.focusable,
        }
    }
}

struct WeakMotion {
    fading: glib::WeakRef<gtk4::Widget>,
    moving: glib::WeakRef<gtk4::Widget>,
    path_class: &'static str,
    state: Rc<Cell<MotionState>>,
    targetable: bool,
    focusable: bool,
}

impl WeakMotion {
    /// Follows `request` unless the surface's widgets are gone.
    fn follow(&self, request: MotionRequest) {
        let (Some(fading), Some(moving)) = (self.fading.upgrade(), self.moving.upgrade()) else {
            return;
        };
        let motion = Motion {
            fading,
            moving,
            path_class: self.path_class,
            state: Rc::clone(&self.state),
            targetable: self.targetable,
            focusable: self.focusable,
        };
        motion.follow(request);
    }
}

/// Eases `progress`, from 0 to 1, out along a cubic: quick at first, then settling, as GTK's
/// animated scrolling does.
pub(crate) fn ease_out_cubic(progress: f64) -> f64 {
    1.0 - (1.0 - progress).powi(3)
}

/// A frame clock time in microseconds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct FrameTime(i64);

impl FrameTime {
    /// Past every motion, where each stands at its end. A widget without a frame clock draws no
    /// motion, so this is its time.
    pub(crate) const SETTLED: Self = Self(i64::MAX);

    pub(crate) const fn from_us(time_us: i64) -> Self {
        Self(time_us)
    }

    /// `widget`'s frame clock time, or [`Self::SETTLED`] without a clock.
    pub(crate) fn now(widget: &impl IsA<gtk4::Widget>) -> Self {
        widget
            .frame_clock()
            .map_or(Self::SETTLED, |clock| Self::from_us(clock.frame_time()))
    }

    /// `widget`'s frame clock time while it draws motion, as [`animates`] decides; `None` where a
    /// motion ends at once.
    pub(crate) fn animating(widget: &impl IsA<gtk4::Widget>) -> Option<Self> {
        let widget = widget.upcast_ref::<gtk4::Widget>();
        widget
            .frame_clock()
            .filter(|_| animates(widget))
            .map(|clock| Self::from_us(clock.frame_time()))
    }

    /// How far this time is along `duration` from `started`, from 0 to 1.
    pub(crate) fn progress_since(self, started: Self, duration: Duration) -> f64 {
        if duration.is_zero() {
            return 1.0;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "frame times and motion durations far below f64's exact integer range"
        )]
        let progress = self.0.saturating_sub(started.0) as f64 / duration.as_micros() as f64;
        progress.clamp(0.0, 1.0)
    }

    /// This time `duration` later, or [`Self::SETTLED`] past it.
    pub(crate) fn saturating_add(self, duration: Duration) -> Self {
        let duration_us = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(duration_us))
    }
}

/// Whether `widget` draws its motion once shown: a hidden window or GNOME's reduce-animations
/// setting skips it, as GTK's CSS transitions do.
pub(crate) fn animates(widget: &gtk4::Widget) -> bool {
    widget.parent().is_some_and(|parent| parent.is_mapped())
        && widget.settings().is_gtk_enable_animations()
}

/// Runs `run` once the current signal returns, ahead of GTK's next redraw: a slow renderer
/// drawing an animating custom shader keeps redraws queued back to back, which would hold off an
/// idle of default priority for as long as the shader runs.
pub(crate) fn after_signal(run: impl FnOnce() + 'static) {
    let mut run = Some(run);
    glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
        if let Some(run) = run.take() {
            run();
        }
        glib::ControlFlow::Break
    });
}

/// Runs `ended` on the first frame at least `delay` after the next one, never on the next one
/// itself: GTK starts a CSS transition on the frame after its classes change, and draws a
/// widget's starting style on the frame after it shows.
pub(crate) fn after_frames(widget: &gtk4::Widget, delay: Duration, ended: impl FnOnce() + 'static) {
    let ended = Cell::new(Some(ended));
    let first_frame = Cell::new(None);
    widget.add_tick_callback(move |_, clock| {
        let now = FrameTime::from_us(clock.frame_time());
        let first = first_frame.get().unwrap_or(now);
        first_frame.set(Some(first));
        if now == first || now < first.saturating_add(delay) {
            return glib::ControlFlow::Continue;
        }
        if let Some(ended) = ended.take() {
            ended();
        }
        glib::ControlFlow::Break
    });
}

/// Moves the keyboard off `widget` as GTK does once it hides a focused widget: to the nearest
/// ancestor that takes it, else to the window's first focusable widget. A caller that knows
/// where the keyboard belongs moves it again.
pub(crate) fn release_focus(widget: &gtk4::Widget) {
    let Some(root) = widget.root() else {
        return;
    };
    let holds = root
        .focus()
        .is_some_and(|focus| &focus == widget || focus.is_ancestor(widget));
    if !holds {
        return;
    }
    let taken = std::iter::successors(widget.parent(), gtk4::Widget::parent)
        .any(|ancestor| ancestor.is_visible() && ancestor.grab_focus());
    if !taken {
        root.child_focus(gtk4::DirectionType::TabForward);
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct MotionState {
    phase: MotionPhase,
    /// Counts closes, so the end of a close that a reopen interrupted hides nothing.
    closes: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum MotionPhase {
    #[default]
    Closed,
    Open,
    /// Fading out; the close numbered `ticket` hides the widget once its fade ends.
    Closing {
        ticket: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MotionRequest {
    Open,
    Close,
    /// A frame drew the shown widget in its closed style.
    FrameDrawn,
    FadeEnded {
        ticket: u32,
    },
}

/// What the widget does to follow a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MotionStep {
    /// Shows the widget in its closed style, then opens it once a frame drew that style, which
    /// its transitions start from.
    Show,
    /// Shows the widget open at once.
    ShowOpen,
    /// Turns the widget toward open from wherever its fade stands.
    Reveal,
    /// Fades the widget out; the close numbered `ticket` hides it once the fade ends.
    Fade { ticket: u32 },
    /// Hides the widget at once.
    Hide,
}

impl MotionState {
    /// The state after `request`, and what the widget does; `animated` tells whether the widget
    /// draws motion now.
    fn follow(self, request: MotionRequest, animated: bool) -> (Self, Option<MotionStep>) {
        let to = |phase, step| {
            (
                Self {
                    phase,
                    closes: self.closes,
                },
                Some(step),
            )
        };
        match (self.phase, request) {
            (MotionPhase::Closed, MotionRequest::Open) if animated => {
                to(MotionPhase::Open, MotionStep::Show)
            }
            (MotionPhase::Closed, MotionRequest::Open) => {
                to(MotionPhase::Open, MotionStep::ShowOpen)
            }
            (MotionPhase::Closing { .. }, MotionRequest::Open)
            | (MotionPhase::Open, MotionRequest::FrameDrawn) => {
                to(MotionPhase::Open, MotionStep::Reveal)
            }
            (MotionPhase::Open, MotionRequest::Close) if animated => {
                let ticket = self.closes.wrapping_add(1);
                (
                    Self {
                        phase: MotionPhase::Closing { ticket },
                        closes: ticket,
                    },
                    Some(MotionStep::Fade { ticket }),
                )
            }
            (MotionPhase::Open, MotionRequest::Close) => to(MotionPhase::Closed, MotionStep::Hide),
            (MotionPhase::Closing { ticket }, MotionRequest::FadeEnded { ticket: ended })
                if ticket == ended =>
            {
                to(MotionPhase::Closed, MotionStep::Hide)
            }
            _ => (self, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows `requests` from a closed surface, returning the last state and every step taken.
    fn follow_all(requests: &[MotionRequest], animated: bool) -> (MotionState, Vec<MotionStep>) {
        let mut state = MotionState::default();
        let mut steps = Vec::new();
        for request in requests {
            let step;
            (state, step) = state.follow(*request, animated);
            steps.extend(step);
        }
        (state, steps)
    }

    #[test]
    fn opening_reveals_after_a_frame_draws_the_closed_style() {
        let (state, steps) = follow_all(&[MotionRequest::Open, MotionRequest::FrameDrawn], true);
        assert_eq!(state.phase, MotionPhase::Open);
        assert_eq!(steps, [MotionStep::Show, MotionStep::Reveal]);
    }

    #[test]
    fn without_animation_surfaces_open_and_close_at_once() {
        let (state, steps) = follow_all(&[MotionRequest::Open, MotionRequest::Close], false);
        assert_eq!(state.phase, MotionPhase::Closed);
        assert_eq!(steps, [MotionStep::ShowOpen, MotionStep::Hide]);
    }

    #[test]
    fn closing_before_the_first_frame_keeps_the_surface_from_revealing() {
        let (state, steps) = follow_all(
            &[
                MotionRequest::Open,
                MotionRequest::Close,
                MotionRequest::FrameDrawn,
                MotionRequest::FadeEnded { ticket: 1 },
            ],
            true,
        );
        assert_eq!(state.phase, MotionPhase::Closed);
        assert_eq!(
            steps,
            [
                MotionStep::Show,
                MotionStep::Fade { ticket: 1 },
                MotionStep::Hide
            ]
        );
    }

    #[test]
    fn reopening_during_a_close_turns_back_and_outlives_that_close() {
        let (state, steps) = follow_all(
            &[
                MotionRequest::Open,
                MotionRequest::FrameDrawn,
                MotionRequest::Close,
                MotionRequest::Open,
                MotionRequest::FadeEnded { ticket: 1 },
            ],
            true,
        );
        assert_eq!(state.phase, MotionPhase::Open);
        assert_eq!(
            steps[2..],
            [MotionStep::Fade { ticket: 1 }, MotionStep::Reveal]
        );
    }

    #[test]
    fn only_the_latest_close_hides_the_surface() {
        let requests = [
            MotionRequest::Open,
            MotionRequest::FrameDrawn,
            MotionRequest::Close,
            MotionRequest::Open,
            MotionRequest::Close,
            MotionRequest::FadeEnded { ticket: 1 },
        ];
        let (state, _) = follow_all(&requests, true);
        assert_eq!(state.phase, MotionPhase::Closing { ticket: 2 });
        let (state, step) = state.follow(MotionRequest::FadeEnded { ticket: 2 }, true);
        assert_eq!(
            (state.phase, step),
            (MotionPhase::Closed, Some(MotionStep::Hide))
        );
    }

    #[test]
    fn repeated_requests_change_nothing() {
        let (open, _) = follow_all(&[MotionRequest::Open], true);
        assert_eq!(open.follow(MotionRequest::Open, true), (open, None));
        let closed = MotionState::default();
        assert_eq!(closed.follow(MotionRequest::Close, true), (closed, None));
        let (closing, _) = follow_all(&[MotionRequest::Open, MotionRequest::Close], true);
        assert_eq!(closing.follow(MotionRequest::Close, true), (closing, None));
    }
}
