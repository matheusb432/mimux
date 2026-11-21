//! Terminal windows in the private headless GNOME Shell that `just oracle bench --hardware` starts,
//! where they draw on the box's GPU.
//!
//! A Wayland client cannot see another client's frames or type into it, so the session's harness
//! extension does both from inside the compositor through its `io.github.mimux.Session1` client
//! methods, which [its
//! source](../../../gnome-shell/harness/mimux-session@mimux.github.io/extension.js) describes: a
//! frame is a stage paint showing damage the window's surfaces committed, timed at the first such
//! commit, and keys go through the seat's virtual keyboard. Its times are [`MonotonicMicros`].

use std::{
    env,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use gio::{glib, prelude::*};
use mimux_terminal_engine::SurfaceLayout;

use crate::{
    bench::{BenchDisplay, BenchWindow, Observation},
    display_events::{OutputMarker, StartupTimes},
    window::TerminalProcess,
};

/// The environment marker the hardware recipe sets inside the session.
pub const PRIVATE_SESSION_MARKER: &str = "MIMUX_ORACLE_PRIVATE_SESSION";

const SESSION_NAME: &str = "org.gnome.Shell";
const SESSION_PATH: &str = "/io/github/mimux/Session";
const SESSION_INTERFACE: &str = "io.github.mimux.Session1";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const FOCUS_TIMEOUT: Duration = Duration::from_secs(5);
/// The keysym of `a`.
const KEYVAL_A: u32 = 0x61;

/// Proof that this process runs inside the private headless GNOME Shell's session.
#[derive(Debug)]
pub struct PrivateSession(());

impl PrivateSession {
    pub fn from_environment() -> Result<Self> {
        ensure!(
            env::var_os(PRIVATE_SESSION_MARKER).is_some_and(|value| value == "1"),
            "hardware benchmarks run only in the private session \
             `just oracle bench --hardware` starts; {PRIVATE_SESSION_MARKER} is not set"
        );
        ensure!(
            env::var_os("WAYLAND_DISPLAY").is_some() && env::var_os("DISPLAY").is_none(),
            "the private session must set WAYLAND_DISPLAY and unset DISPLAY"
        );
        Ok(Self(()))
    }
}

/// A time on `CLOCK_MONOTONIC`, the clock `GLib.get_monotonic_time` reads, in microseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MonotonicMicros(u64);

impl MonotonicMicros {
    #[must_use]
    pub fn now() -> Self {
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let seconds = u64::try_from(now.tv_sec).unwrap_or_default();
        let micros = u64::try_from(now.tv_nsec / 1000).unwrap_or_default();
        Self(seconds.saturating_mul(1_000_000).saturating_add(micros))
    }

    /// Reads the extension's time, where 0 means none.
    fn from_reported(micros: u64) -> Option<Self> {
        (micros != 0).then_some(Self(micros))
    }

    /// The time from `earlier` to this time, zero when `earlier` is later.
    #[must_use]
    pub fn since(self, earlier: Self) -> Duration {
        Duration::from_micros(self.0.saturating_sub(earlier.0))
    }
}

/// What the extension reports of a watched process's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClientWindow {
    focused: bool,
    /// The commit of the first frame the shell drew, once it has.
    first_frame: Option<MonotonicMicros>,
    /// The commit of the first frame whose center showed the watch's marker.
    marker_frame: Option<MonotonicMicros>,
}

impl ClientWindow {
    fn from_reply((shown, focused, first_frame, marker_frame): (bool, bool, u64, u64)) -> Self {
        Self {
            focused,
            first_frame: MonotonicMicros::from_reported(first_frame).filter(|_| shown),
            marker_frame: MonotonicMicros::from_reported(marker_frame),
        }
    }

    /// A launch's times from `started` once the window showed, and showed the marker when the
    /// launch `awaits_marker`; until then `None`.
    fn startup(self, started: MonotonicMicros, awaits_marker: bool) -> Option<StartupTimes> {
        let first_frame = self.first_frame?;
        let output = if awaits_marker {
            self.marker_frame?
        } else {
            first_frame
        };
        Some(StartupTimes {
            window_mapped: first_frame.since(started),
            output_shown: output.since(started),
        })
    }
}

/// A launched terminal whose window the session shows; dropping it stops the terminal.
pub struct SessionWindow {
    process: TerminalProcess,
}

impl BenchWindow for SessionWindow {
    fn pid(&self) -> u32 {
        self.process.pid()
    }

