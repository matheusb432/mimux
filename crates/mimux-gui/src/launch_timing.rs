//! When each step of the window's launch finished, counted from the process's start, which the
//! window's log records in one line once the first session it shows is drawn with its output.

use std::time::{Duration, Instant};

use mimux_gui::window_shell::WindowShell;
use mimux_models::HostSession;

/// A launch that takes this long to draw the first session it shows is logged as a warning,
/// which the window's default log keeps.
const DRAWN_DURATION_SLOW: Duration = Duration::from_secs(1);

/// The steps of a launch the window itself takes, in the order a launch first reaches them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LaunchStep {
    /// `main` ran, after the executable and its libraries loaded.
    Entered,
    /// GTK started and the window registered on the session bus.
    Toolkit,
    /// The server answered the startup check.
    ServerChecked,
    /// The window's controller read the sessions it shows.
    SessionsRead,
    /// The terminal configuration, its font, and its custom shaders loaded.
    Configured,
    /// The window was built and asked to show.
    Presented,
    /// The window mapped.
    Mapped,
    /// The terminal's renderer started and compiled the custom shaders.
    RendererReady,
    /// The window's session tabs were created, which starts their terminals.
    TabsCreated,
    /// The window selected the session it shows.
    SessionShown,
}

impl LaunchStep {
    const COUNT: usize = Self::SessionShown as usize + 1;

    const fn index(self) -> usize {
        self as usize
    }
}

/// How long work that runs beside the launch's steps took.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LaunchWork {
    /// Reading the terminal configuration, measuring its font, and translating its shaders.
    pub(crate) config_load: Option<Duration>,
    /// Translating the custom shaders ahead of the configuration's load, while GTK starts.
    pub(crate) shader_prefetch: Option<Duration>,
    /// Translating the custom shaders within the configuration's load, which takes the
    /// translations made ahead of the same file contents.
    pub(crate) shader_translation: Option<Duration>,
    /// Starting the renderer, compiling the custom shaders included.
    pub(crate) renderer_setup: Option<Duration>,
    /// Compiling and linking the custom shaders' programs.
    pub(crate) shader_compile: Option<Duration>,
}

/// What the first drawn session's terminal reported about its first attachment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShownTerminalTimes {
    /// When its stream first attached, so the terminal took input.
    pub(crate) attached: Option<Instant>,
    /// When its terminal first published a frame showing the session's output.
    pub(crate) output_published: Option<Instant>,
}

/// When the process started and each [`LaunchStep`] first finished.
#[derive(Clone, Debug)]
pub(crate) struct LaunchTiming {
    started: Instant,
    steps: [Option<Instant>; LaunchStep::COUNT],
    work: LaunchWork,
}

impl LaunchTiming {
    /// Starts the timing at the process's start, which `main` calls first; falls back to now
    /// where the process's start is unknown.
    pub(crate) fn from_process_start() -> Self {
        let now = Instant::now();
        let started = process_age()
            .and_then(|age| now.checked_sub(age))
            .unwrap_or(now);
        let mut timing = Self::starting_at(started);
        timing.steps[LaunchStep::Entered.index()] = Some(now);
        timing
    }

    const fn starting_at(started: Instant) -> Self {
        Self {
            started,
            steps: [None; LaunchStep::COUNT],
            work: LaunchWork {
                config_load: None,
                shader_prefetch: None,
                shader_translation: None,
                renderer_setup: None,
                shader_compile: None,
            },
        }
    }

    /// Records that `step` finished now, unless it already had.
    pub(crate) fn finish(&mut self, step: LaunchStep) {
        self.finish_at(step, Instant::now());
    }

    /// Records that `step` finished at `at`, unless it already had.
    pub(crate) fn finish_at(&mut self, step: LaunchStep, at: Instant) {
        self.steps[step.index()].get_or_insert(at);
    }

    /// Records that `shell` created its session tabs and selected the session it shows, when it
    /// has.
    pub(crate) fn follow_shell(&mut self, shell: &WindowShell) {
        if !shell.surface_ids().is_empty() {
            self.finish(LaunchStep::TabsCreated);
        }
        if shell
            .tabs()
            .shown_in_row()
            .is_some_and(|id| shell.tabs().session(id).is_some())
        {
            self.finish(LaunchStep::SessionShown);
        }
    }

    pub(crate) const fn work_mut(&mut self) -> &mut LaunchWork {
        &mut self.work
    }

