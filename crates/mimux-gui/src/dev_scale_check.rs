//! `mimux-gui dev-scale-check`: draws invented terminal text in a window and fails unless the
//! screen shows the terminal's frame pixel for pixel. It runs inside the private GNOME Shell that
//! `gnome-shell/harness/session.sh` starts, whose harness extension takes the screenshot, or in a
//! Hyprland session, where `hyprctl` finds the window and its monitor and `grim` captures that
//! monitor; there the window opens on the session's display.
//!
//! Once the text painted, the scene takes a screenshot and finds the window's place on it, crops
//! the terminal's device pixels out of it, and compares them with the frame the terminal
//! rendered offscreen at its surface's scale and handed GTK: a texture GTK draws one texel to a
//! pixel matches it within compositing's rounding, and one GTK scales, as a framebuffer at the
//! next whole scale would be under fractional scaling, differs in size or along every glyph edge.
//! The terminal lies a few logical pixels into its window, so at fractional scales its edges fall
//! mid pixel and its frame has to snap to the device pixels; `--decorated` also puts GTK's title
//! bar and shadow around the window, as around the session window. The scene writes the screen's
//! terminal, the frame, and their differences into its output directory.
//!
//! Hyprland reports the focused window, which has to be the scene's, at whole logical pixels, so
//! there the scene crops the terminal at each device pixel the window's place may round to and
//! compares the closest crop.
//!
//! With `--rescale`, it then changes the monitor's scale, through `gdctl` in GNOME Shell and
//! `hyprctl` in Hyprland, as moving the window to another monitor would, waits for the terminal to
//! draw at the new scale, failing if the monitor took another, and checks again.

use std::{
    cell::RefCell,
    ffi::OsString,
    num::NonZeroU16,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    rc::Rc,
    time::Duration,
};

use anyhow::{Context as _, bail, ensure};
use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::tab_terminal::{ProgramCommand, TabTerminal};
use mimux_terminal_engine::{GridSize, SurfaceLayout};
use serde::Deserialize;

