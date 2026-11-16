//! Keeps the terminal area drawing frames from its GTK frame clock while an animated custom shader
//! runs, as Ghostty 1.4.0's renderer thread runs its animation timer (`armAnimationTimer` in
//! `src/renderer/Thread.zig`), at the rate `custom-shader-fps` allows, and at each hop of a shader
//! preview's synthetic cursor. Without either the area draws only when something changes.
//!
//! A capped rate sleeps on a main-loop timer between frames rather than drawing on some of the
//! frame clock's ticks. Between drawn frames the clock ticks on GDK's own timer, whose phase
//! follows the compositor's last frame callback rather than its deadline, so a frame drawn on a
//! tick that falls close to the deadline presents a refresh late; a private GNOME Shell at 144 Hz
//! showed that for about one frame in six. The clock is idle when the sleep ends, and an idle
//! clock paints as soon as asked once its minimum frame gap has passed, so the wake alone decides
//! which refresh a frame lands on. Each wake is therefore an absolute deadline, half a refresh
//! before a presentation boundary on the phase the frame clock's timings report, a whole number of
//! refreshes after the last frame's boundary, so the rate stays a divisor of the refresh, and a
//! timer firing late by less than half a refresh still lands its frame. Without a reported
//! presentation time, as on an X server with no compositor, frames follow a plain absolute
//! schedule. The rate paces only these frames: anything else that changes the terminal queues its
//! render at once, and a frame it draws counts as the shader's.
//!
//! The refresh the rate divides is the one the frame clock's timings report, or before they
//! report one, that of the monitor showing the surface, which the surface's monitor enter and
//! leave signals keep current.

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::ghostty::config::{CustomShaderAnimation, ShaderFrameRate};
use mimux_terminal_renderer::shadertoy::cursor_motion::CursorMotion;

use crate::{once_timer::OnceTimer, terminal_canvas::TerminalCanvas};

const MILLIHERTZ_PER_HERTZ: u64 = 1_000;
const MICROSECONDS_PER_SECOND: u64 = 1_000_000;
/// A refresh's period in microseconds times its rate in millihertz.
const MICROSECOND_MILLIHERTZ_PER_REFRESH: u64 = MICROSECONDS_PER_SECOND * MILLIHERTZ_PER_HERTZ;
const MICROSECONDS_PER_MILLISECOND: u64 = 1_000;
/// A panel reporting slightly above a round rate, as 60.02 Hz does, still counts as that rate.
const REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ: u64 = 10;

/// The time between frames at `rate` on a display refreshing at `refresh_millihertz`, or `None` to
/// draw on every tick: the highest rate at or below the target that divides the refresh evenly,
/// or the target itself when the refresh is unknown.
pub(crate) fn shader_frame_interval(
    rate: ShaderFrameRate,
    refresh_millihertz: Option<NonZeroU32>,
) -> Option<Duration> {
    let ShaderFrameRate::Target(target) = rate else {
        return None;
    };
    let Some(refresh) = refresh_millihertz else {
        return Some(Duration::from_secs(1) / u32::from(target.get()));
    };
    let refresh = u64::from(refresh.get());
    let target_tolerated =
        u64::from(target.get()) * (MILLIHERTZ_PER_HERTZ + REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ);
    let divisor = refresh.div_ceil(target_tolerated).max(1);
    Some(Duration::from_micros(
        divisor * MICROSECOND_MILLIHERTZ_PER_REFRESH / refresh,
    ))
}

/// A moment on `GLib`'s monotonic clock, the one GDK reports frame timings on, in microseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MonotonicTime(u64);

/// The presentation boundaries the frame clock's history predicts, one refresh apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PresentationGrid {
    phase_us: u64,
    refresh_us: u64,
}

impl PresentationGrid {
    /// Reads `gdk_frame_clock_get_refresh_info`, which reports a presentation time of 0 without
    /// recent history, as on a server with no compositor.
    fn from_refresh_info((refresh_us, presentation_us): (i64, i64)) -> Option<Self> {
        let refresh_us = u64::try_from(refresh_us)
            .ok()
            .filter(|refresh| *refresh > 0)?;
        let presentation_us = u64::try_from(presentation_us)
            .ok()
            .filter(|time| *time > 0)?;
        Some(Self {
            phase_us: presentation_us % refresh_us,
            refresh_us,
        })
    }

