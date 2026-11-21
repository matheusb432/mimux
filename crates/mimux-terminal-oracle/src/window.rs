//! Terminal application windows on the private X display the oracle's `just` recipes start.
//!
//! The recipes own the bounded systemd scope, the private Xvfb display and session bus, and
//! the isolated XDG directories; [`PrivateDisplay::from_environment`] refuses to run without
//! the marker they set, so no window reaches the user's displays.

use std::{
    env, fs,
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_terminal_engine::SurfaceLayout;

use crate::image::RgbaImage;

/// The environment marker the private-display recipe sets.
pub const PRIVATE_DISPLAY_MARKER: &str = "MIMUX_ORACLE_PRIVATE_DISPLAY";

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const WINDOW_TIMEOUT: Duration = Duration::from_secs(30);
const RESIZE_TIMEOUT: Duration = Duration::from_secs(10);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Captures wait this long before comparing frames, so the first frame is drawn.
const CAPTURE_SETTLE: Duration = Duration::from_millis(750);
const CAPTURE_INTERVAL: Duration = Duration::from_millis(250);
const CAPTURE_ATTEMPTS_MAX: usize = 40;
/// Longer than GTK's default double-click time, so two presses count as separate clicks.
const CLICK_REPEAT_GAP: Duration = Duration::from_secs(1);

/// Proof that this process runs on the oracle's private display.
#[derive(Clone, Debug)]
pub struct PrivateDisplay(());

impl PrivateDisplay {
    pub fn from_environment() -> Result<Self> {
        ensure!(
            env::var_os(PRIVATE_DISPLAY_MARKER).is_some_and(|value| value == "1"),
            "terminal windows open only on the private display `just oracle` starts; \
             {PRIVATE_DISPLAY_MARKER} is not set"
        );
        ensure!(
            env::var_os("DISPLAY").is_some() && env::var_os("WAYLAND_DISPLAY").is_none(),
            "the private display session must set DISPLAY and unset WAYLAND_DISPLAY"
        );
        Ok(Self(()))
    }
}

/// An X11 window identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowId(pub u32);

/// A launched terminal's process; dropping it stops the process.
pub struct TerminalProcess {
    child: Child,
}

impl TerminalProcess {
    /// Starts `command` without input and with its output in `log`.
    pub fn spawn(command: &mut Command, log: &Path) -> Result<Self> {
        spawn(command, log).map(|child| Self { child })
    }

    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Fails when the process has exited.
    pub fn ensure_running(&mut self) -> Result<()> {
        if let Some(status) = self.child.try_wait()? {
            bail!("the terminal exited with {status}");
        }
        Ok(())
    }
}

impl Drop for TerminalProcess {
    fn drop(&mut self) {
        // SIGTERM lets the terminal hang up its processes; SIGKILL follows if it stalls.
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let deadline = Instant::now() + EXIT_TIMEOUT;
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            thread::sleep(POLL_INTERVAL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One terminal process and its mapped top-level window; dropping it stops the process.
pub struct TerminalWindow {
    process: TerminalProcess,
    window: WindowId,
}

impl TerminalWindow {
    /// Starts `command` with its output in `log` and waits for the process's window to map.
    pub fn launch(_display: &PrivateDisplay, command: &mut Command, log: &Path) -> Result<Self> {
        let mut process = TerminalProcess::spawn(command, log)?;
        let window = wait_for_window(&mut process, log)?;
        Ok(Self { process, window })
    }

    /// Adopts a child whose mapped window the caller already found.
    pub(crate) fn adopt(child: Child, window: WindowId) -> Self {
        Self {
            process: TerminalProcess { child },
            window,
        }
    }

    #[must_use]
    pub fn pid(&self) -> u32 {
        self.process.pid()
    }

    #[must_use]
    pub fn window(&self) -> WindowId {
        self.window
    }

    /// Fails when the process has exited.
    pub fn ensure_running(&mut self) -> Result<()> {
        self.process.ensure_running()
    }

    fn id_argument(&self) -> String {
        self.window.0.to_string()
    }

    /// Resizes the window to exactly `width` by `height` pixels and waits for it.
    pub fn resize(&self, (width, height): (u32, u32)) -> Result<()> {
        run(Command::new("xdotool").args([
            "windowsize",
            &self.id_argument(),
            &width.to_string(),
            &height.to_string(),
        ]))?;
        let deadline = Instant::now() + RESIZE_TIMEOUT;
        loop {
            if self.size()? == (width, height) {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "the window did not reach {width}x{height} within {RESIZE_TIMEOUT:?}"
            );
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn size(&self) -> Result<(u32, u32)> {
        let output = run(Command::new("xwininfo").args(["-id", &self.id_argument()]))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.trim().strip_prefix(name))
                .and_then(|value| value.trim().parse::<u32>().ok())
                .with_context(|| format!("xwininfo reports no {name}"))
        };
        Ok((field("Width:")?, field("Height:")?))
    }

    /// Gives the terminal surface that fills the window keyboard focus.
    ///
    /// Ghostty spends a press on an unfocused surface on focusing it, so this clicks the last
    /// cell, which selects nothing. The pause keeps a following press from counting as a second
    /// click.
    pub fn focus(&self, layout: SurfaceLayout) -> Result<()> {
        let x =
            layout.padding.left + u32::from(layout.grid.columns() - 1) * layout.cell.width() + 1;
        let y = layout.padding.top
            + u32::from(layout.grid.rows() - 1) * layout.cell.height()
            + layout.cell.height() / 2;
        self.click((x, y))?;
        thread::sleep(CLICK_REPEAT_GAP);
        Ok(())
    }

    /// Clicks the primary button at a window point.
    pub fn click(&self, (x, y): (u32, u32)) -> Result<()> {
        run(Command::new("xdotool").args([
            "mousemove",
            "--sync",
            "--window",
            &self.id_argument(),
            &x.to_string(),
            &y.to_string(),
            "click",
            "1",
        ]))
        .map(drop)
    }

    /// Drags the primary button between two window points.
    pub fn drag(&self, from: (u32, u32), to: (u32, u32)) -> Result<()> {
        let window = self.id_argument();
        let point = |(x, y): (u32, u32)| [x.to_string(), y.to_string()];
        let [from_x, from_y] = point(from);
        let [to_x, to_y] = point(to);
        run(Command::new("xdotool").args([
            "mousemove",
            "--sync",
            "--window",
            &window,
            &from_x,
            &from_y,
            "mousedown",
            "1",
            "sleep",
            "0.1",
            "mousemove",
            "--sync",
            "--window",
            &window,
            &to_x,
            &to_y,
            "sleep",
            "0.1",
            "mouseup",
            "1",
        ]))
        .map(drop)
    }

    /// Dumps the window's current pixels.
    pub fn capture(&self) -> Result<RgbaImage> {
        let output = run(Command::new("xwd").args(["-silent", "-id", &self.id_argument()]))?;
        RgbaImage::from_xwd(&output.stdout).context("decoding the window dump")
    }

    /// Captures until two consecutive frames match, so the image is a settled frame.
    ///
    /// A frame of one color is the window before the terminal first drew, which a slow first
    /// frame, such as one compiling custom shaders on the software renderer, can outlast.
    pub fn capture_settled(&self) -> Result<RgbaImage> {
        thread::sleep(CAPTURE_SETTLE);
        let mut previous = self.capture()?;
        for _ in 0..CAPTURE_ATTEMPTS_MAX {
            thread::sleep(CAPTURE_INTERVAL);
            let current = self.capture()?;
            if current == previous && !current.is_uniform() {
                return Ok(current);
            }
            previous = current;
        }
        bail!("the window kept changing across {CAPTURE_ATTEMPTS_MAX} captures")
    }
}

/// Waits for `process`'s only top-level window to map.
fn wait_for_window(process: &mut TerminalProcess, log: &Path) -> Result<WindowId> {
    let deadline = Instant::now() + WINDOW_TIMEOUT;
    let pid = process.pid().to_string();
    loop {
        if let Some(status) = process.child.try_wait()? {
            bail!(
                "the terminal exited with {status} before its window mapped; see {}",
                log.display()
            );
        }
        let output = Command::new("xdotool")
            .args(["search", "--onlyvisible", "--pid", &pid])
            .output()
            .context("running xdotool")?;
        let ids = String::from_utf8_lossy(&output.stdout);
        let mut ids = ids.split_whitespace();
        if let Some(id) = ids.next() {
            ensure!(
                ids.next().is_none(),
                "the terminal mapped more than one window"
            );
            return Ok(WindowId(
                id.parse().context("xdotool printed no window id")?,
            ));
        }
        ensure!(
            Instant::now() < deadline,
            "the terminal's window did not map within {WINDOW_TIMEOUT:?}; see {}",
            log.display()
        );
        thread::sleep(POLL_INTERVAL);
    }
}

/// Starts `command` without input and with its output in `log`.
pub(crate) fn spawn(command: &mut Command, log: &Path) -> Result<Child> {
    let log_file = fs::File::create(log).with_context(|| format!("creating {}", log.display()))?;
    command
        .stdin(Stdio::null())
        .stdout(log_file.try_clone()?)
        .stderr(log_file)
        .spawn()
        .with_context(|| format!("starting {command:?}"))
}

/// Runs `command` to completion and fails unless it succeeds.
pub(crate) fn run(command: &mut Command) -> Result<Output> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output)
}