use crate::{
    application,
    backend::{Backend, terminal_settings},
    dev_scene::{self, SceneExit},
    dev_terminal,
    invocation::DevScaleCheckArguments,
    session_window,
    style::{self, ChromeColors},
    surface_layout::FramebufferScale,
    terminal_canvas::SurfaceFrame,
    terminal_config::{ConfigSource, TerminalConfig},
    terminal_surface::{ShownTerminal, TerminalSurface},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevScaleCheck";
/// Odd, so at 125% and 150% the terminal's edges fall mid pixel, and wider than the rounding of a
/// decorated window's corners, which GTK clips the window's content to.
const TERMINAL_MARGIN_PX: i32 = 21;
const GRID: (NonZeroU16, NonZeroU16) = (
    NonZeroU16::MIN.saturating_add(63),
    NonZeroU16::MIN.saturating_add(13),
);
const CONFIG: &str = "font-family = DejaVu Sans Mono\nfont-size = 11\n\
    window-padding-x = 5\nwindow-padding-y = 3\ncursor-style-blink = false\n\
    background = 14161f\nforeground = d8dae5\n";
/// Invented output in thin and bold strokes, colors, box drawing, and shading.
const TERMINAL_TEXT: &str = concat!(
    "\x1b[1mmeridian\x1b[0m build \x1b[36m0.18.4\x1b[0m il1| O0o .,:;'\"`~ {[()]} <=> -_+*/\\\r\n",
    "\x1b[32m✓\x1b[0m parse  \x1b[33m!\x1b[0m layout  \x1b[31m✗\x1b[0m sync  ",
    "\x1b[3mitalic\x1b[0m \x1b[4munderlined\x1b[0m \x1b[7mreversed\x1b[0m\r\n",
    "┌──────────┬──────────┐ ░░▒▒▓▓██ ▁▂▃▄▅▆▇█ ⠿⠶⠤\r\n",
    "│ tiles 48 │ edges 12 │ \x1b[38;5;208mamber\x1b[0m \x1b[38;2;120;200;255msky\x1b[0m\r\n",
    "└──────────┴──────────┘ WMWMWM mwmwmw ABCDEFGHIJ abcdefghij\r\n",
    "\x1b[32m❯\x1b[0m ",
);
/// Bounds the wait for the text to paint and the screenshot to match a frame.
const CHECK_DURATION_MAX: Duration = Duration::from_secs(30);
/// Lets the compositor show the frame that painted before the screenshot.
const SETTLE_DURATION: Duration = Duration::from_millis(800);
/// Bounds each `gdctl`, `hyprctl`, and `grim` call, as `timeout` takes it.
const COMMAND_DURATION_MAX_SECONDS: &str = "10";
/// The status `timeout` exits with when it stopped its command.
const TIMEOUT_EXIT_STATUS: i32 = 124;
/// How often the scene looks for the window to reach the monitor's new scale.
const RESCALE_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Screenshots retried when the terminal drew another frame while one was taken.
const SCREENSHOT_ATTEMPTS_MAX: u32 = 3;
const SCREENSHOT_TIMEOUT_MS: i32 = 10_000;
/// How far past its reported place a Hyprland window may lie, in logical pixels: `hyprctl`
/// truncates the place to whole pixels.
const HYPRLAND_POSITION_SLACK: f64 = 1.0;
/// The channel difference compositing's color conversions may add to a pixel drawn one to one.
const CHANNEL_TOLERANCE: u8 = 2;
/// Bounds the wait for the shell to stop once the check ended.
const STOP_DURATION_MAX: Duration = Duration::from_secs(3);

pub(crate) fn run(arguments: &DevScaleCheckArguments) -> anyhow::Result<ExitCode> {
    let output = arguments.output.clone();
    std::fs::create_dir_all(&output).with_context(|| format!("making {}", output.display()))?;
    let rescale = arguments
        .rescale
        .map(|scale| {
            FramebufferScale::from_surface_scale(scale)
                .map(|parsed| Rescale { scale, parsed })
                .context("--rescale takes a positive scale")
        })
        .transpose()?;
    let compositor = Compositor::from_environment();
    let directory = tempfile::tempdir().context("making the scene's directory")?;
    let config_path = directory.path().join("config");
    std::fs::write(&config_path, CONFIG).context("writing the scene's configuration")?;
    let application = dev_scene::register(APPLICATION_ID)?;
    let loaded = ConfigSource::File(config_path)
        .load(application::expected_content_scale())
        .context("measuring the terminal font")?;
    loaded.log();
    let config = loaded.config;
    let metrics = config.initial_metrics();
    let layout = SurfaceLayout {
        grid: GridSize::new(GRID.0, GRID.1),
        cell: metrics.cell,
        padding: metrics.padding,
    };
    let backend = Backend::new()?;
    let command = ProgramCommand::new(
        OsString::from("/bin/sh"),
        [
            OsString::from("-c"),
            OsString::from("printf '%b' \"$0\"; exec sleep 600"),
            OsString::from(TERMINAL_TEXT),
        ]
        .into_iter()
        .collect(),
    );
    let (terminal, _events) = backend
        .start_program(&command, &config.ghostty, layout)
        .context("starting the scene's shell")?;
    terminal.set_settings(terminal_settings(&config));
    let terminal = Rc::new(terminal);
    let (width, height) = dev_terminal::window_size(layout, application::expected_scale());
    let size = (
        width.saturating_add(2 * TERMINAL_MARGIN_PX),
        height.saturating_add(2 * TERMINAL_MARGIN_PX),
    );
    let opened = Rc::new(RefCell::new(None));
    let decorated = arguments.decorated;
    let exit = dev_scene::run_registered(&application, {
        let terminal = Rc::clone(&terminal);
        let opened = Rc::clone(&opened);
        move |application, exit| {
            let surface = open_window(
                application,
                config,
                &terminal,
                (size, decorated),
                CheckPlan {
                    compositor,
                    output,
                    rescale,
                    exit: exit.clone(),
                },
            );
            opened.replace(Some(surface));
            Ok(())
        }
    });
    opened.take();
    terminal.close();
    let stopped = backend
        .block_on(async { tokio::time::timeout(STOP_DURATION_MAX, terminal.finished()).await });
    backend.shut_down();
    if stopped.is_err() {
        eprintln!(
            "the scene's shell did not stop within {} seconds",
            STOP_DURATION_MAX.as_secs()
        );
    }
    Ok(exit)
}

/// The monitor scale a check changes to, as the compositor takes it and as the window sees it.
#[derive(Clone, Copy, Debug)]
struct Rescale {
    scale: f64,
    parsed: FramebufferScale,
}

/// What the scene checks once its text painted, and where it reports.
struct CheckPlan {
    compositor: Compositor,
    output: PathBuf,
    rescale: Option<Rescale>,
    exit: SceneExit,
}

/// Opens the window around `terminal`, `width` by `height` logical pixels inside GTK's title bar
/// and shadow when `decorated`, and checks the screen once its text painted, then closes the
/// window.
fn open_window(
    application: &libadwaita::Application,
    config: TerminalConfig,
    terminal: &Rc<TabTerminal>,
    ((width, height), decorated): ((i32, i32), bool),
    plan: CheckPlan,
) -> Rc<TerminalSurface<()>> {
    let colors = ChromeColors::from_config(&config.ghostty);
    let surface = Rc::new(TerminalSurface::new(config));
    let frame = gtk4::Box::builder()
        .margin_start(TERMINAL_MARGIN_PX)
        .margin_end(TERMINAL_MARGIN_PX)
        .margin_top(TERMINAL_MARGIN_PX)
        .margin_bottom(TERMINAL_MARGIN_PX)
        .build();
    frame.append(surface.widget());
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(decorated)
        .default_width(width)
        .default_height(height)
        .child(&frame)
        .build();
    style::load(&WidgetExt::display(&window), colors);
    let weak_surface = Rc::downgrade(&surface);
    let weak_terminal = Rc::downgrade(terminal);
    surface.widget().connect_resize(move |_, pixels| {
        if let (Some(surface), Some(terminal)) = (weak_surface.upgrade(), weak_terminal.upgrade()) {
            let scale = session_window::gtk_content_scale(pixels.scale);
            terminal.set_layout(surface.layout(pixels, scale));
        }
    });
    surface.show(Some(&ShownTerminal {
        id: (),
        frame: terminal.frame(),
        frame_updates: terminal.frame_updates(),
        input: terminal.input(),
    }));
    surface.widget().grab_focus();
    let (painted, painted_signal) = tokio::sync::oneshot::channel();
    surface.on_first_output_painted(move |(), _| {
        let _ = painted.send(());
    });
    let CheckPlan {
        compositor,
        output,
        rescale,
        exit,
    } = plan;
    glib::spawn_future_local(glib::clone!(
        #[weak]
        window,
        #[weak]
        surface,
        async move {
            let checked = glib::future_with_timeout(CHECK_DURATION_MAX, async {
                painted_signal
                    .await
                    .context("the window closed before its text painted")?;
                glib::timeout_future(SETTLE_DURATION).await;
                check_screen(&surface, compositor, &output).await?;
                let Some(rescale) = rescale else {
                    return Ok(());
                };
                let checked_scale = surface.widget().pixels().map(|pixels| pixels.scale);
                compositor.set_monitor_scale(rescale.scale).await?;
                // A compositor may round a scale it cannot show to one it can.
                let reached_scale = loop {
                    match surface.widget().pixels() {
                        Some(pixels)
                            if pixels.scale == rescale.parsed
                                || Some(pixels.scale) != checked_scale =>
                        {
                            break pixels.scale;
                        }
                        _ => glib::timeout_future(RESCALE_POLL_INTERVAL).await,
                    }
                };
                ensure!(
                    reached_scale == rescale.parsed,
                    "the monitor took the scale {} rather than {}",
                    reached_scale.factor(),
                    rescale.scale
                );
                glib::timeout_future(SETTLE_DURATION).await;
                let rescaled = output.join("rescaled");
                std::fs::create_dir_all(&rescaled)
                    .with_context(|| format!("making {}", rescaled.display()))?;
                check_screen(&surface, compositor, &rescaled).await
            })
            .await;
            match checked {
                Ok(result) => exit.report(result),
                Err(_) => exit.fail(format!(
                    "the check did not finish within {} seconds",
                    CHECK_DURATION_MAX.as_secs()
                )),
            }
            window.close();
        }
    ));
    window.present();
    surface
}

/// The compositor the scene runs in, which takes its screenshots and sets its monitor's scale.
#[derive(Clone, Copy, Debug)]
enum Compositor {
    /// The private GNOME Shell of `gnome-shell/harness/session.sh`, whose harness extension takes
    /// screenshots, and whose monitor `gdctl` scales.
    PrivateGnomeShell,
    /// A Hyprland session, whose window and monitor `hyprctl` reports and scales, and whose
    /// monitor `grim` captures.
    Hyprland,
}

impl Compositor {
    /// Hyprland when this process runs in a Hyprland session, which sets
    /// `HYPRLAND_INSTANCE_SIGNATURE`, and otherwise the private GNOME Shell.
    fn from_environment() -> Self {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            Self::Hyprland
        } else {
            Self::PrivateGnomeShell
        }
    }

    /// Writes a screenshot of the focused window's monitor into `path`, in its device pixels, and
    /// says where the window lies on it.
    async fn screenshot(self, path: &Path) -> anyhow::Result<ShotWindow> {
        match self {
            Self::PrivateGnomeShell => screenshot_gnome_shell(path).await,
            Self::Hyprland => screenshot_hyprland(path).await,
        }
    }

    async fn set_monitor_scale(self, scale: f64) -> anyhow::Result<()> {
        match self {
            Self::PrivateGnomeShell => set_monitor_scale_gnome_shell(scale).await,
            Self::Hyprland => set_monitor_scale_hyprland(scale).await,
        }
    }
}