    fn boundary_at_or_after(self, time: MonotonicTime) -> MonotonicTime {
        let since_phase_us = time.0.saturating_sub(self.phase_us);
        MonotonicTime(since_phase_us.div_ceil(self.refresh_us) * self.refresh_us + self.phase_us)
    }

    fn boundary_nearest(self, time: MonotonicTime) -> MonotonicTime {
        let halfway = time.0 + self.refresh_us / 2;
        MonotonicTime(
            halfway.saturating_sub(self.phase_us) / self.refresh_us * self.refresh_us
                + self.phase_us,
        )
    }

    /// The refresh rate the grid's whole-microsecond refresh stands for.
    fn refresh_millihertz(self) -> Option<NonZeroU32> {
        NonZeroU32::new(u32::try_from(MICROSECOND_MILLIHERTZ_PER_REFRESH / self.refresh_us).ok()?)
    }

    /// The whole refreshes that span `interval_us`, which was worked out from this refresh in
    /// millihertz and so may differ from it slightly.
    fn spacing_us(self, interval_us: u64) -> u64 {
        let refresh_tolerated_us = self.refresh_us
            * (MILLIHERTZ_PER_HERTZ + REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ)
            / MILLIHERTZ_PER_HERTZ;
        interval_us.div_ceil(refresh_tolerated_us).max(1) * self.refresh_us
    }
}

/// When the next shader frame should present, and when to ask for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShaderFrameDeadline {
    target: MonotonicTime,
    wake: MonotonicTime,
}

/// The deadline after a frame drawn at `now`, `previous_target` being the deadline it was due for.
/// A content frame that came earlier counts from the boundary it lands on, and a late frame still
/// counts from its target, so a draw that steadily takes over half a refresh keeps the rate. A
/// frame later than a refresh or half the spacing, or whose next wake has passed, restarts the
/// schedule from the boundary it lands on, as the next frame would otherwise follow it too closely.
fn shader_frame_deadline(
    previous_target: Option<MonotonicTime>,
    now: MonotonicTime,
    interval: Duration,
    grid: Option<PresentationGrid>,
) -> ShaderFrameDeadline {
    let interval_us = u64::try_from(interval.as_micros()).unwrap_or(u64::MAX);
    let refresh_us = grid.map_or(0, |grid| grid.refresh_us);
    let wake_lead_us = refresh_us / 2;
    let (landing, spacing_us) = grid.map_or((now, interval_us), |grid| {
        (grid.boundary_at_or_after(now), grid.spacing_us(interval_us))
    });
    let drawn_for = previous_target.map_or(landing, |previous| {
        let previous = grid.map_or(previous, |grid| grid.boundary_nearest(previous));
        previous.min(landing)
    });
    let due = MonotonicTime(drawn_for.0 + spacing_us);
    let overrun_us = landing.0 - drawn_for.0;
    let keeps_schedule =
        overrun_us <= refresh_us.max(spacing_us / 2) && due.0 - wake_lead_us > now.0;
    let target = if keeps_schedule {
        due
    } else {
        MonotonicTime(landing.0 + spacing_us)
    };
    ShaderFrameDeadline {
        target,
        wake: MonotonicTime(target.0 - wake_lead_us),
    }
}

/// How long to sleep from `now` until `wake`, in the whole milliseconds a `GLib` timeout holds,
/// rounded up so the timer never fires before `wake`.
fn shader_frame_sleep(now: MonotonicTime, wake: MonotonicTime) -> Duration {
    Duration::from_millis(
        wake.0
            .saturating_sub(now.0)
            .div_ceil(MICROSECONDS_PER_MILLISECOND),
    )
}

pub(crate) struct ShaderAnimation {
    area: glib::WeakRef<TerminalCanvas>,
    /// Draws every frame while uncapped.
    tick: RefCell<Option<gtk4::TickCallbackId>>,
    /// Draws the next frame while capped.
    next_frame: OnceTimer,
    /// The refresh of the monitor showing the surface.
    refresh_millihertz: Rc<Cell<Option<NonZeroU32>>>,
    /// The surface whose monitors give `refresh_millihertz`.
    monitors: RefCell<Option<SurfaceMonitorRefresh>>,
    /// The boundary the next capped frame was scheduled for.
    frame_target: Cell<Option<MonotonicTime>>,
}