    fn ensure_running(&mut self) -> Result<()> {
        self.process.ensure_running()
    }
}

/// Frames of one watched window.
pub struct SessionFrameWatch {
    pid: u32,
}

/// The session bus connection to GNOME Shell's harness extension.
pub struct SessionEvents {
    bus: gio::DBusConnection,
    /// The virtual monitor the session runner made, such as `1920x1200@60`.
    monitor: Option<String>,
}

impl SessionEvents {
    /// Connects to the session's bus and checks that its shell serves the harness extension.
    pub fn connect(_session: &PrivateSession) -> Result<Self> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .context("connecting to the private session bus")?;
        let events = Self {
            bus,
            monitor: env::var("SESSION_MONITOR").ok(),
        };
        events
            .client_window(0)
            .context("the private GNOME Shell does not serve the harness extension's methods")?;
        Ok(events)
    }

    fn call(
        &self,
        method: &str,
        arguments: &glib::Variant,
        reply: &str,
        timeout: Duration,
    ) -> Result<glib::Variant> {
        let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        self.bus
            .call_sync(
                Some(SESSION_NAME),
                SESSION_PATH,
                SESSION_INTERFACE,
                method,
                Some(arguments),
                Some(glib::VariantTy::new(reply)?),
                gio::DBusCallFlags::NONE,
                timeout_ms,
                gio::Cancellable::NONE,
            )
            .with_context(|| format!("calling the session's {method}"))
    }

    fn client_window(&self, pid: u32) -> Result<ClientWindow> {
        let reply = self.call("ClientWindow", &(pid,).to_variant(), "(bbtt)", CALL_TIMEOUT)?;
        reply
            .get::<(bool, bool, u64, u64)>()
            .map(ClientWindow::from_reply)
            .context("the session's ClientWindow answered another type")
    }

    /// Starts `command`, watches the window it opens, and waits until the window shows, and
    /// shows `marker` when there is one.
    fn launch_watched(
        &self,
        command: &mut Command,
        log: &Path,
        marker: Option<OutputMarker>,
        timeout: Duration,
    ) -> Result<(SessionWindow, StartupTimes)> {
        let started = MonotonicMicros::now();
        let mut process = TerminalProcess::spawn(command, log)?;
        let marker_bytes = marker.map_or_else(Vec::new, |OutputMarker { red, green, blue }| {
            vec![red, green, blue]
        });
        self.call(
            "WatchClient",
            &(process.pid(), marker_bytes).to_variant(),
            "()",
            CALL_TIMEOUT,
        )?;
        let deadline = Instant::now() + timeout;
        loop {
            process
                .ensure_running()
                .with_context(|| format!("before its window showed; see {}", log.display()))?;
            let window = self.client_window(process.pid())?;
            if let Some(times) = window.startup(started, marker.is_some()) {
                return Ok((SessionWindow { process }, times));
            }
            ensure!(
                Instant::now() < deadline,
                "the terminal's window did not show {} within {timeout:?}; see {}",
                if marker.is_some() {
                    "the program's output"
                } else {
                    "a frame"
                },
                log.display()
            );
            thread::sleep(POLL_INTERVAL);
        }
    }
}

/// The private headless GNOME Shell, whose windows draw on the box's GPU.
impl BenchDisplay for SessionEvents {
    type Window = SessionWindow;
    type FrameWatch = SessionFrameWatch;

    fn environment(&self) -> String {
        format!(
            "private headless GNOME Shell on the box's GPU with one virtual monitor of {}, in a \
             bounded systemd scope",
            self.monitor.as_deref().unwrap_or("an unknown size")
        )
    }

    fn observation(&self) -> Observation {
        Observation {
            startup: "from just before spawning the process to the surface commit of the first \
                      frame GNOME Shell drew of its window, which maps a Wayland window, and to \
                      the commit of the first frame after whose paint the window's center pixel, \
                      read back from the stage, shows the background the program erased the \
                      screen to",
            frames: "frames, the stage paints that showed damage its surfaces committed, as the \
                     harness extension counts them inside GNOME Shell",
            key_press: "a key press on GNOME Shell's virtual keyboard",
            next_frame: "the window's next surface commit with damage",
        }
    }

    fn launch(&mut self, command: &mut Command, log: &Path) -> Result<SessionWindow> {
        self.launch_watched(command, log, None, Duration::from_secs(30))
            .map(|(window, _)| window)
    }