/// Runs `arguments` under `timeout` without blocking the window's main loop, and returns what
/// the command printed, failing when it fails or outlasts the bound.
async fn run_bounded(arguments: &[&str]) -> anyhow::Result<String> {
    let command = arguments.join(" ");
    let mut process = Command::new("timeout");
    process.arg(COMMAND_DURATION_MAX_SECONDS).args(arguments);
    crate::gdk_environment::restore_child_environment(&mut process);
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    for (name, value) in process.get_envs() {
        match value {
            Some(value) => launcher.setenv(name, value, true),
            None => launcher.unsetenv(name),
        }
    }
    let argv: Vec<_> = std::iter::once(process.get_program())
        .chain(process.get_args())
        .collect();
    let process = launcher
        .spawn(&argv)
        .with_context(|| format!("running `{command}`"))?;
    let (stdout, stderr) = process
        .communicate_future(None)
        .await
        .with_context(|| format!("running `{command}`"))?;
    let text = |bytes: Option<glib::Bytes>| {
        bytes.map_or_else(String::new, |bytes| {
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    if process.is_successful() {
        return Ok(text(stdout));
    }
    let outcome = if !process.has_exited() {
        "was stopped by a signal".to_owned()
    } else if process.exit_status() == TIMEOUT_EXIT_STATUS {
        format!("did not finish within {COMMAND_DURATION_MAX_SECONDS} seconds")
    } else {
        format!("exited with status {}", process.exit_status())
    };
    bail!("`{command}` {outcome}: {}", text(stderr).trim())
}

/// Sets the first monitor's scale through `gdctl`, which asks Mutter on the session bus.
async fn set_monitor_scale_gnome_shell(scale: f64) -> anyhow::Result<()> {
    let listing = run_bounded(&["gdctl", "show"]).await?;
    let connector = listing
        .lines()
        .find_map(|line| line.split_once("Monitor ")?.1.split(' ').next())
        .context("`gdctl show` lists no monitor")?;
    run_bounded(&[
        "gdctl",
        "set",
        "--logical-monitor",
        "--primary",
        "--monitor",
        connector,
        "--scale",
        &scale.to_string(),
    ])
    .await
    .with_context(|| format!("`gdctl set` did not take the scale {scale}"))?;
    Ok(())
}

/// Sets the scale of the scene's window's monitor through `hyprctl`, with the monitor's
/// preferred mode and an automatic position.
async fn set_monitor_scale_hyprland(scale: f64) -> anyhow::Result<()> {
    let name = hyprland_placement().await?.monitor.name;
    // A Lua configuration takes monitor rules through `eval` and a hyprlang one through
    // `keyword`; Hyprland answers `ok` to the one it took. Rust's quoted monitor name is a Lua
    // string literal.
    let rule = format!(
        "hl.monitor({{ output = {name:?}, mode = \"preferred\", position = \"auto\", scale = {scale} }})"
    );
    let evaluated = run_bounded(&["hyprctl", "eval", &rule]).await?;
    if evaluated.trim() == "ok" {
        return Ok(());
    }
    let keyword = run_bounded(&[
        "hyprctl",
        "keyword",
        "monitor",
        &format!("{name},preferred,auto,{scale}"),
    ])
    .await?;
    ensure!(
        keyword.trim() == "ok",
        "Hyprland took the scale {scale} for {name} neither through `hyprctl eval`, which \
         answered {:?}, nor through `hyprctl keyword`, which answered {:?}",
        evaluated.trim(),
        keyword.trim()
    );
    Ok(())
}

/// Compares the screen's pixels under the terminal with the frame it shows, retrying a
/// screenshot during which the terminal drew another frame.
async fn check_screen(
    surface: &TerminalSurface<()>,
    compositor: Compositor,
    output: &Path,
) -> anyhow::Result<()> {
    let canvas = surface.widget();
    let screenshot_path = output.join("screenshot.png");
    for _ in 0..SCREENSHOT_ATTEMPTS_MAX {
        let frame = canvas
            .shown_texture()
            .context("the terminal shows no frame")?;
        let placed = canvas
            .surface_frame()
            .context("the terminal lies on no surface")?;
        let window = compositor.screenshot(&screenshot_path).await?;
        if canvas.shown_texture().as_ref() != Some(&frame) {
            continue;
        }
        return compare(&screenshot_path, &frame, placed, window, output);
    }
    bail!("the terminal drew a new frame during each of {SCREENSHOT_ATTEMPTS_MAX} screenshots")
}

/// Where a screenshot shows the focused window: its surface's logical place on the screenshot,
/// which it may pass by up to `position_slack` logical pixels rightward and downward, and its
/// monitor's scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShotWindow {
    x: f64,
    y: f64,
    position_slack: f64,
    scale: f64,
}

/// Asks the private shell's harness for a screenshot into `path`.
async fn screenshot_gnome_shell(path: &Path) -> anyhow::Result<ShotWindow> {
    let connection = gio::bus_get_future(gio::BusType::Session)
        .await
        .context("reaching the session bus")?;
    let path = path
        .to_str()
        .context("the screenshot's path is not UTF-8")?;
    let reply = connection
        .call_future(
            Some("org.gnome.Shell"),
            "/io/github/mimux/Session",
            "io.github.mimux.Session1",
            "Screenshot",
            Some(&(path,).to_variant()),
            Some(glib::VariantTy::new("((dddd)d)").context("the reply's type")?),
            gio::DBusCallFlags::NONE,
            SCREENSHOT_TIMEOUT_MS,
        )
        .await
        .context("asking the harness for a screenshot; is this the private GNOME Shell?")?;
    let ((x, y, _, _), scale) = reply
        .get::<((f64, f64, f64, f64), f64)>()
        .context("reading the harness's screenshot reply")?;
    Ok(ShotWindow {
        x,
        y,
        position_slack: 0.0,
        scale,
    })
}

/// Captures the monitor of Hyprland's focused window, the scene's, into `path` with `grim`,
/// which writes the monitor's device pixels.
async fn screenshot_hyprland(path: &Path) -> anyhow::Result<ShotWindow> {
    let placement = hyprland_placement().await?;
    let path = path
        .to_str()
        .context("the screenshot's path is not UTF-8")?;
    run_bounded(&["grim", "-o", &placement.monitor.name, path]).await?;
    Ok(placement.shot_window())
}

async fn hyprland_placement() -> anyhow::Result<HyprlandPlacement> {
    let active_window = run_bounded(&["hyprctl", "-j", "activewindow"]).await?;
    let monitors = run_bounded(&["hyprctl", "-j", "monitors"]).await?;
    HyprlandPlacement::parse(&active_window, &monitors, std::process::id())
}

/// What the scene reads of `hyprctl -j activewindow`.
#[derive(Debug, Deserialize)]
struct HyprlandWindow {
    /// The window's logical place in Hyprland's layout, which `hyprctl` truncates to whole
    /// pixels. Hyprland draws the window's surface from there; it tells every window it is
    /// tiled, so GTK draws no shadow around it.
    at: [f64; 2],
    /// The `id` of its monitor.
    monitor: i64,
    pid: i64,
}

/// What the scene reads of a monitor in `hyprctl -j monitors`.
#[derive(Debug, Deserialize)]
struct HyprlandMonitor {
    id: i64,
    name: String,
    /// The monitor's logical place in Hyprland's layout.
    x: f64,
    y: f64,
    scale: f64,
}

/// Hyprland's focused window, which the scene's process owns, and its monitor.
#[derive(Debug)]
struct HyprlandPlacement {
    window: HyprlandWindow,
    monitor: HyprlandMonitor,
}

impl HyprlandPlacement {
    /// Reads the output of `hyprctl -j activewindow` and `hyprctl -j monitors`, failing unless
    /// process `pid` owns the focused window, so a screenshot of another window is never compared.
    fn parse(active_window: &str, monitors: &str, pid: u32) -> anyhow::Result<Self> {
        ensure!(
            active_window.trim() != "{}",
            "Hyprland has no focused window"
        );
        let window: HyprlandWindow =
            serde_json::from_str(active_window).context("reading `hyprctl -j activewindow`")?;
        ensure!(
            window.pid == i64::from(pid),
            "Hyprland's focused window belongs to process {}, not to this check's process {pid}",
            window.pid
        );
        let monitors: Vec<HyprlandMonitor> =
            serde_json::from_str(monitors).context("reading `hyprctl -j monitors`")?;
        let monitor = monitors
            .into_iter()
            .find(|monitor| monitor.id == window.monitor)
            .with_context(|| {
                format!(
                    "`hyprctl -j monitors` lists no monitor {}, which holds the focused window",
                    window.monitor
                )
            })?;
        Ok(Self { window, monitor })
    }

    /// The window's place on a screenshot of its monitor.
    fn shot_window(&self) -> ShotWindow {
        let [x, y] = self.window.at;
        ShotWindow {
            x: x - self.monitor.x,
            y: y - self.monitor.y,
            position_slack: HYPRLAND_POSITION_SLACK,
            scale: self.monitor.scale,
        }
    }
}

/// The device pixels a window's left or top edge may lie on, when the screenshot puts it at
/// `logical` logical pixels and it may lie up to `slack` farther: the compositor places a window
/// on the device pixel nearest its logical place.
fn device_positions(logical: f64, slack: f64, scale: f64) -> RangeInclusive<i64> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "screen coordinates fit in i64"
    )]
    let device = |logical: f64| (logical * scale).round() as i64;
    device(logical)..=device(logical + slack)
}

