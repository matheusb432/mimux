//! Open and close motion for the window's overlays, cards, panels, and side panels, after the
//! MUX-0315 defaults: a surface fades in while it rises into place and fades out while it sinks
//! back, closing quicker than it opens; a side panel's content slides in from its edge instead.
//! The tab row's tabs grow and shrink, and the glass beneath a surface [fades](fade), over the
//! same durations, timed by [`FrameTime`].
//!
//! [`Motion`] moves each surface on its window's frame clock: it sets the faded widgets' opacity
//! and moves the travelling content within its [`MotionBin`], so a motion restyles nothing and
//! lays out only the bin. A class GTK's CSS transitions would follow restyles every widget within
//! the one that carries it, and a transform there lays out its parent again on each frame. The
//! motion eases as CSS `ease-out` opening and `ease-in` closing, turns back from where it stands
//! when interrupted, and follows GNOME's reduce-animations setting (`gtk-enable-animations`).
//! It also owns the surface's visibility, which outlasts a closing fade, and its clicks and
//! keyboard, which a closing surface gives up at once.

mod bin;
mod fade;

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::side_panel::SidePanelSide;

use self::fade::Easing;
pub(crate) use self::{bin::MotionBin, fade::FadeDriver};

pub(crate) const OPEN_DURATION: Duration = Duration::from_millis(160);
pub(crate) const CLOSE_DURATION: Duration = Duration::from_millis(120);
/// How far a surface sinks below its place while closed.
const RISE_PX: f32 = 8.0;
/// How far a side panel's content sits beyond its place, toward its edge, while closed.
const SLIDE_PX: f32 = 24.0;

/// Where the travelling content stands while closed, relative to its place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MotionPath {
    x: f32,
    y: f32,
}

impl MotionPath {
    const RISE: Self = Self { x: 0.0, y: RISE_PX };

    const fn slide(side: SidePanelSide) -> Self {
        match side {
            SidePanelSide::Start => Self {
                x: -SLIDE_PX,
                y: 0.0,
            },
            SidePanelSide::End => Self {
                x: SLIDE_PX,
                y: 0.0,
            },
        }
    }
}

/// Fades and moves one surface as it opens and closes. It starts closed and hidden; opening shows
/// it and gives back its clicks and keyboard, and closing takes them at once and hides it once the
/// fade ends.
#[derive(Clone)]
pub(crate) struct Motion {
    parts: MotionParts,
    shared: Rc<MotionShared>,
}

/// The widgets a motion moves.
#[derive(Clone)]
struct MotionParts {
    /// Shown and hidden, and given or denied clicks and keyboard.
    shown: gtk4::Widget,
    /// Takes the motion's opacity.
    faded: Vec<gtk4::Widget>,
    /// Moves its child along the path.
    bin: MotionBin,
}

struct MotionShared {
    path: MotionPath,
    /// Whether the content moves along its path, or only fades in place.
    travels: Cell<bool>,
    state: Cell<MotionState>,
    /// How far open the surface stands, from 0 to 1.
    openness: FadeDriver,
    /// Whether the open surface takes clicks, as a drop card over a drag does not.
    targetable: bool,
    /// Whether the open surface may take the keyboard.
    focusable: bool,
}

impl Motion {
    /// `child` fades while it rises; the caller places [`Self::widget`] where `child` goes.
    pub(crate) fn rising(child: &impl IsA<gtk4::Widget>) -> Self {
        let bin = MotionBin::new(child);
        Self::new(
            bin.clone().upcast(),
            vec![bin.clone().upcast()],
            bin,
            MotionPath::RISE,
        )
    }

    /// `layer`, such as a scrim, fades while `card` rises within it; the caller places
    /// [`Self::widget`] in `layer` where `card` goes.
    pub(crate) fn rising_within(
        layer: &impl IsA<gtk4::Widget>,
        card: &impl IsA<gtk4::Widget>,
    ) -> Self {
        let layer = layer.upcast_ref::<gtk4::Widget>();
        Self::new(
            layer.clone(),
            vec![layer.clone()],
            MotionBin::new(card),
            MotionPath::RISE,
        )
    }

