//! Paces the frames the render thread draws while an animated custom shader runs, as Ghostty
//! 1.4.0's renderer thread runs its animation timer (`armAnimationTimer` in
//! `src/renderer/Thread.zig`), at the rate `custom-shader-fps` sets, and at each hop of a shader
//! preview's synthetic cursor. Without either the render thread draws only when something changes.
//!
//! A capped rate sleeps until an absolute deadline a whole interval after the last frame's, so the
//! rate holds without drift, and the interval spans a whole number of refreshes, so the frames'
//! spacing on screen stays even. The render thread draws as the deadline passes and wakes the main
//! thread, whose idle frame clock paints as soon as asked once its minimum frame gap has passed, so
//! the wake decides which refresh a frame lands on. The wakes keep no phase with the refreshes:
//! GTK 4.24's `gdk_frame_clock_get_refresh_info` reports a presentation time only once it is over
//! 150 ms old, and wakes aligned to the presentation times in the frame clock's timings landed
//! fewer frames on cadence in a private GNOME Shell. An uncapped rate draws once a refresh. The
//! rate paces only these frames: anything else that changes the terminal draws at once, and a
//! frame it draws counts as the shader's.
//!
//! The refresh the rate divides is that of the monitor showing the surface, which
//! [`MonitorRefresh`] follows through the surface's monitor enter and leave signals.

use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::ghostty::config::{CustomShaderAnimation, ShaderFrameRate};
use mimux_terminal_renderer::shadertoy::cursor_motion::CursorMotion;

const MILLIHERTZ_PER_HERTZ: u64 = 1_000;
const MICROSECONDS_PER_SECOND: u64 = 1_000_000;
/// A refresh's period in microseconds times its rate in millihertz.
const MICROSECOND_MILLIHERTZ_PER_REFRESH: u64 = MICROSECONDS_PER_SECOND * MILLIHERTZ_PER_HERTZ;
const MICROSECONDS_PER_MILLISECOND: u64 = 1_000;
/// A refresh just off a round rate, as 59.94 Hz or 60.02 Hz is, still counts as that rate.
const REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ: u64 = 10;
/// The refresh an uncapped rate draws at when the monitor's is unknown.
const REFRESH_UNKNOWN_INTERVAL: Duration = Duration::from_micros(16_667);

/// The time between frames at `rate` on a display refreshing at `refresh_millihertz`, or `None` to
/// draw once a refresh: the lowest rate at or above the target that divides the refresh evenly,
/// every refresh when the refresh is at or below the target, or the target itself when the refresh
/// is unknown.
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
        u64::from(target.get()) * (MILLIHERTZ_PER_HERTZ - REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ);
    let divisor = (refresh / target_tolerated).max(1);
    Some(Duration::from_micros(
        divisor * MICROSECOND_MILLIHERTZ_PER_REFRESH / refresh,
    ))
}

/// A moment in microseconds since a [`ShaderPacing`] began.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MonotonicTime(u64);

/// When the frame after one drawn at `now` is due, `previous_due` being when that frame was due.
/// A frame drawn early, as for a change to the terminal, counts from when it was drawn, and one
/// late by up to half the interval from when it was due, so a draw or a wake that runs a little
/// late keeps the rate. A later frame restarts the schedule from itself, as the next one would
/// otherwise follow it too closely.
fn shader_frame_due(
    previous_due: Option<MonotonicTime>,
    now: MonotonicTime,
    interval: Duration,
) -> MonotonicTime {
    let interval_us = u64::try_from(interval.as_micros()).unwrap_or(u64::MAX);
    let drawn_for = previous_due.map_or(now, |previous| previous.min(now));
    let late_us = now.0 - drawn_for.0;
    let counted_from = if late_us <= interval_us / 2 {
        drawn_for
    } else {
        now
    };
    MonotonicTime(counted_from.0.saturating_add(interval_us))
}

/// How long to sleep from `now` until `wake`, in the whole milliseconds the render thread's
/// timer holds, rounded up so it never fires before `wake`.
fn shader_frame_sleep(now: MonotonicTime, wake: MonotonicTime) -> Duration {
    Duration::from_millis(
        wake.0
            .saturating_sub(now.0)
            .div_ceil(MICROSECONDS_PER_MILLISECOND),
    )
}

