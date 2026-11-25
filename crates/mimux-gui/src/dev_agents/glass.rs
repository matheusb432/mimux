//! The glass scenes of `mimux-gui dev-agents`: the Agents column over a real terminal surface,
//! which runs a shell printing invented output under an invented, animated landscape shader, so
//! the column's glass blurs a moving picture as it does in the session window. The column, its
//! inset, and its glass are the session window's own; only the tab, the server, and the window's
//! chrome are missing. A scene without the shader shows the glass over the flat background.
//!
//! The scene's [`GlassLook`] starts from the window's and takes the tuning flags, so renders of
//! several tunings can be compared, and `--shader` runs custom shader files, read where they are,
//! instead of the landscape, or `--plain` none. With [`--drag-log`](drag) the scene drags the
//! column's edge before taking its picture, and `--stylesheet` loads rules over the window's own,
//! so an audition's tunings can be drawn without rebuilding.

mod cards;
mod catalog_editor;
mod drag;
pub(super) mod frame_budget;
mod panels;
mod shaders;

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    fmt::Write as _,
    num::NonZeroU16,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::{Rc, Weak},
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    tab_terminal::{ProgramCommand, TabTerminal},
    window_shell::agents::AgentsPanelView,
};
use mimux_models::ghostty::config::ShaderFrameRate;
use mimux_terminal_engine::{GridSize, SurfaceLayout};