/// Compares the screenshot at `screenshot_path` under the terminal with `frame`, which `placed`
/// says where the window draws, writing both and their differences into `output`.
fn compare(
    screenshot_path: &Path,
    frame: &gdk::Texture,
    placed: SurfaceFrame,
    window: ShotWindow,
    output: &Path,
) -> anyhow::Result<()> {
    let pixels = placed.pixels;
    let scale = pixels.scale.factor();
    ensure!(
        (window.scale - scale).abs() < 1e-3,
        "the terminal draws at {scale} on a monitor at {}",
        window.scale
    );
    let kind = frame.type_().name();
    let frame = Rgba::download(frame).flipped();
    ensure!(
        (frame.width, frame.height) == (pixels.width, pixels.height),
        "the terminal's frame is {}x{} for its {}x{} device pixels",
        frame.width,
        frame.height,
        pixels.width,
        pixels.height
    );
    let screen = Rgba::download(
        &gdk::Texture::from_filename(screenshot_path)
            .with_context(|| format!("reading {}", screenshot_path.display()))?,
    );
    let lefts = device_positions(window.x, window.position_slack, window.scale);
    let tops = device_positions(window.y, window.position_slack, window.scale);
    let mut closest: Option<ScreenCrop> = None;
    for top in tops.clone() {
        for left in lefts.clone() {
            let (left, top) = (left + placed.x, top + placed.y);
            let Some(shown) = screen.crop(left, top, frame.width, frame.height) else {
                continue;
            };
            let difference = Difference::between(&shown, &frame);
            if closest.as_ref().is_none_or(|closest| {
                difference.pixels_beyond_tolerance < closest.difference.pixels_beyond_tolerance
            }) {
                closest = Some(ScreenCrop {
                    left,
                    top,
                    shown,
                    difference,
                });
            }
        }
    }
    let ScreenCrop {
        left,
        top,
        shown,
        difference,
    } = closest.with_context(|| {
        format!(
            "the terminal's {}x{} pixels at {},{} leave the {}x{} screenshot",
            frame.width,
            frame.height,
            lefts.start() + placed.x,
            tops.start() + placed.y,
            screen.width,
            screen.height
        )
    })?;
    shown.write(&output.join("screen.png"))?;
    frame.write(&output.join("frame.png"))?;
    difference.picture.write(&output.join("difference.png"))?;
    println!(
        "{}x{} terminal pixels of a {kind} at {left},{top} at {scale}: {} differ by more than {CHANNEL_TOLERANCE}, the most by {}",
        frame.width, frame.height, difference.pixels_beyond_tolerance, difference.channel_max
    );
    ensure!(
        difference.pixels_beyond_tolerance == 0,
        "the screen shows the terminal's frame resampled: {} of its pixels differ, as {} shows",
        difference.pixels_beyond_tolerance,
        output.join("difference.png").display()
    );
    Ok(())
}

