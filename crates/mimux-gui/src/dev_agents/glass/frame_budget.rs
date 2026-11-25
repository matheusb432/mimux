//! `mimux-gui dev-frame-budget`: measures how long the GTK main thread spends on the terminal in
//! each frame, how long the render thread spends drawing each of the terminal's frames and where
//! that time goes, and whether the window's frame clock misses refreshes while a GTK animation runs
//! beside the terminal. The window is the [panel
//! scenes'](super::panels) session window chrome over a real terminal surface, maximized, with a
//! [dot circling](turning_dot) over the terminal's corner, which keeps the frame clock turning on
//! every refresh; [`FrameLoad`] chooses what the terminal runs and whether the glass moves.
//! `just gui frame-budget` runs each load on several monitors in the private headless GNOME
//! Shell, on the box's GPU.
//!
//! Once the window settled, the scene installs a [frame probe](crate::frame_probe) on the
//! terminal canvas and watches the window's frame clock for the requested time, then writes the
//! [records and their report](report) into its output directory and prints the report's summary.
//! [The recorder](recorder) says how it times each part; the probe's own work is left out of the
//! draws' segment wall times but counts toward a draw's CPU time. Over the same window the scene
//! reads [each DRM client's GPU time and the GPU's clock](gpu), and, when asked, [types
//! keys](keys) and follows each [to the screen](input_latency).

mod gpu;
mod input_latency;
mod keys;
mod load;
mod recorder;
mod report;
mod turning_dot;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context as _;
use clap::ValueEnum as _;
use gtk4::{glib, prelude::*};
use mimux_gui::{
    tab_terminal::{ProgramTerminalProbe, TabTerminal},
    window_shell::agents::AgentsPanelView,
};
use mimux_terminal_engine::{GridSize, SurfaceLayout};
use rustix::process::Pid;
use serde::Serialize;