use crate::{
    agents_column::{AgentsColumn, ColumnChange},
    agents_panel::{AgentsPanelHandler, PANEL_WIDTH_MIN_PX},
    agents_resume_modal::ResumeModal,
    agents_sidebar::AgentsSidebar,
    application,
    backend::{Backend, terminal_settings},
    dev_glass_light::{self, GlassLightPreset},
    dev_scene::{self, SceneExit},
    glass_look::{self, ColumnGlass, GlassLook},
    invocation::DevAgentsArguments,
    overlay_layer::OverlayLayer,
    session_window,
    style::{self, ChromeColors},
    terminal_config::{ConfigSource, TerminalConfig},
    terminal_surface::{ShownTerminal, TerminalSurface},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents.Glass";
/// The window's size in logical pixels, the MUX-0340 concept pictures' at scale 2.
pub(super) const WINDOW_SIZE_PX: (i32, i32) = (1360, 860);
const TERMINAL_WIDTH_MIN_PX: u32 = 320;
/// The grid the shell starts on, before the surface lays it out.
const GRID_INITIAL: (NonZeroU16, NonZeroU16) = (
    NonZeroU16::MIN.saturating_add(79),
    NonZeroU16::MIN.saturating_add(23),
);
/// Long enough for llvmpipe to compile the shader and the shell to print.
const SETTLE_DURATION: Duration = Duration::from_millis(2500);
/// Bounds the wait for the shell to stop once the picture is taken.
const STOP_DURATION_MAX: Duration = Duration::from_secs(3);
const LANDSCAPE_SHADER: &str = include_str!("glass_landscape.glsl");
/// Invented output in the colors of a test run, so the grid beside the column has text.
const TERMINAL_TEXT: &str = concat!(
    "\x1b[36matlas\x1b[0m on \x1b[35mmain\x1b[0m with \x1b[34mv2.4.0\x1b[0m\r\n",
    "\x1b[32m❯\x1b[0m cargo nextest run -p billing\r\n",
    "   \x1b[1;32mCompiling\x1b[0m billing v2.4.0\r\n",
    "    \x1b[1;32mFinished\x1b[0m \x1b[33mtest\x1b[0m profile in 8.42s\r\n",
    "    \x1b[1;32mStarting\x1b[0m 148 tests across 12 binaries\r\n",
    "        \x1b[1;32mPASS\x1b[0m [0.031s] billing queue::tenant::splits_by_tenant\r\n",
    "        \x1b[1;32mPASS\x1b[0m [0.044s] billing queue::tenant::keeps_order_within\r\n",
    "        \x1b[1;32mPASS\x1b[0m [0.052s] billing invoice::rounds_half_even\r\n",
    "        \x1b[1;32mPASS\x1b[0m [0.118s] billing ledger::replays_a_day\r\n",
    "        \x1b[1;32mPASS\x1b[0m [0.204s] billing queue::drains_on_shutdown\r\n",
    "   \x1b[1;33mCanceling\x1b[0m due to interrupt\r\n",
    "\x1b[36matlas\x1b[0m on \x1b[35mmain\x1b[0m with \x1b[34mv2.4.0\x1b[0m\r\n",
    "\x1b[32m❯\x1b[0m ",
);

pub(super) use self::{cards::CardKind, panels::ScenePanel};

/// What the terminal beneath the column runs.
pub(super) enum SceneShader {
    /// No custom shader, so the glass tints the flat background.
    Plain,
    Landscape,
    /// Custom shader files, chained in order.
    Files(Vec<PathBuf>),
}

/// What one glass scene draws.
pub(super) struct GlassScene {
    pub(super) view: AgentsPanelView,
    pub(super) shader: SceneShader,
    pub(super) look: GlassLook,
    pub(super) light: GlassLightPreset,
    pub(super) column_width: u32,
    pub(super) output: PathBuf,
    /// Where the drag writes its frames, when the scene drags the column's edge.
    pub(super) drag_log: Option<PathBuf>,
    /// The window's panel the scene opens, in the window's chrome.
    pub(super) panel: Option<ScenePanel>,
    /// The window's size in logical pixels, for a panel scene.
    pub(super) size: (i32, i32),
    /// Rules loaded over the window's stylesheet.
    pub(super) stylesheet: Option<PathBuf>,
    /// How strongly the shown tab glows, in a scene with the window's chrome.
    pub(super) tab_glow: crate::tab_row::TabGlowLook,
}

/// The window's look with the tunings `arguments` give.
pub(super) fn look(arguments: &DevAgentsArguments) -> anyhow::Result<GlassLook> {
    let window = GlassLook::SMOKED;
    let tint = match &arguments.tint {
        Some(tint) => {
            gdk::RGBA::parse(tint.as_str()).with_context(|| format!("reading the tint `{tint}`"))?
        }
        None => window.tint,
    };
    Ok(GlassLook {
        blur_radius: arguments.blur_radius.unwrap_or(window.blur_radius),
        blur_passes: arguments.blur_passes.unwrap_or(window.blur_passes),
        saturation: arguments.saturation.unwrap_or(window.saturation),
        brightness: arguments.brightness.unwrap_or(window.brightness),
        tint,
    })
}

pub(super) fn run(scene: GlassScene) -> anyhow::Result<ExitCode> {
    let directory = tempfile::tempdir().context("making the scene's directory")?;
    let config_path = write_config(directory.path(), &scene.shader, None)?;
    let application = dev_scene::register(APPLICATION_ID)?;
    let loaded = ConfigSource::File(config_path)
        .load(application::expected_content_scale())
        .context("measuring the terminal font")?;
    loaded.log();
    let config = loaded.config;
    if let SceneShader::Files(files) = &scene.shader {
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
    // A panel scene fills the terminal with text, so its pictures show whether any reads through
    // a panel, under a status line over the first row, and draws both again at each resize, as
    // tmux does, so they show whether the top bar hides that row.
    let script = match scene.panel {
        Some(_) => vec![
            OsString::from(
                "printf '%b%b' \"$0\" \"$1\"; trap 'printf \"%b%b\" \"$0\" \"$1\"' WINCH; \
                 while :; do sleep 0.2; done",
            ),
            OsString::from(panels::dense_text()),
            OsString::from(panels::STATUS_LINE),
        ],
        None => vec![
            OsString::from("printf '%b' \"$0\"; exec sleep 600"),
            OsString::from(TERMINAL_TEXT),
        ],
    };
    let command = ProgramCommand::new(
        OsString::from("/bin/sh"),
        std::iter::once(OsString::from("-c"))
            .chain(script)
            .collect(),
    );
    let (terminal, _events) = backend
        .start_program(&command, &config.ghostty, layout)
        .context("starting the scene's shell")?;
    terminal.set_settings(terminal_settings(&config));
    let terminal = Rc::new(terminal);
    let opened = Rc::new(RefCell::new(None));
    let runtime = backend.runtime_handle();
    let exit = dev_scene::run_registered(&application, {
        let terminal = Rc::clone(&terminal);
        let opened = Rc::clone(&opened);
        move |application, exit| {
            let window = open_scene(application, config, &terminal, scene, (&runtime, exit))?;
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
            "the scene's shell did not stop within {} seconds",
            STOP_DURATION_MAX.as_secs()
        );
    }
    Ok(exit)
}

/// Opens `scene`'s window.
fn open_scene(
    application: &libadwaita::Application,
    config: TerminalConfig,
    terminal: &Rc<TabTerminal>,
    scene: GlassScene,
    (runtime, exit): (&tokio::runtime::Handle, &SceneExit),
) -> anyhow::Result<GlassWindow> {
    if let Some(path) = &scene.stylesheet {
        load_stylesheet(path)?;
    }
    // The picture shows the column and any panel open, not a frame of their motion, however
    // slowly a private display draws; the tab glow scene draws the glow's motion.
    if scene.panel != Some(ScenePanel::TabGlow)
        && let Some(settings) = gtk4::Settings::default()
    {
        settings.set_gtk_enable_animations(false);
    }
    match scene.panel {
        Some(panel) => panels::open_window(
            application,
            (config, terminal),
            (scene, panel),
            runtime.clone(),
            exit.clone(),
        ),
        None => Ok(open_window(
            application,
            config,
            terminal,
            scene,
            exit.clone(),
        )),
    }
}

/// Adds the rules in `path` over the window's stylesheet and the glass tint.
fn load_stylesheet(path: &Path) -> anyhow::Result<()> {
    let rules = std::fs::read_to_string(path)
        .with_context(|| format!("reading the stylesheet `{}`", path.display()))?;
    let display = gdk::Display::default().context("finding the scene's display")?;
    let provider = gtk4::CssProvider::new();
    provider.connect_parsing_error(|_, section, error| {
        eprintln!("the scene's stylesheet at {section}: {error}");
    });
    provider.load_from_string(&rules);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 3,
    );
    Ok(())
}

/// A configuration that runs `shader` at all times, at `shader_fps` when given.
fn write_config(
    directory: &Path,
    shader: &SceneShader,
    shader_fps: Option<ShaderFrameRate>,
) -> anyhow::Result<PathBuf> {
    let mut config = String::from(
        "font-size = 11\nwindow-padding-x = 12\nwindow-padding-y = 10\n\
         background = 14101c\nforeground = ddd8e4\n",
    );
    let shader_paths = match shader {
        SceneShader::Plain => Vec::new(),
        SceneShader::Landscape => {
            let landscape = directory.join("glass-landscape.glsl");
            std::fs::write(&landscape, LANDSCAPE_SHADER).context("writing the scene's shader")?;
            vec![landscape]
        }
        SceneShader::Files(files) => files
            .iter()
            .map(|file| {
                std::path::absolute(file)
                    .with_context(|| format!("locating the shader `{}`", file.display()))
            })
            .collect::<anyhow::Result<_>>()?,
    };
    for path in &shader_paths {
        let _ = writeln!(config, "custom-shader = {}", path.display());
    }
    if !shader_paths.is_empty() {
        config.push_str("custom-shader-animation = always\n");
    }
    if let Some(shader_fps) = shader_fps {
        let _ = writeln!(config, "custom-shader-fps = {shader_fps}");
    }
    let config_path = directory.join("config");
    std::fs::write(&config_path, config).context("writing the scene's configuration")?;
    Ok(config_path)
}

/// The open scene, kept until its picture is taken.
struct GlassWindow {
    _surface: Rc<TerminalSurface<()>>,
    _column: Rc<AgentsColumn>,
    _modal: Option<ResumeModal>,
    _chrome: Option<panels::PanelChrome>,
}

fn open_window(
    application: &libadwaita::Application,
    config: TerminalConfig,
    terminal: &Rc<TabTerminal>,
    scene: GlassScene,
    exit: SceneExit,
) -> GlassWindow {
    let colors = ChromeColors::from_config(&config.ghostty);
    let surface = Rc::new(TerminalSurface::new(config));
    let stage = gtk4::Overlay::builder().child(surface.widget()).build();
    let (width, height) = WINDOW_SIZE_PX;
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(width)
        .default_height(height)
        .child(&stage)
        .build();
    let display = WidgetExt::display(&window);
    style::load(&display, colors);
    style::show_window_background(&window, colors);
    glass_look::load_tint(&display, scene.look);
    dev_glass_light::load(&display, scene.light);
    // The scenes open no menus, so the sidebar's layer stays outside the window.
    let sidebar = AgentsSidebar::new(&OverlayLayer::new(), Rc::new(|_| {}));
    sidebar.show(&scene.view);
    let changes: Rc<RefCell<Weak<AgentsColumn>>> = Rc::default();
    let reflows = Rc::new(Cell::new(0));
    let column = AgentsColumn::new(
        &stage,
        sidebar,
        scene.column_width,
        TERMINAL_WIDTH_MIN_PX,
        column_follower(&surface, terminal, &changes, scene.look, &reflows),
    );
    changes.replace(Rc::downgrade(&column));
    // The confirmation covers the whole stage, the column included, as in the session window.
    let modal = scene.view.resume.as_ref().map(|prompt| {
        let handler: AgentsPanelHandler = Rc::new(|_| {});
        let modal = ResumeModal::new(&handler);
        stage.add_overlay(modal.widget());
        modal.show(Some(prompt));
        modal
    });
    let resized_surface = Rc::downgrade(&surface);
    let resized_terminal = Rc::downgrade(terminal);
    surface.widget().connect_resize(move |_, _| {
        if let (Some(surface), Some(terminal)) =
            (resized_surface.upgrade(), resized_terminal.upgrade())
        {
            relayout(&surface, &terminal);
        }
    });
    surface.show(Some(&ShownTerminal {
        id: (),
        frame: terminal.frame(),
        frame_updates: terminal.frame_updates(),
        input: terminal.input(),
    }));
    window.present();
    column.show(true);
    let drag = scene.drag_log.map(|log| drag::DragScene {
        window: window.clone(),
        stage: stage.clone(),
        width_min: PANEL_WIDTH_MIN_PX.unsigned_abs(),
        terminal_width_min: TERMINAL_WIDTH_MIN_PX,
        reflows,
        surface: Rc::downgrade(&surface),
        column: Rc::downgrade(&column),
        log,
    });
    let output = scene.output;
    let captured = window.clone();
    glib::spawn_future_local(async move {
        glib::timeout_future(SETTLE_DURATION).await;
        let written = async {
            if let Some(drag) = drag {
                drag::run(drag).await?;
            }
            dev_scene::write_picture(&captured, &output).await
        };
        exit.report(written.await);
        captured.close();
    });
    GlassWindow {
        _surface: surface,
        _column: column,
        _modal: modal,
        _chrome: None,
    }
}

/// Follows the column as the session window does: the grid beside it, its glass beneath it;
/// `reflows` counts the grid's moves.
fn column_follower(
    surface: &Rc<TerminalSurface<()>>,
    terminal: &Rc<TabTerminal>,
    column: &Rc<RefCell<Weak<AgentsColumn>>>,
    look: GlassLook,
    reflows: &Rc<Cell<u32>>,
) -> Rc<dyn Fn(ColumnChange)> {
    let surface = Rc::downgrade(surface);
    let terminal = Rc::downgrade(terminal);
    let column = Rc::clone(column);
    let reflows = Rc::clone(reflows);
    Rc::new(move |_| {
        let (Some(surface), Some(terminal), Some(column)) = (
            surface.upgrade(),
            terminal.upgrade(),
            column.borrow().upgrade(),
        ) else {
            return;
        };
        surface.set_glass(column.glass().map(|(covered, strength)| ColumnGlass {
            column: covered,
            look,
            strength,
        }));
        if surface.set_start_column(column.inset()) {
            reflows.set(reflows.get() + 1);
            relayout(&surface, &terminal);
        }
    })
}

fn relayout(surface: &TerminalSurface<()>, terminal: &TabTerminal) {
    if let Some(pixels) = surface.pixels() {
        let scale = session_window::gtk_content_scale(pixels.scale);
        terminal.set_layout(surface.layout(pixels, scale));
    }
}