/// The screen's pixels where the terminal may lie, and how they differ from its frame.
struct ScreenCrop {
    left: i64,
    top: i64,
    shown: Rgba,
    difference: Difference,
}

/// Straight RGBA pixels, rows from the top down.
struct Rgba {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

const RGBA_BYTES: usize = 4;

impl Rgba {
    fn download(texture: &gdk::Texture) -> Self {
        let mut downloader = gdk::TextureDownloader::new(texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let (width, height) = (
            u32::try_from(texture.width()).unwrap_or(0),
            u32::try_from(texture.height()).unwrap_or(0),
        );
        let row_length = width as usize * RGBA_BYTES;
        let bytes = bytes
            .chunks(stride.max(1))
            .take(height as usize)
            .flat_map(|row| &row[..row_length.min(row.len())])
            .copied()
            .collect();
        Self {
            width,
            height,
            bytes,
        }
    }

    /// The picture upside down, as a GL frame's rows run from the bottom up.
    fn flipped(self) -> Self {
        let row_length = self.width as usize * RGBA_BYTES;
        let bytes = self
            .bytes
            .chunks(row_length.max(1))
            .rev()
            .flatten()
            .copied()
            .collect();
        Self { bytes, ..self }
    }

    /// The `width` by `height` pixels from `(left, top)`; `None` when they leave the picture.
    fn crop(&self, left: i64, top: i64, width: u32, height: u32) -> Option<Self> {
        let left = usize::try_from(left).ok()?;
        let top = usize::try_from(top).ok()?;
        let (width_px, height_px) = (width as usize, height as usize);
        if left + width_px > self.width as usize || top + height_px > self.height as usize {
            return None;
        }
        let row_length = self.width as usize * RGBA_BYTES;
        let bytes = (top..top + height_px)
            .flat_map(|row| {
                let start = row * row_length + left * RGBA_BYTES;
                &self.bytes[start..start + width_px * RGBA_BYTES]
            })
            .copied()
            .collect();
        Some(Self {
            width,
            height,
            bytes,
        })
    }

    fn write(&self, path: &Path) -> anyhow::Result<()> {
        let texture = gdk::MemoryTexture::new(
            i32::try_from(self.width).context("the picture is too wide")?,
            i32::try_from(self.height).context("the picture is too tall")?,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from(&self.bytes),
            self.width as usize * RGBA_BYTES,
        );
        texture
            .save_to_png(path)
            .with_context(|| format!("writing {}", path.display()))
    }
}

/// How two pictures of one size differ in their color channels.
struct Difference {
    pixels_beyond_tolerance: usize,
    channel_max: u8,
    /// The frame dimmed, with differing pixels in magenta.
    picture: Rgba,
}

impl Difference {
    fn between(shown: &Rgba, frame: &Rgba) -> Self {
        let mut pixels_beyond_tolerance = 0;
        let mut channel_max = 0;
        let mut picture = Vec::with_capacity(frame.bytes.len());
        for (shown, framed) in shown
            .bytes
            .as_chunks::<RGBA_BYTES>()
            .0
            .iter()
            .zip(frame.bytes.as_chunks::<RGBA_BYTES>().0)
        {
            let channel = shown[..3]
                .iter()
                .zip(&framed[..3])
                .map(|(shown, framed)| shown.abs_diff(*framed))
                .max()
                .unwrap_or(0);
            channel_max = channel_max.max(channel);
            if channel > CHANNEL_TOLERANCE {
                pixels_beyond_tolerance += 1;
                picture.extend_from_slice(&[255, 0, 255, 255]);
            } else {
                picture.extend(framed[..3].iter().map(|value| value / 3));
                picture.push(255);
            }
        }
        Self {
            pixels_beyond_tolerance,
            channel_max,
            picture: Rgba {
                width: frame.width,
                height: frame.height,
                bytes: picture,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two monitors side by side, the second at 125% with a scale `hyprctl` prints as an integer
    /// for the first, among fields the scene ignores.
    const MONITORS: &str = r#"[{
        "id": 0, "name": "DP-3", "width": 2560, "height": 1440, "x": 0, "y": 0,
        "scale": 2, "transform": 0, "focused": false
    }, {
        "id": 1, "name": "eDP-2", "width": 1920, "height": 1200, "x": 1280, "y": 120,
        "scale": 1.25, "transform": 0, "focused": true
    }]"#;

    fn active_window(pid: u32) -> String {
        format!(
            r#"{{
                "address": "0x5f1e0c4a2b30", "mapped": true, "at": [1501, 407],
                "size": [700, 380], "floating": true, "monitor": 1,
                "class": "io.github.mimux.Gui.DevScaleCheck", "pid": {pid}, "xwayland": false
            }}"#
        )
    }