    /// `layer` shows while `scrim` and `card` each fade, `card` rising within `layer`, so neither
    /// fade composes the other: the caller places [`Self::widget`] in `layer` over `scrim`.
    pub(crate) fn rising_over_scrim(
        layer: &impl IsA<gtk4::Widget>,
        scrim: &impl IsA<gtk4::Widget>,
        card: &impl IsA<gtk4::Widget>,
    ) -> Self {
        let bin = MotionBin::new(card);
        Self::new(
            layer.clone().upcast(),
            vec![scrim.clone().upcast(), bin.clone().upcast()],
            bin,
            MotionPath::RISE,
        )
    }

    /// `panel` fades while it slides in from the edge of `side`; the caller places
    /// [`Self::widget`] where `panel` goes.
    pub(crate) fn sliding(panel: &impl IsA<gtk4::Widget>, side: SidePanelSide) -> Self {
        let bin = MotionBin::new(panel);
        Self::new(
            bin.clone().upcast(),
            vec![bin.clone().upcast()],
            bin,
            MotionPath::slide(side),
        )
    }

    fn new(
        shown: gtk4::Widget,
        faded: Vec<gtk4::Widget>,
        bin: MotionBin,
        path: MotionPath,
    ) -> Self {
        let shared = Rc::new(MotionShared {
            path,
            travels: Cell::new(true),
            state: Cell::default(),
            openness: FadeDriver::hidden(),
            targetable: shown.can_target(),
            focusable: shown.can_focus(),
        });
        let parts = MotionParts { shown, faded, bin };
        shown_at(&parts, &shared, 0.0);
        parts.shown.set_visible(false);
        Self { parts, shared }
    }

    /// The bin that moves the content, which the caller places where the content goes.
    pub(crate) fn widget(&self) -> &MotionBin {
        &self.parts.bin
    }

    /// Whether the surface is open or opening, rather than closing or closed.
    pub(crate) fn is_open(&self) -> bool {
        self.shared.state.get().phase == MotionPhase::Open
    }

    pub(crate) fn open(&self) {
        follow(&self.parts, &self.shared, MotionRequest::Open);
    }

    pub(crate) fn close(&self) {
        follow(&self.parts, &self.shared, MotionRequest::Close);
    }

    /// Whether the surface moves along its path as it opens and closes, or only fades in place,
    /// as one side panel replacing another crossfades.
    pub(crate) fn set_travels(&self, travels: bool) {
        if self.shared.travels.replace(travels) != travels {
            let openness = self
                .shared
                .openness
                .strength_at(FrameTime::now(&self.parts.shown));
            shown_at(&self.parts, &self.shared, openness);
        }
    }
}

/// Follows `request`: shows, hides, and moves the surface as its state says.
fn follow(parts: &MotionParts, shared: &Rc<MotionShared>, request: MotionRequest) {
    let animated = animates(&parts.shown);
    let (state, step) = shared.state.get().follow(request, animated);
    shared.state.set(state);
    match step {
        None => {}
        Some(MotionStep::Show) => {
            restore_input(parts, shared);
            settle(parts, shared, 0.0);
            parts.shown.set_visible(true);
            let weak = WeakParts::new(parts);
            let shared = Rc::clone(shared);
            after_frames(&parts.shown, Duration::ZERO, move || {
                if let Some(parts) = weak.upgrade() {
                    follow(&parts, &shared, MotionRequest::FrameDrawn);
                }
            });
        }
        Some(MotionStep::ShowOpen) => {
            restore_input(parts, shared);
            settle(parts, shared, 1.0);
            parts.shown.set_visible(true);
        }
        Some(MotionStep::Reveal) => {
            restore_input(parts, shared);
            move_toward(parts, shared, 1.0, OPEN_DURATION, Easing::CssEaseOut);
        }
        Some(MotionStep::Fade { ticket }) => {
            release_input(parts);
            move_toward(parts, shared, 0.0, CLOSE_DURATION, Easing::CssEaseIn);
            let weak = WeakParts::new(parts);
            let shared = Rc::clone(shared);
            after_frames(&parts.shown, CLOSE_DURATION, move || {
                if let Some(parts) = weak.upgrade() {
                    follow(&parts, &shared, MotionRequest::FadeEnded { ticket });
                }
            });
        }
        Some(MotionStep::Hide) => {
            release_input(parts);
            settle(parts, shared, 0.0);
            parts.shown.set_visible(false);
        }
    }
}