    fn launch_timed(
        &mut self,
        command: &mut Command,
        log: &Path,
        marker: OutputMarker,
        timeout: Duration,
    ) -> Result<(SessionWindow, StartupTimes)> {
        self.launch_watched(command, log, Some(marker), timeout)
    }

    /// Activates the window; a Wayland surface's widget takes keyboard focus with its window.
    fn focus(&mut self, window: &SessionWindow, _layout: SurfaceLayout) -> Result<()> {
        let pid = window.pid();
        self.call("FocusClient", &(pid,).to_variant(), "()", CALL_TIMEOUT)?;
        let deadline = Instant::now() + FOCUS_TIMEOUT;
        while !self.client_window(pid)?.focused {
            ensure!(
                Instant::now() < deadline,
                "the terminal's window took no focus within {FOCUS_TIMEOUT:?}"
            );
            thread::sleep(POLL_INTERVAL);
        }
        Ok(())
    }

    fn watch_frames(&mut self, window: &SessionWindow) -> Result<SessionFrameWatch> {
        Ok(SessionFrameWatch { pid: window.pid() })
    }

    fn count_frames(&mut self, watch: &SessionFrameWatch, duration: Duration) -> Result<u64> {
        let from = MonotonicMicros::now();
        thread::sleep(duration);
        let to = MonotonicMicros::now();
        let reply = self.call(
            "CountFrames",
            &(watch.pid, from.0, to.0).to_variant(),
            "(u)",
            CALL_TIMEOUT,
        )?;
        let (frames,) = reply
            .get::<(u32,)>()
            .context("the session's CountFrames answered another type")?;
        Ok(u64::from(frames))
    }

    fn key_to_frame(
        &mut self,
        watch: &SessionFrameWatch,
        timeout: Duration,
    ) -> Result<Option<Duration>> {
        let reply = self.call("PressKey", &(KEYVAL_A,).to_variant(), "(t)", CALL_TIMEOUT)?;
        let (pressed,) = reply
            .get::<(u64,)>()
            .context("the session's PressKey answered another type")?;
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let frame = self.call(
            "NextFrame",
            &(watch.pid, pressed, timeout_ms).to_variant(),
            "(t)",
            timeout + CALL_TIMEOUT,
        );
        let released = self.call("ReleaseKey", &(KEYVAL_A,).to_variant(), "()", CALL_TIMEOUT);
        let (frame,) = frame?
            .get::<(u64,)>()
            .context("the session's NextFrame answered another type")?;
        released?;
        Ok(
            MonotonicMicros::from_reported(frame)
                .map(|frame| frame.since(MonotonicMicros(pressed))),
        )
    }

    fn pause(&mut self, duration: Duration) -> Result<()> {
        thread::sleep(duration);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STARTED: MonotonicMicros = MonotonicMicros(1_000_000);

    #[test]
    fn a_launch_waits_for_its_first_frame_and_its_marker() {
        let unshown = ClientWindow::from_reply((false, false, 0, 0));
        assert_eq!(unshown.startup(STARTED, false), None);
        let shown = ClientWindow::from_reply((true, true, 1_250_000, 0));
        assert_eq!(shown.startup(STARTED, true), None);
        let times = shown.startup(STARTED, false).unwrap();
        assert_eq!(times.window_mapped, Duration::from_millis(250));
        assert_eq!(times.output_shown, Duration::from_millis(250));
        let marked = ClientWindow::from_reply((true, true, 1_250_000, 1_400_000));
        let times = marked.startup(STARTED, true).unwrap();
        assert_eq!(times.window_mapped, Duration::from_millis(250));
        assert_eq!(times.output_shown, Duration::from_millis(400));
    }

    #[test]
    fn a_first_frame_counts_only_once_the_shell_drew_it() {
        let committed = ClientWindow::from_reply((false, false, 1_250_000, 0));
        assert_eq!(committed.first_frame, None);
        assert_eq!(committed.startup(STARTED, false), None);
    }

    #[test]
    fn spans_between_monotonic_times_do_not_go_negative() {
        let later = MonotonicMicros(2_000);
        let earlier = MonotonicMicros(500);
        assert_eq!(later.since(earlier), Duration::from_micros(1_500));
        assert_eq!(earlier.since(later), Duration::ZERO);
        assert!(MonotonicMicros::now() > MonotonicMicros(0));
    }
}