/// When the render thread draws an animated shader's next frame.
pub(crate) struct ShaderPacing {
    /// The moment [`MonotonicTime`] counts from.
    epoch: Instant,
    /// When the next capped frame is due.
    due: Option<MonotonicTime>,
    /// When the render thread wakes for it.
    wake: Option<Instant>,
}

impl ShaderPacing {
    pub(crate) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            due: None,
            wake: None,
        }
    }

    /// Follows a frame just drawn at `now`, whatever asked for it: schedules the shader's next
    /// frame at `rate` on a monitor refreshing at `refresh_millihertz` while `animating`, or
    /// stops.
    pub(crate) fn frame_drawn(
        &mut self,
        animating: bool,
        rate: ShaderFrameRate,
        refresh_millihertz: Option<NonZeroU32>,
        now: Instant,
    ) {
        if !animating {
            self.due = None;
            self.wake = None;
            return;
        }
        let interval = shader_frame_interval(rate, refresh_millihertz)
            .unwrap_or_else(|| refresh_interval(refresh_millihertz));
        let monotonic = MonotonicTime(
            u64::try_from(now.saturating_duration_since(self.epoch).as_micros())
                .unwrap_or(u64::MAX),
        );
        let due = shader_frame_due(self.due, monotonic, interval);
        self.due = Some(due);
        self.wake = Some(now + shader_frame_sleep(monotonic, due));
    }

    /// When the render thread wakes for the next frame, while the shader animates.
    pub(crate) const fn wake(&self) -> Option<Instant> {
        self.wake
    }

    /// Whether the next frame is due at `now`; the wake is spent then.
    pub(crate) fn take_due(&mut self, now: Instant) -> bool {
        let due = self.wake.is_some_and(|wake| wake <= now);
        if due {
            self.wake = None;
        }
        due
    }
}

/// The time between refreshes at `refresh_millihertz`, or 60 Hz's when it is unknown.
fn refresh_interval(refresh_millihertz: Option<NonZeroU32>) -> Duration {
    refresh_millihertz.map_or(REFRESH_UNKNOWN_INTERVAL, |refresh| {
        Duration::from_micros(MICROSECOND_MILLIHERTZ_PER_REFRESH / u64::from(refresh.get()))
    })
}

/// Follows the refresh of the monitor showing a surface, as GDK reports the surface entering and
/// leaving monitors.
pub(crate) struct MonitorRefresh {
    surface: gdk::Surface,
    handlers: Vec<glib::SignalHandlerId>,
}

impl MonitorRefresh {
    /// Calls `changed` with `surface`'s refresh now and whenever it enters or leaves a monitor.
    pub(crate) fn follow(
        surface: &gdk::Surface,
        changed: impl Fn(Option<NonZeroU32>) + Clone + 'static,
    ) -> Self {
        changed(surface_refresh_millihertz(surface));
        let entered = changed.clone();
        let handlers = vec![
            surface.connect_enter_monitor(move |surface, _| {
                entered(surface_refresh_millihertz(surface));
            }),
            surface.connect_leave_monitor(move |surface, _| {
                changed(surface_refresh_millihertz(surface));
            }),
        ];
        Self {
            surface: surface.clone(),
            handlers,
        }
    }
}

impl Drop for MonitorRefresh {
    fn drop(&mut self) {
        for handler in self.handlers.drain(..) {
            self.surface.disconnect(handler);
        }
    }
}

/// The refresh rate of the monitor showing `surface`; `None` when GDK does not know it.
fn surface_refresh_millihertz(surface: &gdk::Surface) -> Option<NonZeroU32> {
    let monitor = surface.display().monitor_at_surface(surface)?;
    NonZeroU32::new(u32::try_from(monitor.refresh_rate()).ok()?)
}

/// When the render thread draws the next hop of a shader preview's synthetic cursor, so the hops
/// show even while no animation draws every frame.
#[derive(Debug, Default)]
pub(crate) struct CursorHops {
    next: Option<Instant>,
}