impl ShaderAnimation {
    pub(crate) fn new(area: &TerminalCanvas) -> Self {
        Self {
            area: area.downgrade(),
            tick: RefCell::new(None),
            next_frame: OnceTimer::default(),
            refresh_millihertz: Rc::default(),
            monitors: RefCell::new(None),
            frame_target: Cell::new(None),
        }
    }

    /// Follows a frame just drawn, whatever asked for it: schedules the shader's next frame at
    /// `rate` while `animating`, or stops. GTK draws only while the area is mapped, and mapping it
    /// again draws, so a hidden window draws nothing and a shown one starts again.
    pub(crate) fn frame_drawn(&self, animating: bool, rate: ShaderFrameRate) {
        self.next_frame.cancel();
        let Some(area) = self.area.upgrade().filter(|_| animating) else {
            self.stop_ticking();
            self.frame_target.set(None);
            return;
        };
        self.follow_monitors(&area);
        let clock_now = glib::monotonic_time();
        let grid = area
            .frame_clock()
            .and_then(|clock| PresentationGrid::from_refresh_info(clock.refresh_info(clock_now)));
        let refresh = grid.map_or_else(
            || self.refresh_millihertz.get(),
            PresentationGrid::refresh_millihertz,
        );
        let Some(interval) = shader_frame_interval(rate, refresh) else {
            self.frame_target.set(None);
            self.tick_every_frame(&area);
            return;
        };
        self.stop_ticking();
        let now = MonotonicTime(clock_now.unsigned_abs());
        let deadline = shader_frame_deadline(self.frame_target.get(), now, interval, grid);
        self.frame_target.set(Some(deadline.target));
        let area = area.downgrade();
        self.next_frame
            .start(shader_frame_sleep(now, deadline.wake), move || {
                if let Some(area) = area.upgrade() {
                    area.queue_draw();
                }
            });
    }

