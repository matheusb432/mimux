//! Paces the frames the render thread draws while an animated custom shader runs, as Ghostty
//! 1.4.0's renderer thread runs its animation timer (`armAnimationTimer` in
//! `src/renderer/Thread.zig`), at the rate `custom-shader-fps` sets, and at each hop of a shader
//! preview's synthetic cursor. Without either the render thread draws only when something changes.
//!
//! A capped rate's interval spans a whole number of refreshes, so the frames' spacing on screen
//! stays even, and an uncapped rate draws once a refresh. A drawn frame wakes the main thread,
//! whose canvas takes it in the next cycle of the window's frame clock; the main thread reports
//! each cycle's start to the render thread through [`FrameClockTicks`]. How the render thread meets
//! the rate depends on whether that clock paints on every refresh:
//!
//! - While it does, for the shader's own frames or for another animation in the window, a frame
//!   whose wake reaches the main thread just after a cycle began shows a whole refresh later. So
//!   the render thread draws each frame right after a cycle, for the next one, choosing the cycle
//!   nearest the frame's due time, and counts the next due time from the cycle the frame shows in,
//!   which keeps the spacing on the clock's own refreshes. A timer a refresh past the due time
//!   draws the frame once the cycles stop.
//! - Otherwise the clock is idle between frames and paints as soon as asked once its minimum frame
//!   gap has passed, so the render thread sleeps until an absolute deadline a whole interval after
//!   the last frame's, which holds the rate without drift, and its wake decides which refresh a
//!   frame lands on. These wakes keep no phase with the refreshes: GTK 4.24's
//!   `gdk_frame_clock_get_refresh_info` reports a presentation time only once it is over 150 ms
//!   old, and wakes aligned to the presentation times in the frame clock's timings landed fewer
//!   frames on cadence in a private GNOME Shell.
//!
//! The rate paces only these frames: anything else that changes the terminal draws at once, and a
//! frame it draws counts as the shader's when the shaders ran in it. A frame drawn between the
//! shader's frames only to move the glass shows the shaders' [held
//! output](mimux_terminal_renderer::opengl::ShaderClock::Hold) and leaves the shader's next frame
//! where it was.
//!
//! The refresh the rate divides is that of the monitor showing the surface, which
//! [`MonitorRefresh`] follows through the surface's monitor enter and leave signals.

use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::ghostty::config::{CustomShaderAnimation, ShaderFrameRate};
use mimux_terminal_renderer::{
    opengl::{CustomShaderOutput, ShaderClock},
    shadertoy::cursor_motion::CursorMotion,
};

const MILLIHERTZ_PER_HERTZ: u64 = 1_000;
const SAVER_FPS_MAX: u64 = 30;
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

#[derive(Clone, Copy)]
pub(crate) enum ShaderPower {
    Normal,
    Saver,
}

impl ShaderPower {
    pub(crate) fn background_interval(self, clock: ShaderClock) -> Option<Duration> {
        match (self, clock) {
            (Self::Normal, _) => None,
            // Aim for alternate animation ticks, allowing for frame clock jitter.
            (Self::Saver, ShaderClock::Advance) => Some(Duration::from_millis(50)),
            // Let typing skip a lighting update. Sustained output can keep pushing
            // the next animation tick back, so bound how long its light stands still.
            (Self::Saver, ShaderClock::Hold) => Some(Duration::from_millis(100)),
        }
    }

    fn interval(self, rate: ShaderFrameRate, refresh: Option<NonZeroU32>) -> Duration {
        let configured =
            shader_frame_interval(rate, refresh).unwrap_or_else(|| refresh_interval(refresh));
        if matches!(self, Self::Normal) {
            return configured;
        }
        // Round the divisor up so a 144 Hz screen runs at 28.8 fps instead of 36.
        let minimum = refresh.map_or_else(
            || Duration::from_micros(MICROSECONDS_PER_SECOND / SAVER_FPS_MAX),
            |refresh| {
                let refresh = u64::from(refresh.get());
                let divisor = refresh.div_ceil(
                    SAVER_FPS_MAX * (MILLIHERTZ_PER_HERTZ + REFRESH_TOLERANCE_MILLIHERTZ_PER_HERTZ),
                );
                Duration::from_micros(divisor * MICROSECOND_MILLIHERTZ_PER_REFRESH / refresh)
            },
        );
        configured.max(minimum)
    }
}

/// A moment in microseconds since a [`ShaderPacing`] began.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MonotonicTime(u64);