impl CursorHops {
    /// Draws every [`CursorMotion::HOP_INTERVAL`] from `now`, the moment a motion started, or
    /// stops.
    pub(crate) fn set_hopping(&mut self, hopping: bool, now: Instant) {
        if hopping == self.next.is_some() {
            return;
        }
        self.next = hopping.then(|| now + CursorMotion::HOP_INTERVAL);
    }

    pub(crate) const fn wake(&self) -> Option<Instant> {
        self.next
    }

    /// Whether a hop is due at `now`; the next one follows an interval later.
    pub(crate) fn take_due(&mut self, now: Instant) -> bool {
        let Some(next) = self.next.filter(|next| *next <= now) else {
            return false;
        };
        let mut following = next + CursorMotion::HOP_INTERVAL;
        if following <= now {
            following = now + CursorMotion::HOP_INTERVAL;
        }
        self.next = Some(following);
        true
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

    fn microseconds(interval: Duration) -> u64 {
        u64::try_from(interval.as_micros()).unwrap()
    }

    /// A repeatable spread over `0..=jitter_max_us`, standing in for a loaded main loop.
    const fn spread(frame: u64, step: u64, jitter_max_us: u64) -> u64 {
        frame * step % (jitter_max_us + 1)
    }

    #[test]
    fn the_rate_is_the_lowest_at_or_above_the_target_that_divides_the_refresh() {
        for (refresh, target_rate, expected) in [
            (144_000, 60, 72),
            (60_000, 60, 60),
            (120_000, 60, 60),
            (240_000, 60, 60),
            (165_000, 60, 83),
            (75_000, 60, 75),
            (144_000, 30, 36),
            (144_000, 48, 48),
            (144_000, 120, 144),
            (30_000, 60, 30),
            // Panels and modes that report just off a round rate.
            (59_940, 60, 60),
            (60_020, 60, 60),
            (119_880, 60, 60),
            (143_856, 60, 72),
            (143_981, 60, 72),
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
    fn frames_late_by_up_to_half_the_interval_keep_the_schedule_without_drift() {
        for refresh in [None, millihertz(144_000), millihertz(59_940)] {
            let interval = shader_frame_interval(target(60), refresh).unwrap();
            let interval_us = microseconds(interval);
            let start = MonotonicTime(1_000_000_000);
            let mut frame_started = start;
            let mut due = None;
            for frame in 0..10_000 {
                let now = MonotonicTime(frame_started.0 + spread(frame, 1_009, interval_us / 4));
                let next = shader_frame_due(due, now, interval);
                assert_eq!(next.0, start.0 + (frame + 1) * interval_us, "{refresh:?}");
                due = Some(next);
                frame_started = MonotonicTime(next.0 + spread(frame, 2_017, interval_us / 4));
            }
        }
    }

    #[test]
    fn a_frame_late_by_over_half_the_interval_restarts_the_schedule_from_itself() {
        let interval = shader_frame_interval(target(60), millihertz(144_000)).unwrap();
        let interval_us = microseconds(interval);
        let due = MonotonicTime(1_000_000);
        let half_late = MonotonicTime(due.0 + interval_us / 2);
        assert_eq!(
            shader_frame_due(Some(due), half_late, interval),
            MonotonicTime(due.0 + interval_us)
        );
        for late in [
            half_late.0 + 1,
            due.0 + interval_us * 9 / 10,
            due.0 + 2_000_000,
        ] {
            assert_eq!(
                shader_frame_due(Some(due), MonotonicTime(late), interval),
                MonotonicTime(late + interval_us)
            );
        }
    }

    #[test]
    fn a_frame_drawn_early_counts_as_the_shaders_and_the_next_follows_it_by_the_interval() {
        let interval = shader_frame_interval(target(48), millihertz(144_000)).unwrap();
        let interval_us = microseconds(interval);
        let due = MonotonicTime(1_000_000);
        let typed = MonotonicTime(due.0 - interval_us / 3);
        assert_eq!(
            shader_frame_due(Some(due), typed, interval),
            MonotonicTime(typed.0 + interval_us)
        );
        let first = MonotonicTime(5_000_000);
        assert_eq!(
            shader_frame_due(None, first, interval),
            MonotonicTime(first.0 + interval_us)
        );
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