    #[test]
    fn a_hyprland_window_lies_on_its_monitors_screenshot_from_its_place_less_the_monitors() {
        let placement = HyprlandPlacement::parse(&active_window(4242), MONITORS, 4242).unwrap();

        assert_eq!(placement.monitor.name, "eDP-2");
        assert_eq!(
            placement.shot_window(),
            ShotWindow {
                x: 221.0,
                y: 287.0,
                position_slack: HYPRLAND_POSITION_SLACK,
                scale: 1.25,
            }
        );
    }

    #[test]
    fn another_processs_focused_window_fails_the_hyprland_placement() {
        let error = HyprlandPlacement::parse(&active_window(4242), MONITORS, 7).unwrap_err();

        assert!(
            error.to_string().contains("process 4242"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn hyprland_without_a_focused_window_fails_the_placement() {
        let error = HyprlandPlacement::parse("{}\n", MONITORS, 4242).unwrap_err();

        assert_eq!(error.to_string(), "Hyprland has no focused window");
    }

    #[test]
    fn a_window_on_an_unlisted_monitor_fails_the_hyprland_placement() {
        let error = HyprlandPlacement::parse(&active_window(4242), "[]", 4242).unwrap_err();

        assert!(
            error.to_string().contains("no monitor 1"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn an_exact_place_lies_on_one_device_pixel() {
        assert_eq!(device_positions(221.0, 0.0, 1.25), 276..=276);
    }

    #[test]
    fn a_truncated_place_lies_on_each_device_pixel_up_to_the_next_logical_pixel() {
        assert_eq!(device_positions(221.0, 1.0, 1.25), 276..=278);
        assert_eq!(device_positions(287.0, 1.0, 2.0), 574..=576);
    }
}