impl MonotonicTime {
    fn after(self, span: Duration) -> Self {
        Self(self.0.saturating_add(duration_us(span)))
    }
}

fn duration_us(span: Duration) -> u64 {
    u64::try_from(span.as_micros()).unwrap_or(u64::MAX)
}

/// When the frame after one drawn at `now` is due, `previous_due` being when that frame was due,
/// while the frame clock is idle between frames. A frame drawn early, as for a change to the
/// terminal, counts from when it was drawn, and one late by up to half the interval from when it
/// was due, so a draw or a wake that runs a little late keeps the rate. A later frame restarts the
/// schedule from itself, as the next one would otherwise follow it too closely.
fn shader_frame_due(
    previous_due: Option<MonotonicTime>,
    now: MonotonicTime,
    interval: Duration,
) -> MonotonicTime {
    let interval_us = duration_us(interval);
    let drawn_for = previous_due.map_or(now, |previous| previous.min(now));
    let late_us = now.0 - drawn_for.0;
    let counted_from = if late_us <= interval_us / 2 {
        drawn_for
    } else {
        now
    };
    counted_from.after(interval)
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

/// How far apart a frame clock's cycles may begin, and how long ago its latest may have begun,
/// for it to count as painting on every refresh: a refresh and a half, which a cycle that begins
/// a little late stays within and a skipped refresh exceeds.
fn clock_cycle_gap_max_us(refresh: Duration) -> u64 {
    let refresh_us = duration_us(refresh);
    refresh_us.saturating_add(refresh_us / 2)
}

/// Whether a frame clock whose last two cycles began at `previous` and `latest` paints on every
/// refresh at `now`.
fn clock_paints_every_refresh(
    previous: MonotonicTime,
    latest: MonotonicTime,
    now: MonotonicTime,
    refresh: Duration,
) -> bool {
    let gap_max_us = clock_cycle_gap_max_us(refresh);
    latest.0.saturating_sub(previous.0) <= gap_max_us
        && now.0.saturating_sub(latest.0) <= gap_max_us
}

/// The start of the cycle a frame drawn at `now` shows in, while the frame clock paints on every
/// refresh and its latest cycle began at `latest`: the first a whole number of refreshes after
/// `latest` that begins at or after `now`.
fn shader_frame_shown_cycle(
    latest: MonotonicTime,
    now: MonotonicTime,
    refresh: Duration,
) -> MonotonicTime {
    let refresh_us = duration_us(refresh).max(1);
    let refreshes = now.0.saturating_sub(latest.0).div_ceil(refresh_us).max(1);
    MonotonicTime(
        latest
            .0
            .saturating_add(refreshes.saturating_mul(refresh_us)),
    )
}

/// Whether a frame drawn just after a cycle that began at `latest`, which shows in the cycle after
/// it, shows in the cycle nearest `due` or a later one.
fn shader_frame_due_next_cycle(
    due: MonotonicTime,
    latest: MonotonicTime,
    refresh: Duration,
) -> bool {
    let refresh_us = duration_us(refresh);
    due.0
        <= latest
            .0
            .saturating_add(refresh_us.saturating_add(refresh_us / 2))
}

/// The starts of the latest two cycles of a surface's frame clock, which the main thread reports
/// and the render thread paces an animated shader by.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameClockTicks {
    latest: Option<Instant>,
    previous: Option<Instant>,
}

impl FrameClockTicks {
    /// Follows a cycle that began at `started`.
    pub(crate) fn cycle_started(&mut self, started: Instant) {
        self.previous = self.latest.replace(started);
    }
}

/// When the render thread draws an animated shader's next frame.
pub(crate) struct ShaderPacing {
    /// The moment [`MonotonicTime`] counts from.
    epoch: Instant,
    /// When the next frame is due.
    due: Option<MonotonicTime>,
    /// When the render thread wakes for it: at the due time while the frame clock is idle, and a
    /// refresh after it while the clock's cycles decide.
    wake: Option<Instant>,
    /// Whether the next frame was found due and not drawn yet.
    owed: bool,
}