    /// Logs every step's milliseconds since the process started now that `session` was drawn at
    /// `drawn` with its output, as a warning when that took [`DRAWN_DURATION_SLOW`] or longer.
    pub(crate) fn report_drawn(
        &self,
        session: &HostSession,
        terminal: ShownTerminalTimes,
        drawn: Instant,
    ) {
        let since_start = |at: Option<Instant>| -> Option<u128> {
            Some(at?.saturating_duration_since(self.started).as_millis())
        };
        let step = |step: LaunchStep| since_start(self.steps[step.index()]);
        let millis = |duration: Option<Duration>| duration.map(|duration| duration.as_millis());
        let main_ms = step(LaunchStep::Entered);
        let toolkit_ms = step(LaunchStep::Toolkit);
        let server_ms = step(LaunchStep::ServerChecked);
        let sessions_ms = step(LaunchStep::SessionsRead);
        let configured_ms = step(LaunchStep::Configured);
        let presented_ms = step(LaunchStep::Presented);
        let mapped_ms = step(LaunchStep::Mapped);
        let renderer_ms = step(LaunchStep::RendererReady);
        let tabs_ms = step(LaunchStep::TabsCreated);
        let shown_ms = step(LaunchStep::SessionShown);
        let attached_ms = since_start(terminal.attached);
        let output_ms = since_start(terminal.output_published);
        let drawn_duration = drawn.saturating_duration_since(self.started);
        let drawn_ms = drawn_duration.as_millis();
        let config_load_ms = millis(self.work.config_load);
        let shader_prefetch_ms = millis(self.work.shader_prefetch);
        let shader_translation_ms = millis(self.work.shader_translation);
        let renderer_setup_ms = millis(self.work.renderer_setup);
        let shader_compile_ms = millis(self.work.shader_compile);
        // `tracing` fixes an event's level at compile time, so both levels expand these fields.
        macro_rules! launch_event {
            ($level:ident, $message:literal) => {
                tracing::$level!(
                    session = %session,
                    main_ms,
                    toolkit_ms,
                    server_ms,
                    sessions_ms,
                    configured_ms,
                    presented_ms,
                    mapped_ms,
                    renderer_ms,
                    tabs_ms,
                    shown_ms,
                    attached_ms,
                    output_ms,
                    drawn_ms,
                    config_load_ms,
                    shader_prefetch_ms,
                    shader_translation_ms,
                    renderer_setup_ms,
                    shader_compile_ms,
                    $message
                )
            };
        }
        if drawn_duration >= DRAWN_DURATION_SLOW {
            launch_event!(
                warn,
                "the launch was slow to draw the first session it shows"
            );
        } else {
            launch_event!(info, "the launch drew the first session it shows");
        }
    }
}

/// How long ago the process started, from its start time in `/proc/self/stat`, which counts
/// clock ticks since boot.
fn process_age() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let started = start_since_boot(&stat, rustix::param::clock_ticks_per_second())?;
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    let now = Duration::new(
        u64::try_from(now.tv_sec).ok()?,
        u32::try_from(now.tv_nsec).ok()?,
    );
    now.checked_sub(started)
}

/// The process's start since boot from a `/proc/<pid>/stat` line, whose 22nd field counts it in
/// clock ticks; the command name in parentheses, the 2nd field, may hold spaces and parentheses.
fn start_since_boot(stat: &str, ticks_per_second: u64) -> Option<Duration> {
    const START_FIELD_AFTER_NAME: usize = 19;
    let (_, after_name) = stat.rsplit_once(')')?;
    let ticks: u64 = after_name
        .split_whitespace()
        .nth(START_FIELD_AFTER_NAME)?
        .parse()
        .ok()?;
    if ticks_per_second == 0 {
        return None;
    }
    let seconds = ticks / ticks_per_second;
    let remainder = ticks % ticks_per_second;
    let nanos = remainder.checked_mul(1_000_000_000)? / ticks_per_second;
    Some(Duration::from_secs(seconds) + Duration::from_nanos(nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_is_read_past_a_command_name_holding_spaces_and_parentheses() {
        let stat = "4242 (mimux (gui) x) S 1 4242 4242 0 -1 4194560 120 0 0 0 3 1 0 0 20 0 9 0 \
                    1234567 1000 300 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0";
        assert_eq!(
            start_since_boot(stat, 100),
            Some(Duration::from_millis(12_345_670))
        );
        assert_eq!(start_since_boot("4242 (gui) S 1", 100), None);
        assert_eq!(start_since_boot(stat, 0), None);
    }
}