    fn tick_every_frame(&self, area: &TerminalCanvas) {
        if self.tick.borrow().is_some() {
            return;
        }
        let tick = area.add_tick_callback(|area, _| {
            area.queue_draw();
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(tick));
    }

    fn stop_ticking(&self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    /// Follows the monitors of the surface showing `area`, once per surface.
    fn follow_monitors(&self, area: &TerminalCanvas) {
        let Some(surface) = area.native().and_then(|native| native.surface()) else {
            return;
        };
        let followed = self
            .monitors
            .borrow()
            .as_ref()
            .is_some_and(|monitors| monitors.surface == surface);
        if !followed {
            self.monitors.replace(Some(SurfaceMonitorRefresh::follow(
                &surface,
                &self.refresh_millihertz,
            )));
        }
    }
}

impl Drop for ShaderAnimation {
    fn drop(&mut self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }
}

/// Keeps a refresh at that of the monitor showing a surface, as GDK reports the surface entering
/// and leaving monitors.
struct SurfaceMonitorRefresh {
    surface: gdk::Surface,
    handlers: Vec<glib::SignalHandlerId>,
}

impl SurfaceMonitorRefresh {
    fn follow(surface: &gdk::Surface, refresh: &Rc<Cell<Option<NonZeroU32>>>) -> Self {
        refresh.set(surface_refresh_millihertz(surface));
        let handlers = vec![
            surface.connect_enter_monitor(monitors_changed(Rc::downgrade(refresh))),
            surface.connect_leave_monitor(monitors_changed(Rc::downgrade(refresh))),
        ];
        Self {
            surface: surface.clone(),
            handlers,
        }
    }
}

impl Drop for SurfaceMonitorRefresh {
    fn drop(&mut self) {
        for handler in self.handlers.drain(..) {
            self.surface.disconnect(handler);
        }
    }
}

/// Looks `refresh` up again for a surface that entered or left a monitor.
fn monitors_changed(
    refresh: Weak<Cell<Option<NonZeroU32>>>,
) -> impl Fn(&gdk::Surface, &gdk::Monitor) {
    move |surface, _| {
        let Some(refresh) = refresh.upgrade() else {
            return;
        };
        refresh.set(surface_refresh_millihertz(surface));
    }
}

/// The refresh rate of the monitor showing `surface`; `None` when GDK does not know it.
fn surface_refresh_millihertz(surface: &gdk::Surface) -> Option<NonZeroU32> {
    let monitor = surface.display().monitor_at_surface(surface)?;
    NonZeroU32::new(u32::try_from(monitor.refresh_rate()).ok()?)
}

/// Draws the terminal area each time a shader preview's synthetic cursor hops, so the hops show
/// even while no animation draws every frame.
pub(crate) struct CursorHopFrames {
    area: glib::WeakRef<TerminalCanvas>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl CursorHopFrames {
    pub(crate) fn new(area: &TerminalCanvas) -> Self {
        Self {
            area: area.downgrade(),
            timer: RefCell::new(None),
        }
    }

    /// Starts drawing every [`CursorMotion::HOP_INTERVAL`] from now, the moment a motion
    /// started, or stops.
    pub(crate) fn set_hopping(&self, hopping: bool) {
        if hopping == self.timer.borrow().is_some() {
            return;
        }
        if !hopping {
            if let Some(timer) = self.timer.take() {
                timer.remove();
            }
            return;
        }
        let area = self.area.clone();
        let timer = glib::timeout_add_local(CursorMotion::HOP_INTERVAL, move || {
            // Dropping the frames removes the timer first.
            if let Some(area) = area.upgrade() {
                area.queue_draw();
            }
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(timer));
    }
}

impl Drop for CursorHopFrames {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

/// Whether `custom-shader-animation` lets an animated shader run on a surface whose focus is
/// `focused`.
pub(crate) fn animation_allowed(mode: CustomShaderAnimation, focused: bool) -> bool {
    match mode {
        CustomShaderAnimation::Disabled => false,
        CustomShaderAnimation::Focused => focused,
        CustomShaderAnimation::Always => true,
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use super::*;

    fn target(frames_per_second: u16) -> ShaderFrameRate {
        ShaderFrameRate::Target(NonZeroU16::new(frames_per_second).unwrap())
    }

    fn millihertz(rate: u32) -> Option<NonZeroU32> {
        NonZeroU32::new(rate)
    }

    fn frames_per_second(rate: ShaderFrameRate, refresh: Option<NonZeroU32>) -> Option<u128> {
        shader_frame_interval(rate, refresh).map(|interval| {
            let interval_us = interval.as_micros();
            (1_000_000 + interval_us / 2) / interval_us
        })
    }

    /// A display on a fake clock: frames present on its first vblank at or after they start, and
    /// `refresh_info` answers as the frame clock does, from whole microseconds of refresh.
    #[derive(Clone, Copy)]
    struct FakeDisplay {
        refresh_millihertz: u64,
        first_vblank_us: u64,
    }

    impl FakeDisplay {
        fn new(refresh_millihertz: u32, first_vblank_us: u64) -> Self {
            Self {
                refresh_millihertz: u64::from(refresh_millihertz),
                first_vblank_us,
            }
        }

        const fn refresh_us(self) -> u64 {
            1_000_000_000 / self.refresh_millihertz
        }

        fn vblank_us(self, index: u64) -> u64 {
            self.first_vblank_us + index * 1_000_000_000 / self.refresh_millihertz
        }

        fn vblank_index_at_or_after(self, time: MonotonicTime) -> u64 {
            let since_first_us = time.0.saturating_sub(self.first_vblank_us);
            (since_first_us * self.refresh_millihertz).div_ceil(1_000_000_000)
        }

        fn refresh_info(self, now: MonotonicTime) -> (i64, i64) {
            let upcoming = self.vblank_index_at_or_after(now);
            let last_presented = self.vblank_us(upcoming.saturating_sub(1));
            let predicted = last_presented + self.refresh_us();
            (
                i64::try_from(self.refresh_us()).unwrap(),
                i64::try_from(predicted).unwrap(),
            )
        }

        fn grid(self, now: MonotonicTime) -> Option<PresentationGrid> {
            PresentationGrid::from_refresh_info(self.refresh_info(now))
        }
    }

    /// The capped loop on a fake clock: a frame starts at its wake or, as GDK's minimum frame gap
    /// has it, no sooner than a refresh after the last, and schedules the next once drawn.
    struct FakeAnimation {
        previous_target: Option<MonotonicTime>,
        frame_started: MonotonicTime,
    }

    impl FakeAnimation {
        const fn new() -> Self {
            Self {
                previous_target: None,
                frame_started: MonotonicTime(1_000_000_000),
            }
        }

        /// Draws the frame due now and returns the vblank it presents on.
        fn draw(
            &mut self,
            display: FakeDisplay,
            interval: Duration,
            draw_us: u64,
            wake_late_us: u64,
        ) -> u64 {
            let presented = display.vblank_index_at_or_after(self.frame_started);
            let now = MonotonicTime(self.frame_started.0 + draw_us);
            let deadline =
                shader_frame_deadline(self.previous_target, now, interval, display.grid(now));
            self.previous_target = Some(deadline.target);
            let frame_gap_ends = self.frame_started.0 + display.refresh_us();
            self.frame_started = MonotonicTime(
                (deadline.wake.0 + wake_late_us)
                    .max(now.0)
                    .max(frame_gap_ends),
            );
            presented
        }

        /// Something other than the shader asks for a frame, which starts `at` this moment.
        const fn content_changes(&mut self, at: MonotonicTime) {
            self.frame_started = at;
        }
    }

    fn spacings(vblanks: &[u64]) -> Vec<u64> {
        vblanks.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    fn interval_at(target_rate: u16, refresh: u32) -> Duration {
        shader_frame_interval(target(target_rate), millihertz(refresh)).unwrap()
    }

    /// A repeatable spread over `0..=jitter_max_us`, standing in for a loaded main loop.
    const fn spread(frame: u64, step: u64, jitter_max_us: u64) -> u64 {
        frame * step % (jitter_max_us + 1)
    }

    #[test]
    fn the_rate_is_the_highest_at_or_below_the_target_that_divides_the_refresh() {
        for (refresh, target_rate, expected) in [
            (144_000, 60, 48),
            (60_000, 60, 60),
            (120_000, 60, 60),
            (240_000, 60, 60),
            (165_000, 60, 55),
            (75_000, 60, 38),
            (144_000, 30, 29),
            (144_000, 120, 72),
            (30_000, 60, 30),
            // Panels and modes that report just off a round rate.
            (59_940, 60, 60),
            (60_020, 60, 60),
            (143_856, 60, 48),
        ] {
            assert_eq!(
                frames_per_second(target(target_rate), millihertz(refresh)),
                Some(expected),
                "{target_rate} fps at {refresh} mHz"
            );
        }
    }

    #[test]
    fn an_unknown_refresh_keeps_the_target_and_uncapped_draws_every_tick() {
        assert_eq!(frames_per_second(target(60), None), Some(60));
        assert_eq!(frames_per_second(target(48), None), Some(48));
        assert_eq!(
            shader_frame_interval(ShaderFrameRate::Uncapped, millihertz(144_000)),
            None
        );
    }

    #[test]
    fn at_144_hz_target_60_presents_every_third_refresh() {
        let display = FakeDisplay::new(144_000, 123);
        let interval = interval_at(60, 144_000);
        let mut animation = FakeAnimation::new();
        // Long enough for the refresh the clock rounds down to whole microseconds to walk a
        // schedule that stopped snapping to the reported phase across a boundary.
        let vblanks: Vec<u64> = (0..10_000)
            .map(|_| animation.draw(display, interval, 0, 0))
            .collect();
        assert_eq!(spacings(&vblanks), vec![3; 9_999]);
    }

    #[test]
    fn at_144_hz_target_60_jitter_under_half_a_refresh_keeps_every_third_refresh() {
        let display = FakeDisplay::new(144_000, 123);
        let interval = interval_at(60, 144_000);
        let jitter_max_us = display.refresh_us() / 2 - 1;
        let jitters: [&dyn Fn(u64) -> (u64, u64); 4] = [
            &|_| (jitter_max_us, 0),
            &|_| (0, jitter_max_us),
            &|_| (jitter_max_us, jitter_max_us),
            &|frame| {
                (
                    spread(frame, 1_009, jitter_max_us),
                    spread(frame, 2_017, jitter_max_us),
                )
            },
        ];
        for jitter in jitters {
            let mut animation = FakeAnimation::new();
            let vblanks: Vec<u64> = (0..1_000)
                .map(|frame| {
                    let (draw_us, wake_late_us) = jitter(frame);
                    animation.draw(display, interval, draw_us, wake_late_us)
                })
                .collect();
            // The first frame starts wherever the animation began.
            assert_eq!(spacings(&vblanks[1..]), vec![3; 998]);
        }
    }

    #[test]
    fn at_60_hz_target_60_presents_every_refresh() {
        let display = FakeDisplay::new(60_000, 123);
        let interval = interval_at(60, 60_000);
        let jitter_max_us = display.refresh_us() / 2 - 1;
        for jitter_us in [0, jitter_max_us] {
            let mut animation = FakeAnimation::new();
            let vblanks: Vec<u64> = (0..1_000)
                .map(|_| animation.draw(display, interval, jitter_us, jitter_us))
                .collect();
            assert_eq!(spacings(&vblanks[1..]), vec![1; 998]);
        }
    }

    #[test]
    fn a_refresh_slightly_off_the_reported_rate_keeps_the_divisor() {
        for (reported, actual, expected) in [
            (144_000, 143_856, 3),
            (143_856, 144_000, 3),
            (60_000, 59_940, 1),
            (59_940, 60_020, 1),
        ] {
            let display = FakeDisplay::new(actual, 123);
            let interval = interval_at(60, reported);
            let mut animation = FakeAnimation::new();
            let vblanks: Vec<u64> = (0..1_000)
                .map(|_| animation.draw(display, interval, 0, 0))
                .collect();
            assert_eq!(
                spacings(&vblanks),
                vec![expected; 999],
                "{reported} mHz reported, {actual} mHz actual"
            );
        }
    }

    #[test]
    fn a_refresh_change_takes_effect_and_relocks_to_the_new_phase() {
        // Right after a move the interval can still come from the old refresh while frames present
        // on the new one.
        for (from, to, spacing_on_old_interval, spacing_on_new_interval) in
            [(144_000, 60_000, 2, 1), (60_000, 144_000, 3, 3)]
        {
            let old_display = FakeDisplay::new(from, 123);
            let new_display = FakeDisplay::new(to, 4_321);
            let old_interval = interval_at(60, from);
            let new_interval = interval_at(60, to);
            let mut animation = FakeAnimation::new();
            for _ in 0..50 {
                animation.draw(old_display, old_interval, 0, 0);
            }
            animation.draw(new_display, old_interval, 0, 0);
            let on_old_interval: Vec<u64> = (0..10)
                .map(|_| animation.draw(new_display, old_interval, 0, 0))
                .collect();
            assert_eq!(
                spacings(&on_old_interval),
                vec![spacing_on_old_interval; 9],
                "{from} to {to} mHz, on the old interval"
            );
            animation.draw(new_display, new_interval, 0, 0);
            let on_new_interval: Vec<u64> = (0..10)
                .map(|_| animation.draw(new_display, new_interval, 0, 0))
                .collect();
            assert_eq!(
                spacings(&on_new_interval),
                vec![spacing_on_new_interval; 9],
                "{from} to {to} mHz, on the new interval"
            );
        }
    }

    #[test]
    fn an_unknown_refresh_holds_the_target_rate_without_drift() {
        let interval = shader_frame_interval(target(60), None).unwrap();
        let interval_us = u64::try_from(interval.as_micros()).unwrap();
        let start = MonotonicTime(1_000_000_000);
        let mut frame_started = start;
        let mut previous_target = None;
        for frame in 0..10_000 {
            let draw_us = spread(frame, 1_009, 5_000);
            let now = MonotonicTime(frame_started.0 + draw_us);
            let deadline = shader_frame_deadline(previous_target, now, interval, None);
            assert_eq!(deadline.target.0, start.0 + (frame + 1) * interval_us);
            assert_eq!(deadline.wake, deadline.target);
            previous_target = Some(deadline.target);
            frame_started = MonotonicTime(deadline.wake.0 + spread(frame, 2_017, 1_000));
        }
    }

    #[test]
    fn a_long_stall_resynchronizes_without_a_burst() {
        let display = FakeDisplay::new(144_000, 123);
        let interval = interval_at(60, 144_000);
        let mut animation = FakeAnimation::new();
        for _ in 0..50 {
            animation.draw(display, interval, 0, 0);
        }
        let stalled = animation.draw(display, interval, 2_000_000, 0);
        let vblanks: Vec<u64> = (0..100)
            .map(|_| animation.draw(display, interval, 0, 0))
            .collect();
        // The stalled frame finished drawing two seconds on, and the frame after it waited.
        assert!(vblanks[0] > stalled + 288);
        assert_eq!(spacings(&vblanks), vec![3; 99]);

        let interval = shader_frame_interval(target(60), None).unwrap();
        let interval_us = u64::try_from(interval.as_micros()).unwrap();
        let previous_target = Some(MonotonicTime(1_000_000_000));
        let now = MonotonicTime(1_002_000_000);
        let deadline = shader_frame_deadline(previous_target, now, interval, None);
        assert_eq!(deadline.target.0, now.0 + interval_us);
    }

    #[test]
    fn a_frame_late_by_most_of_the_spacing_restarts_instead_of_catching_up() {
        let interval = interval_at(60, 144_000);
        let grid = Some(PresentationGrid {
            phase_us: 0,
            refresh_us: 6_944,
        });
        let previous_target = Some(MonotonicTime(694_400));

        let late = shader_frame_deadline(previous_target, MonotonicTime(710_788), interval, grid);
        assert_eq!(late.target, MonotonicTime(715_232 + 3 * 6_944));

        let one_refresh_late =
            shader_frame_deadline(previous_target, MonotonicTime(701_244), interval, grid);
        assert_eq!(one_refresh_late.target, MonotonicTime(694_400 + 3 * 6_944));

        let interval = shader_frame_interval(target(60), None).unwrap();
        let interval_us = u64::try_from(interval.as_micros()).unwrap();
        let previous_target = Some(MonotonicTime(1_000_000));

        let now = MonotonicTime(1_000_000 + interval_us * 9 / 10);
        let late = shader_frame_deadline(previous_target, now, interval, None);
        assert_eq!(late.target.0, now.0 + interval_us);

        let now = MonotonicTime(1_000_000 + interval_us / 4);
        let slightly_late = shader_frame_deadline(previous_target, now, interval, None);
        assert_eq!(slightly_late.target.0, 1_000_000 + interval_us);
    }

    #[test]
    fn a_content_frame_counts_as_the_shaders_and_the_next_target_stays_on_the_refresh_phase() {
        let display = FakeDisplay::new(144_000, 123);
        let interval = interval_at(60, 144_000);
        let mut animation = FakeAnimation::new();
        let mut last = 0;
        for _ in 0..50 {
            last = animation.draw(display, interval, 0, 0);
        }
        // Typing lands between shader frames, a refresh and a bit after the last.
        animation.content_changes(MonotonicTime(
            display.vblank_us(last) + display.refresh_us() + 1_000,
        ));
        let content = animation.draw(display, interval, 500, 0);
        assert_eq!(content, last + 2);
        let vblanks: Vec<u64> = (0..100)
            .map(|_| animation.draw(display, interval, 0, 0))
            .collect();
        assert_eq!(vblanks[0], content + 3);
        assert_eq!(spacings(&vblanks), vec![3; 99]);
    }

    #[test]
    fn the_frame_clocks_refresh_picks_the_rate() {
        for (refresh_us, expected) in [(6_944, 48), (16_667, 60), (16_683, 60), (8_333, 60)] {
            let grid = PresentationGrid {
                phase_us: 0,
                refresh_us,
            };
            assert_eq!(
                frames_per_second(target(60), grid.refresh_millihertz()),
                Some(expected),
                "{refresh_us} µs"
            );
        }
    }

    #[test]
    fn the_frame_clock_without_a_presentation_time_gives_no_grid() {
        // What the frame clock answers on Xvfb: its default refresh and no presentation.
        assert_eq!(PresentationGrid::from_refresh_info((16_667, 0)), None);
        assert_eq!(PresentationGrid::from_refresh_info((0, 1_000)), None);
        assert!(PresentationGrid::from_refresh_info((6_944, 1_000)).is_some());
    }

    #[test]
    fn the_sleep_is_whole_milliseconds_and_never_ends_before_the_wake() {
        let now = MonotonicTime(1_000_000);
        for (wake, expected) in [
            (1_000_000, 0),
            (1_000_001, 1),
            (1_001_000, 1),
            (1_017_361, 18),
        ] {
            assert_eq!(
                shader_frame_sleep(now, MonotonicTime(wake)),
                Duration::from_millis(expected)
            );
        }
        assert_eq!(
            shader_frame_sleep(now, MonotonicTime(999_000)),
            Duration::ZERO
        );
    }

    #[test]
    fn the_animation_setting_follows_ghostty() {
        for focused in [false, true] {
            assert!(!animation_allowed(CustomShaderAnimation::Disabled, focused));
            assert!(animation_allowed(CustomShaderAnimation::Always, focused));
            assert_eq!(
                animation_allowed(CustomShaderAnimation::Focused, focused),
                focused
            );
        }
    }
}