use self::{
    gpu::{Frames, GpuReport, GpuWatch},
    input_latency::{InputLatencyReport, OutputTrail},
    keys::{TerminalTrace, Typed},
    recorder::{ClockWatch, Driver, Recorder, StageProbe, lock},
    report::{Recorded, Report},
    turning_dot::TurningDot,
};
use super::{
    CardKind, GRID_INITIAL, GlassScene, STOP_DURATION_MAX, ScenePanel, SceneShader,
    panels::{self, ChromeWindow},
    write_config,
};
use crate::{
    application,
    backend::{Backend, terminal_settings},
    dev_glass_light::GlassLightPreset,
    dev_scene::{self, SceneExit},
    frame_probe::drm_clients,
    glass_look::GlassLook,
    invocation::{DevFrameBudgetArguments, FrameLoad},
    session_window,
    tab_row::TabGlowLook,
    terminal_config::{ConfigSource, TerminalConfig},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevFrameBudget";
/// Long enough for the window to maximize, the shader to compile, and the terminal to print.
const SETTLE_DURATION: Duration = Duration::from_secs(3);
/// How long the scene waits after measuring for the last frames' presentations and GPU timings.
const DRAIN_DURATION: Duration = Duration::from_millis(400);
/// How often the glass loads open or close the palette or the column, longer than either's fade.
const GLASS_STEP_INTERVAL: Duration = Duration::from_millis(300);
/// The Agents column's width, the panel scenes' default.
const COLUMN_WIDTH_PX: u32 = 340;
const TURNING_DOT_SIZE_PX: i32 = 32;
const TURNING_DOT_MARGIN_PX: i32 = 24;
const STALL_INTERVAL: Duration = Duration::from_secs(1);
/// The refresh assumed when GDK estimated none, 60 Hz's.
const REFRESH_FALLBACK_US: u64 = 16_667;
/// How long before the recording ends the typing stops, so each key's frames reach the screen
/// while the scene still records them.
const TYPING_TAIL: Duration = Duration::from_millis(300);
/// How long the scene waits past the recording for the typing to stop: a key's two harness
/// calls, with room.
const TYPING_STOP_DURATION_MAX: Duration = Duration::from_secs(3);

/// What one run measures.
#[derive(Clone)]
struct Measure {
    load: FrameLoad,
    duration: Duration,
    output: PathBuf,
    cpu_only: bool,
    /// How long the main thread blocks once a second, when the run checks that stalls count.
    stall: Option<Duration>,
    /// How often the scene types a key, and what hears the program's terminal take the keys.
    typing: Option<(Duration, Arc<TerminalTrace>)>,
}

pub(in crate::dev_agents) fn run(
    view: AgentsPanelView,
    arguments: &DevFrameBudgetArguments,
) -> anyhow::Result<ExitCode> {
    let measure = Measure {
        load: arguments.load,
        duration: Duration::from_secs(arguments.seconds.get()),
        output: std::path::absolute(&arguments.output).context("locating the output")?,
        cpu_only: arguments.cpu_only,
        stall: arguments
            .stall_ms
            .map(|stall| Duration::from_millis(stall.get())),
        typing: arguments.type_interval_ms.map(|interval| {
            (
                Duration::from_millis(interval.get()),
                Arc::new(TerminalTrace::default()),
            )
        }),
    };
    std::fs::create_dir_all(&measure.output).context("making the output directory")?;
    drm_clients::arm_render_thread_claim();
    let directory = tempfile::tempdir().context("making the scene's directory")?;
    let shader = if arguments.custom_shaders.is_empty() {
        load::shader(measure.load)
    } else {
        SceneShader::Files(arguments.custom_shaders.clone())
    };
    let config_path = write_config(directory.path(), &shader, arguments.custom_shader_fps)?;
    let command = load::program(measure.load, directory.path(), arguments.seconds.get())?;
    let application = dev_scene::register(APPLICATION_ID)?;
    let loaded = ConfigSource::File(config_path)
        .load(application::expected_content_scale())
        .context("measuring the terminal font")?;
    loaded.log();
    let config = loaded.config;
    if let SceneShader::Files(files) = &shader {
        anyhow::ensure!(
            config.custom_shaders.len() == files.len(),
            "the custom shaders did not load, as the log above says"
        );
    }
    let metrics = config.initial_metrics();
    let layout = SurfaceLayout {
        grid: GridSize::new(GRID_INITIAL.0, GRID_INITIAL.1),
        cell: metrics.cell,
        padding: metrics.padding,
    };
    let backend = Backend::new()?;
    let probe = measure
        .typing
        .as_ref()
        .map(|(_, trace)| Arc::clone(trace) as Arc<dyn ProgramTerminalProbe>);
    let (terminal, _events) = backend
        .start_probed_program(&command, &config.ghostty, layout, probe)
        .context("starting the load's program")?;
    terminal.set_settings(terminal_settings(&config));
    let terminal = Rc::new(terminal);
    let scene = GlassScene {
        view,
        shader,
        look: GlassLook::SMOKED,
        light: GlassLightPreset::default(),
        column_width: COLUMN_WIDTH_PX,
        output: measure.output.clone(),
        drag_log: None,
        panel: Some(ScenePanel::Card(CardKind::Palette)),
        size: super::WINDOW_SIZE_PX,
        stylesheet: None,
        tab_glow: TabGlowLook::WINDOW,
    };
    let opened = Rc::new(RefCell::new(None));
    let runtime = backend.runtime_handle();
    let exit = dev_scene::run_registered(&application, {
        let terminal = Rc::clone(&terminal);
        let opened = Rc::clone(&opened);
        move |application, exit| {
            let window = open(application, (config, &terminal), scene, &runtime, measure)?;
            measure_later(&window, exit.clone());
            opened.replace(Some(window));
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
            "the load's program did not stop within {} seconds",
            STOP_DURATION_MAX.as_secs()
        );
    }
    Ok(exit)
}

/// The open scene and what it measures.
struct BudgetWindow {
    chrome: ChromeWindow,
    measure: Measure,
}

/// Opens the session window's chrome maximized over the terminal, with GTK's animations on and the
/// dot circling, and starts moving the glass under a load that moves it.
fn open(
    application: &libadwaita::Application,
    (config, terminal): (TerminalConfig, &Rc<TabTerminal>),
    scene: GlassScene,
    runtime: &tokio::runtime::Handle,
    measure: Measure,
) -> anyhow::Result<Rc<BudgetWindow>> {
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    let panel = ScenePanel::Card(CardKind::Palette);
    let chrome = panels::compose(
        application,
        (config, terminal),
        (scene, panel),
        runtime.clone(),
    )?;
    chrome.window.maximize();
    let turning_dot = TurningDot::new(TURNING_DOT_SIZE_PX);
    turning_dot.set_halign(gtk4::Align::End);
    turning_dot.set_valign(gtk4::Align::End);
    turning_dot.set_margin_end(TURNING_DOT_MARGIN_PX);
    turning_dot.set_margin_bottom(TURNING_DOT_MARGIN_PX);
    chrome.stage.add_overlay(&turning_dot);
    let surface = Rc::downgrade(&chrome.surface);
    chrome.window.connect_is_active_notify(move |_| {
        if let Some(surface) = surface.upgrade() {
            surface.update_focus();
        }
    });
    chrome.surface.widget().grab_focus();
    let moves_glass = load::moves_glass(measure.load);
    let stall = measure.stall;
    let window = Rc::new(BudgetWindow { chrome, measure });
    if moves_glass {
        window.chrome.column.show(true);
        move_glass(Rc::downgrade(&window));
    }
    if let Some(stall) = stall {
        stall_every_second(Rc::downgrade(&window), stall);
    }
    Ok(window)
}

/// Blocks the main thread for `stall` once a second while the window lives.
fn stall_every_second(window: Weak<BudgetWindow>, stall: Duration) {
    glib::timeout_add_local(STALL_INTERVAL, move || {
        if window.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        std::thread::sleep(stall);
        glib::ControlFlow::Continue
    });
}

/// One step of the glass's motion.
#[derive(Clone, Copy, Debug)]
enum GlassStep {
    OpenPalette,
    ClosePalette,
    CloseColumn,
    OpenColumn,
}

/// Opens the palette, closes it, closes the Agents column, and opens it again, one step every
/// [`GLASS_STEP_INTERVAL`], while the window lives; the keyboard goes back to the terminal after
/// the palette closes, as in the session window.
fn move_glass(window: Weak<BudgetWindow>) {
    const STEPS: [GlassStep; 4] = [
        GlassStep::OpenPalette,
        GlassStep::ClosePalette,
        GlassStep::CloseColumn,
        GlassStep::OpenColumn,
    ];
    let mut steps = STEPS.into_iter().cycle();
    glib::timeout_add_local(GLASS_STEP_INTERVAL, move || {
        let (Some(window), Some(step)) = (window.upgrade(), steps.next()) else {
            return glib::ControlFlow::Break;
        };
        let chrome = &window.chrome;
        match step {
            GlassStep::OpenPalette => {
                if let Some(card) = chrome.card() {
                    card.open();
                }
            }
            GlassStep::ClosePalette => {
                if let Some(card) = chrome.card() {
                    card.close();
                }
                chrome.surface.widget().grab_focus();
            }
            GlassStep::CloseColumn => {
                chrome.column.show(false);
            }
            GlassStep::OpenColumn => {
                chrome.column.show(true);
            }
        }
        glib::ControlFlow::Continue
    });
}

/// Measures once the window settled, writes the records and the report, and closes the window,
/// failing the scene on a failure.
fn measure_later(window: &Rc<BudgetWindow>, exit: SceneExit) {
    let window = Rc::downgrade(window);
    glib::spawn_future_local(async move {
        glib::timeout_future(SETTLE_DURATION).await;
        let Some(open) = window.upgrade() else {
            return;
        };
        exit.report(measure(&open).await);
        open.chrome.window.close();
    });
}

/// The environment a run measured in, which its report records.
#[derive(Debug, Serialize)]
struct Environment {
    load: String,
    seconds: u64,
    gpu_timing: bool,
    /// How long the main thread blocked once a second, in milliseconds, in a run checking that
    /// stalls count.
    stall_ms: Option<u128>,
    host: String,
    gtk: String,
    /// The type of GTK's renderer for the window, such as `GskGLRenderer`.
    gsk_renderer: Option<String>,
    gl: Option<Driver>,
    /// The compositor's process and command, from the window's Wayland connection.
    compositor_pid: Option<i32>,
    compositor_command: Option<String>,
    /// The ACPI platform profile, where the firmware has one.
    platform_profile: Option<String>,
    /// The terminal's framebuffer in device pixels and its grid.
    width_px: u32,
    height_px: u32,
    scale: f64,
    columns: u16,
    rows: u16,
    /// The one-minute load average as the run started and as it ended.
    load_average: [String; 2],
    /// Snapshots, draws, and cycles beyond the recorder's bound, and cycles whose timings GDK
    /// lost.
    dropped_records: usize,
    timings_lost: usize,
}

#[derive(Serialize)]
struct RunReport {
    environment: Environment,
    report: Report,
    /// The GPU's time for each DRM client of this process and of the compositor, and its clock.
    gpu: GpuReport,
    /// The typed keys' time to the screen, when the run typed.
    input_latency: Option<InputLatencyReport>,
}

/// Records the window for the measure's duration and writes what it recorded.
async fn measure(window: &BudgetWindow) -> anyhow::Result<()> {
    let measure = &window.measure;
    let chrome = &window.chrome;
    let canvas = chrome.surface.widget();
    let clock = chrome
        .window
        .frame_clock()
        .context("the window has no frame clock")?;
    let compositor = gpu::compositor_pid(&canvas.display())
        .inspect_err(|error| eprintln!("the compositor's process is unknown: {error:#}"))
        .ok();
    let load_average_start = load_average();
    let gpu_watch = GpuWatch::start(compositor);
    let recording = Arc::new(Mutex::new(Recorder::start(measure.cpu_only)));
    let watch = ClockWatch::new(&clock, &recording);
    canvas.set_frame_probe(Some(Arc::new(StageProbe(Arc::clone(&recording)))));
    let typing = measure.typing.as_ref().map(|(interval, trace)| {
        trace.set_recording(true);
        glib::spawn_future_local(keys::type_keys(
            *interval,
            measure.duration.saturating_sub(TYPING_TAIL),
        ))
    });
    glib::timeout_future(measure.duration).await;
    lock(&recording).stop();
    let gpu_recording = gpu_watch.stop();
    glib::timeout_future(DRAIN_DURATION).await;
    let typed = match typing {
        Some(typing) => Some(finish_typing(typing).await),
        None => None,
    };
    // The next draw reads the GPU timings that answered meanwhile.
    let _ = glib::future_with_timeout(DRAIN_DURATION, canvas.frame_drawn()).await;
    canvas.set_frame_probe(None);
    watch.stop();
    let recorded = lock(&recording).take();
    let report = Report::new(&recorded, REFRESH_FALLBACK_US);
    let gpu = gpu_recording.report(Frames {
        window: report.presented,
        terminal: report.draws,
    });
    let environment =
        describe_environment(window, &lock(&recording), (load_average_start, compositor))?;
    let output = &measure.output;
    write(output, "frames.tsv", &report::cycles_table(&recorded))?;
    write(output, "snapshots.tsv", &report::snapshots_table(&recorded))?;
    write(output, "draws.tsv", &report::draws_table(&recorded))?;
    let input_latency = match (typed, measure.typing.as_ref()) {
        (Some(typed), Some((_, trace))) => Some(follow_keys(
            measure,
            (typed, trace),
            &recorded,
            report.refresh_us,
        )?),
        _ => None,
    };
    let summary = summarize(&environment, &report, &gpu, input_latency.as_ref());
    let run = RunReport {
        environment,
        report,
        gpu,
        input_latency,
    };
    let json = serde_json::to_string_pretty(&run).context("writing the report")?;
    write(output, "report.json", &json)?;
    println!("{summary}");
    Ok(())
}

/// The keys the typing pressed, once it stopped; a typing that failed or did not stop in time
/// pressed none.
async fn finish_typing(typing: glib::JoinHandle<Typed>) -> Typed {
    glib::future_with_timeout(TYPING_STOP_DURATION_MAX, typing)
        .await
        .map_err(|_| "the typing did not stop in time".to_owned())
        .and_then(|typed| typed.map_err(|error| format!("the typing failed: {error}")))
        .unwrap_or_else(|problem| Typed {
            pressed_us: Vec::new(),
            problem: Some(problem),
        })
}

/// Follows each key `typed` to the screen through what `trace` heard and the run recorded,
/// and writes the keys into the measure's output.
fn follow_keys(
    measure: &Measure,
    (typed, trace): (Typed, &TerminalTrace),
    recorded: &Recorded,
    refresh_us: u64,
) -> anyhow::Result<InputLatencyReport> {
    trace.set_recording(false);
    let terminal = trace.take();
    let keys = input_latency::match_keys(
        &typed.pressed_us,
        OutputTrail {
            writes: &terminal.writes,
            echoes: &terminal.echoes,
            drawn: &recorded.outputs_drawn,
            taken: &recorded.outputs_taken,
            presentations: &recorded.presentations,
        },
    );
    write(
        &measure.output,
        "keys.tsv",
        &input_latency::keys_table(&keys),
    )?;
    Ok(InputLatencyReport::new(
        &keys,
        refresh_us,
        !load::writes_on_its_own(measure.load),
        typed.problem,
    ))
}

/// The environment `window` measured in, from `recorder`, the load average as the recording
/// started, and the compositor's process.
fn describe_environment(
    window: &BudgetWindow,
    recorder: &Recorder,
    (load_average_start, compositor): (String, Option<Pid>),
) -> anyhow::Result<Environment> {
    let measure = &window.measure;
    let chrome = &window.chrome;
    let pixels = chrome
        .surface
        .pixels()
        .context("the terminal lies on no surface")?;
    let grid = chrome
        .surface
        .layout(pixels, session_window::gtk_content_scale(pixels.scale))
        .grid;
    let (dropped_records, timings_lost) = recorder.losses();
    Ok(Environment {
        load: measure
            .load
            .to_possible_value()
            .map_or_else(String::new, |value| value.get_name().to_owned()),
        seconds: measure.duration.as_secs(),
        gpu_timing: !measure.cpu_only,
        stall_ms: measure.stall.map(|stall| stall.as_millis()),
        host: read_trimmed(Path::new("/proc/sys/kernel/hostname")),
        gtk: format!(
            "{}.{}.{}",
            gtk4::major_version(),
            gtk4::minor_version(),
            gtk4::micro_version()
        ),
        gsk_renderer: chrome
            .window
            .renderer()
            .map(|renderer| renderer.type_().name().to_owned()),
        gl: recorder.driver(),
        compositor_pid: compositor.map(|pid| pid.as_raw_nonzero().get()),
        compositor_command: compositor.and_then(gpu::process_command),
        platform_profile: gpu::platform_profile(),
        width_px: pixels.width,
        height_px: pixels.height,
        scale: pixels.scale.factor(),
        columns: grid.columns(),
        rows: grid.rows(),
        load_average: [load_average_start, load_average()],
        dropped_records,
        timings_lost,
    })
}

/// The run's line for its log.
fn summarize(
    environment: &Environment,
    report: &Report,
    gpu: &GpuReport,
    input_latency: Option<&InputLatencyReport>,
) -> String {
    let typing =
        input_latency.map_or_else(String::new, |latency| format!("; {}", latency.summary()));
    format!(
        "{} on {} at {}x{} px, scale {}, {}x{} cells: {}; {}{typing}",
        environment.load,
        environment
            .gl
            .as_ref()
            .map_or("an unknown GL renderer", |gl| gl.renderer.as_str()),
        environment.width_px,
        environment.height_px,
        environment.scale,
        environment.columns,
        environment.rows,
        report.summary(),
        gpu.summary(),
    )
}

fn write(directory: &Path, name: &str, contents: &str) -> anyhow::Result<()> {
    let path = directory.join(name);
    std::fs::write(&path, contents).with_context(|| format!("writing {}", path.display()))
}

/// The one-minute load average, or an empty string where the system does not say.
pub(super) fn load_average() -> String {
    read_trimmed(Path::new("/proc/loadavg"))
        .split_whitespace()
        .next()
        .map_or_else(String::new, str::to_owned)
}

fn read_trimmed(path: &Path) -> String {
    std::fs::read_to_string(path).map_or_else(|_| String::new(), |text| text.trim().to_owned())
}