impl ShaderPacing {
    pub(crate) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            due: None,
            wake: None,
            owed: false,
        }
    }

    fn monotonic(&self, at: Instant) -> MonotonicTime {
        MonotonicTime(duration_us(at.saturating_duration_since(self.epoch)))
    }

    fn instant(&self, at: MonotonicTime) -> Instant {
        self.epoch + Duration::from_micros(at.0)
    }

    /// When the latest cycle in `ticks` began, while they show the frame clock painting on every
    /// refresh at `now`.
    fn latest_cycle(
        &self,
        ticks: FrameClockTicks,
        now: MonotonicTime,
        refresh: Duration,
    ) -> Option<MonotonicTime> {
        let (Some(latest), Some(previous)) = (ticks.latest, ticks.previous) else {
            return None;
        };
        let (latest, previous) = (self.monotonic(latest), self.monotonic(previous));
        clock_paints_every_refresh(previous, latest, now, refresh).then_some(latest)
    }

    /// The clock of the next frame drawn: one that advances the shader for a frame found due, or
    /// the first while `animating` before the pacing follows the animation, and one that holds it
    /// for others, which may show the shaders' held output.
    pub(crate) const fn clock(&self, animating: bool) -> ShaderClock {
        if self.owed || (animating && self.due.is_none()) {
            ShaderClock::Advance
        } else {
            ShaderClock::Hold
        }
    }

    /// Follows a frame just drawn at `now`, whatever asked for it, which showed `output` of the
    /// shaders: schedules the shader's next frame at `rate` on a monitor refreshing at
    /// `refresh_millihertz`, whose frame clock's cycles are `ticks`, while `animating`, or
    /// stops. A frame that showed the held output keeps the next frame where it was.
    pub(crate) fn frame_drawn(
        &mut self,
        (animating, output): (bool, CustomShaderOutput),
        (rate, power): (ShaderFrameRate, ShaderPower),
        refresh_millihertz: Option<NonZeroU32>,
        ticks: FrameClockTicks,
        now: Instant,
    ) {
        if !animating {
            self.due = None;
            self.wake = None;
            self.owed = false;
            return;
        }
        if output == CustomShaderOutput::Held {
            return;
        }
        self.owed = false;
        let refresh = refresh_interval(refresh_millihertz);
        let interval = power.interval(rate, refresh_millihertz);
        let monotonic = self.monotonic(now);
        if let Some(latest) = self.latest_cycle(ticks, monotonic, refresh) {
            let due = shader_frame_shown_cycle(latest, monotonic, refresh).after(interval);
            self.due = Some(due);
            self.wake = Some(self.instant(due.after(refresh)));
        } else {
            let due = shader_frame_due(self.due, monotonic, interval);
            self.due = Some(due);
            self.wake = Some(now + shader_frame_sleep(monotonic, due));
        }
    }

    /// Whether the render thread hears the frame clock's cycles, which it does while the shader
    /// animates.
    pub(crate) const fn follows_cycles(&self) -> bool {
        self.due.is_some()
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
            self.owed = true;
        }
        due
    }

    /// Whether the next frame is due on the cycle after the latest in `ticks`, heard at `now`
    /// on a monitor refreshing at `refresh_millihertz`; the wake is spent then.
    pub(crate) fn take_due_next_cycle(
        &mut self,
        ticks: FrameClockTicks,
        refresh_millihertz: Option<NonZeroU32>,
        now: Instant,
    ) -> bool {
        let Some(due) = self.due else {
            return false;
        };
        let refresh = refresh_interval(refresh_millihertz);
        let due_next_cycle = self
            .latest_cycle(ticks, self.monotonic(now), refresh)
            .is_some_and(|latest| shader_frame_due_next_cycle(due, latest, refresh));
        if due_next_cycle {
            self.wake = None;
            self.owed = true;
        }
        due_next_cycle
    }
}

/// The time between refreshes at `refresh_millihertz`, or 60 Hz's when it is unknown.
pub(crate) fn refresh_interval(refresh_millihertz: Option<NonZeroU32>) -> Duration {
    refresh_millihertz.map_or(REFRESH_UNKNOWN_INTERVAL, |refresh| {
        Duration::from_micros(MICROSECOND_MILLIHERTZ_PER_REFRESH / u64::from(refresh.get()))
    })
}

pub(crate) struct PowerProfileWatch {
    monitor: gio::PowerProfileMonitor,
    handler: Option<glib::SignalHandlerId>,
}

impl PowerProfileWatch {
    pub(crate) fn follow(changed: impl Fn(ShaderPower) + 'static) -> Self {
        let monitor = gio::PowerProfileMonitor::get_default();
        let publish = move |monitor: &gio::PowerProfileMonitor| {
            changed(if monitor.is_power_saver_enabled() {
                ShaderPower::Saver
            } else {
                ShaderPower::Normal
            });
        };
        publish(&monitor);
        let handler = monitor.connect_power_saver_enabled_notify(publish);
        Self {
            monitor,
            handler: Some(handler),
        }
    }
}