/// Moves the surface toward `openness` over `duration` from where it stands, or sets it at once
/// where the surface draws no motion.
fn move_toward(
    parts: &MotionParts,
    shared: &Rc<MotionShared>,
    openness: f32,
    duration: Duration,
    easing: Easing,
) {
    let weak = WeakParts::new(parts);
    let frame_shared = Rc::clone(shared);
    let driver = shared.openness.clone();
    let animated = driver.fade_eased(&parts.shown, openness, duration, easing, move |now| {
        if let Some(parts) = weak.upgrade() {
            shown_at(
                &parts,
                &frame_shared,
                frame_shared.openness.strength_at(now),
            );
        }
    });
    if !animated {
        shown_at(parts, shared, openness);
    }
}

/// Sets the surface at `openness` at once, ending any motion.
fn settle(parts: &MotionParts, shared: &MotionShared, openness: f32) {
    shared.openness.settle(openness);
    shown_at(parts, shared, openness);
}

/// Draws the surface `openness` of the way open: its faded widgets that opaque, and its content
/// that far along its path from where it rests closed.
fn shown_at(parts: &MotionParts, shared: &MotionShared, openness: f32) {
    for widget in &parts.faded {
        widget.set_opacity(f64::from(openness));
    }
    let along = if shared.travels.get() {
        1.0 - openness
    } else {
        0.0
    };
    parts
        .bin
        .set_offset(shared.path.x * along, shared.path.y * along);
}

/// Gives the surface its clicks and keyboard back.
fn restore_input(parts: &MotionParts, shared: &MotionShared) {
    parts.shown.set_can_target(shared.targetable);
    parts.shown.set_can_focus(shared.focusable);
}

/// Takes the surface's clicks and keyboard as it starts to close.
fn release_input(parts: &MotionParts) {
    parts.shown.set_can_target(false);
    parts.shown.set_can_focus(false);
    release_focus(&parts.shown);
}

/// The motion's widgets for its own frame callbacks, which GTK keeps until the widget is disposed
/// and so must not keep the widget alive.
struct WeakParts {
    shown: glib::WeakRef<gtk4::Widget>,
    faded: Vec<glib::WeakRef<gtk4::Widget>>,
    bin: glib::WeakRef<MotionBin>,
}

impl WeakParts {
    fn new(parts: &MotionParts) -> Self {
        Self {
            shown: parts.shown.downgrade(),
            faded: parts.faded.iter().map(ObjectExt::downgrade).collect(),
            bin: parts.bin.downgrade(),
        }
    }

    /// The widgets, unless any is gone.
    fn upgrade(&self) -> Option<MotionParts> {
        Some(MotionParts {
            shown: self.shown.upgrade()?,
            faded: self
                .faded
                .iter()
                .map(glib::WeakRef::upgrade)
                .collect::<Option<_>>()?,
            bin: self.bin.upgrade()?,
        })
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
    #[ignore = "requires GTK on a private display"]
    fn a_surface_without_animation_opens_in_place_and_hides_at_once() {
        gtk4::init().unwrap();
        let motion = Motion::rising(&gtk4::Label::new(Some("notice")));
        let bin = motion.widget();
        assert!(!bin.is_visible());
        motion.open();
        assert!(bin.is_visible());
        assert!(bin.can_target());
        assert_eq!(bin.opacity(), 1.0);
        assert_eq!(bin.offset(), (0.0, 0.0));
        motion.close();
        assert!(!bin.is_visible());
        assert!(!bin.can_target());
        assert_eq!(bin.offset(), (0.0, RISE_PX));
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn a_card_over_a_scrim_fades_both_but_never_the_layer_holding_them() {
        gtk4::init().unwrap();
        let layer = gtk4::Overlay::new();
        let scrim = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        layer.set_child(Some(&scrim));
        let motion = Motion::rising_over_scrim(&layer, &scrim, &gtk4::Box::default());
        layer.add_overlay(motion.widget());
        motion.open();
        assert!(layer.is_visible());
        assert_eq!((scrim.opacity(), motion.widget().opacity()), (1.0, 1.0));
        motion.close();
        assert!(!layer.is_visible());
        assert_eq!((scrim.opacity(), motion.widget().opacity()), (0.0, 0.0));
        assert_eq!(layer.opacity(), 1.0);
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