impl Drop for PowerProfileWatch {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.monitor.disconnect(handler);
        }
    }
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
    fn input_can_reuse_lighting_until_the_next_animation_tick() {
        let advance = ShaderPower::Saver.background_interval(ShaderClock::Advance);
        let input = ShaderPower::Saver.background_interval(ShaderClock::Hold);
        assert!(input > advance);
        assert_eq!(
            ShaderPower::Normal.background_interval(ShaderClock::Hold),
            None
        );
    }

    #[test]
    fn power_saver_caps_animation_to_whole_refreshes_and_keeps_slower_rates() {
        for (refresh, rate, expected_us) in [
            (60_000, target(60), 33_333),
            (144_000, ShaderFrameRate::Uncapped, 34_722),
            (60_020, target(60), 33_322),
            (60_000, target(15), 66_666),
            (24_000, target(60), 41_666),
            (0, ShaderFrameRate::Uncapped, 33_333),
            (0, target(10), 100_000),
        ] {
            let interval = ShaderPower::Saver.interval(rate, millihertz(refresh));
            assert_eq!(interval.as_micros(), expected_us);
        }
        assert_eq!(
            ShaderPower::Normal.interval(target(60), millihertz(144_000)),
            Duration::from_micros(13_888)
        );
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

    const REFRESH_60_HZ: Duration = Duration::from_micros(16_666);
    const REFRESH_144_HZ: Duration = Duration::from_micros(6_944);

    #[test]
    fn the_clock_paints_every_refresh_while_its_cycles_begin_within_a_refresh_and_a_half() {
        let refresh_us = microseconds(REFRESH_60_HZ);
        let gap_max_us = refresh_us + refresh_us / 2;
        let previous = MonotonicTime(1_000_000);
        for (latest_after_us, now_after_latest_us, paints) in [
            (refresh_us, 2_000, true),
            (gap_max_us, 2_000, true),
            (gap_max_us + 1, 2_000, false),
            (2 * refresh_us, 2_000, false),
            (refresh_us, gap_max_us, true),
            (refresh_us, gap_max_us + 1, false),
        ] {
            let latest = MonotonicTime(previous.0 + latest_after_us);
            let now = MonotonicTime(latest.0 + now_after_latest_us);
            assert_eq!(
                clock_paints_every_refresh(previous, latest, now, REFRESH_60_HZ),
                paints,
                "latest {latest_after_us} us after the previous, now {now_after_latest_us} us after it"
            );
        }
    }

    #[test]
    fn a_frame_shows_in_the_first_cycle_that_begins_after_it_was_drawn() {
        let refresh_us = microseconds(REFRESH_60_HZ);
        let latest = MonotonicTime(1_000_000);
        for (now, shown) in [
            (latest.0 + 3_000, latest.0 + refresh_us),
            (latest.0 + refresh_us, latest.0 + refresh_us),
            (latest.0 + refresh_us + 1, latest.0 + 2 * refresh_us),
            (latest.0 - 10, latest.0 + refresh_us),
        ] {
            assert_eq!(
                shader_frame_shown_cycle(latest, MonotonicTime(now), REFRESH_60_HZ),
                MonotonicTime(shown),
                "drawn at {now}"
            );
        }
    }

    #[test]
    fn a_frame_is_due_on_the_cycle_nearest_its_due_time() {
        let refresh_us = microseconds(REFRESH_144_HZ);
        let latest = MonotonicTime(1_000_000);
        let nearest_last = latest.0 + refresh_us + refresh_us / 2;
        for (due, drawn_now) in [
            (nearest_last, true),
            (nearest_last + 1, false),
            (latest.0 + refresh_us, true),
            (latest.0 - refresh_us, true),
        ] {
            assert_eq!(
                shader_frame_due_next_cycle(MonotonicTime(due), latest, REFRESH_144_HZ),
                drawn_now,
                "due at {due}"
            );
        }
    }

    /// Runs `pacing` through `cycles` of a frame clock painting every `period_us`, each beginning
    /// up to a quarter refresh late, with frames drawn just after the cycles the render thread
    /// hears them due on, and returns the cycles the frames show in.
    fn cycles_showing_frames(
        rate: ShaderFrameRate,
        refresh_millihertz: Option<NonZeroU32>,
        period_ns: u64,
        cycles: u64,
    ) -> Vec<u64> {
        let refresh_us = microseconds(refresh_interval(refresh_millihertz));
        let mut pacing = ShaderPacing::new();
        let start = pacing.epoch + Duration::from_secs(1);
        let mut ticks = FrameClockTicks::default();
        let mut shown = Vec::new();
        for cycle in 0..cycles {
            let started = start
                + Duration::from_nanos(cycle * period_ns)
                + Duration::from_micros(spread(cycle, 1_009, refresh_us / 4));
            ticks.cycle_started(started);
            let heard = started + Duration::from_micros(1_000 + spread(cycle, 307, 1_000));
            let due = cycle == 0 || pacing.take_due_next_cycle(ticks, refresh_millihertz, heard);
            if due {
                let drawn = heard + Duration::from_micros(spread(cycle, 2_017, refresh_us / 4));
                pacing.frame_drawn(
                    (true, CustomShaderOutput::Drawn),
                    (rate, ShaderPower::Normal),
                    refresh_millihertz,
                    ticks,
                    drawn,
                );
                shown.push(cycle + 1);
            }
        }
        shown
    }

    #[test]
    fn frames_on_a_clock_painting_every_refresh_lie_a_whole_number_of_refreshes_apart() {
        for (rate, refresh, period_ns, refreshes_apart) in [
            (target(60), millihertz(60_000), 16_666_667, 1),
            // A refresh just off the one the monitor reports does not add up into the spacing.
            (target(60), millihertz(60_000), 16_683_350, 1),
            (target(60), millihertz(59_940), 16_666_667, 1),
            (ShaderFrameRate::Uncapped, millihertz(60_000), 16_666_667, 1),
            (target(60), millihertz(144_000), 6_944_444, 2),
            (target(48), millihertz(144_000), 6_944_444, 3),
            (target(30), millihertz(144_000), 6_944_444, 4),
        ] {
            let shown = cycles_showing_frames(rate, refresh, period_ns, 10_000);
            let spacings: Vec<u64> = shown.windows(2).map(|pair| pair[1] - pair[0]).collect();
            assert!(
                spacings
                    .iter()
                    .skip(1)
                    .all(|spacing| *spacing == refreshes_apart),
                "{rate:?} at {refresh:?}: spacings {:?}",
                &spacings[..spacings.len().min(20)]
            );
        }
    }

    #[test]
    fn a_frame_drawn_between_cycles_counts_as_the_shaders() {
        let refresh = millihertz(144_000);
        let refresh_us = microseconds(REFRESH_144_HZ);
        let mut pacing = ShaderPacing::new();
        let start = pacing.epoch + Duration::from_secs(1);
        let cycle = |index: u64| start + Duration::from_micros(index * refresh_us);
        let mut ticks = FrameClockTicks::default();
        ticks.cycle_started(cycle(0));
        ticks.cycle_started(cycle(1));
        let typed = cycle(1) + Duration::from_micros(refresh_us / 3);
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(60), ShaderPower::Normal),
            refresh,
            ticks,
            typed,
        );
        ticks.cycle_started(cycle(2));
        assert!(!pacing.take_due_next_cycle(ticks, refresh, cycle(2) + Duration::from_millis(1)));
        ticks.cycle_started(cycle(3));
        assert!(pacing.take_due_next_cycle(ticks, refresh, cycle(3) + Duration::from_millis(1)));
    }

    #[test]
    fn the_cycles_of_an_idle_clock_leave_the_frames_to_the_timer() {
        let refresh = millihertz(144_000);
        let refresh_us = microseconds(REFRESH_144_HZ);
        let interval = shader_frame_interval(target(60), refresh).unwrap();
        let mut pacing = ShaderPacing::new();
        let start = pacing.epoch + Duration::from_secs(1);
        let mut ticks = FrameClockTicks::default();
        // The clock paints only the shader's frames, two refreshes apart, each a little after
        // the frame was drawn.
        ticks.cycle_started(start);
        let drawn = start + Duration::from_micros(2 * refresh_us);
        let painted = drawn + Duration::from_micros(refresh_us / 2 + 500);
        ticks.cycle_started(painted);
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(60), ShaderPower::Normal),
            refresh,
            ticks,
            drawn,
        );
        let drawn_us = microseconds(drawn - pacing.epoch);
        assert_eq!(
            pacing.wake(),
            Some(
                drawn
                    + shader_frame_sleep(
                        MonotonicTime(drawn_us),
                        MonotonicTime(drawn_us).after(interval)
                    )
            )
        );
        assert!(!pacing.take_due_next_cycle(ticks, refresh, painted + Duration::from_millis(1)));
    }

    #[test]
    fn once_the_cycles_stop_the_timer_draws_a_refresh_after_the_due_time() {
        let refresh = millihertz(60_000);
        let refresh_us = microseconds(refresh_interval(refresh));
        let mut pacing = ShaderPacing::new();
        let start = pacing.epoch + Duration::from_secs(1);
        let mut ticks = FrameClockTicks::default();
        ticks.cycle_started(start);
        ticks.cycle_started(start + Duration::from_micros(refresh_us));
        let drawn = start + Duration::from_micros(refresh_us + 2_000);
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(60), ShaderPower::Normal),
            refresh,
            ticks,
            drawn,
        );
        let shown = start + Duration::from_micros(2 * refresh_us);
        let backstop = shown + Duration::from_micros(2 * refresh_us);
        assert_eq!(pacing.wake(), Some(backstop));
        assert!(!pacing.take_due(shown + Duration::from_micros(2 * refresh_us - 1)));
        assert!(pacing.take_due(backstop));
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(60), ShaderPower::Normal),
            refresh,
            ticks,
            backstop,
        );
        assert_eq!(
            pacing.wake(),
            Some(
                backstop
                    + Duration::from_millis(
                        microseconds(refresh_interval(refresh)).div_ceil(1_000)
                    )
            )
        );
    }

    #[test]
    fn a_frame_showing_the_held_output_leaves_the_next_shader_frame_where_it_was() {
        let refresh = millihertz(144_000);
        let mut pacing = ShaderPacing::new();
        let drawn = pacing.epoch + Duration::from_secs(1);
        let idle = FrameClockTicks::default();
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(60), ShaderPower::Normal),
            refresh,
            idle,
            drawn,
        );
        let wake = pacing.wake();
        for after_ms in [3, 9, 14] {
            pacing.frame_drawn(
                (true, CustomShaderOutput::Held),
                (target(60), ShaderPower::Normal),
                refresh,
                idle,
                drawn + Duration::from_millis(after_ms),
            );
            assert_eq!(
                pacing.wake(),
                wake,
                "{after_ms} ms after the shader's frame"
            );
        }
        assert_eq!(pacing.clock(true), ShaderClock::Hold);
        assert!(pacing.take_due(wake.unwrap()));
        assert_eq!(pacing.clock(true), ShaderClock::Advance);
    }

    #[test]
    fn the_clock_advances_for_a_frame_found_due_and_for_the_first_of_an_animation() {
        let refresh = millihertz(60_000);
        let refresh_us = microseconds(refresh_interval(refresh));
        let mut pacing = ShaderPacing::new();
        assert_eq!(pacing.clock(true), ShaderClock::Advance);
        assert_eq!(pacing.clock(false), ShaderClock::Hold);

        let start = pacing.epoch + Duration::from_secs(1);
        let mut ticks = FrameClockTicks::default();
        ticks.cycle_started(start);
        ticks.cycle_started(start + Duration::from_micros(refresh_us));
        let drawn = start + Duration::from_micros(refresh_us + 2_000);
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(30), ShaderPower::Normal),
            refresh,
            ticks,
            drawn,
        );
        assert_eq!(pacing.clock(true), ShaderClock::Hold);
        ticks.cycle_started(start + Duration::from_micros(2 * refresh_us));
        ticks.cycle_started(start + Duration::from_micros(3 * refresh_us));
        let heard = start + Duration::from_micros(3 * refresh_us + 1_000);
        assert!(pacing.take_due_next_cycle(ticks, refresh, heard));
        assert_eq!(pacing.clock(true), ShaderClock::Advance);
        pacing.frame_drawn(
            (true, CustomShaderOutput::Drawn),
            (target(30), ShaderPower::Normal),
            refresh,
            ticks,
            heard,
        );
        assert_eq!(pacing.clock(true), ShaderClock::Hold);

        pacing.frame_drawn(
            (false, CustomShaderOutput::Drawn),
            (target(30), ShaderPower::Normal),
            refresh,
            ticks,
            heard,
        );
        assert_eq!(pacing.clock(false), ShaderClock::Hold);
        assert_eq!(pacing.clock(true), ShaderClock::Advance);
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
