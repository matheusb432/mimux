//! `mimux-gui dev-terminal`: a development window that runs a program on a local pseudo-terminal
//! and draws it through the session window's [`TerminalSurface`], font, cells, and engine thread,
//! without a server and configured only by the given Ghostty configuration file.
//!
//! The terminal oracle's benchmarks launch it beside Ghostty, so it is a hidden subcommand of the
//! installed executable rather than a separate one: a benchmark measures the binary users run.
//! The window has no decorations and opens sized to the requested grid. It takes keyboard,
//! pointer, and clipboard input and keybindings as session windows do, without tabs or a palette,
//! reloads its configuration file when it changes, and ignores bells. It closes when the
//! program exits, and closing it, as `SIGTERM`, `SIGINT`, and `SIGHUP` also do, hangs the
//! program's session up and waits a bounded time for it to stop.

use std::{
    cell::RefCell,
    path::PathBuf,
    process::ExitCode,
    rc::{Rc, Weak},
    time::Duration,
};

use anyhow::{Context as _, ensure};
use gtk4::{glib, prelude::*};
use mimux_gui::{
    keybindings::WindowAction,
    tab_terminal::{
        ProgramCommand, TabTerminal, TabTerminalEnd, TabTerminalEvent, TabTerminalEvents,
        UserInputSender,
    },
    window_shell::TabStep,
};
use mimux_models::ghostty::config::ShaderFrameRate;
use mimux_terminal_engine::{GridSize, SurfaceLayout};
use tokio::signal::unix::{SignalKind, signal};

use crate::{
    application,
    backend::{Backend, terminal_settings},
    config_reload::{ConfigReload, ConfigWatch},
    dev_pacing::{self, PacingCheckDuration, PacingVerdict},
    dev_scene,
    invocation::DevTerminalArguments,
    session_window,
    shader_workshop::ShaderWorkshop,
    style::{self, ChromeColors},
    surface_layout::{FramebufferScale, SurfacePixels},
    terminal_clipboard,
    terminal_config::{ConfigSource, EarlierLoads, TerminalConfig, TerminalConfigLoad},
    terminal_input::{BindingWindow, perform_toplevel_action},
    terminal_surface::{ShownTerminal, TerminalSurface},
    window_view::WINDOW_TITLE,
};

/// Every development window is its own application instance under this id.
const APPLICATION_ID: &str = "io.github.mimux.Gui.DevTerminal";
/// Bounds the wait for the program's session to stop after the window closed.
const STOP_DURATION_MAX: Duration = Duration::from_secs(3);
const SPINNER_SIZE_PX: i32 = 32;

/// The open window, the surface that draws the program's terminal, and its configuration's
/// watch.
struct DevWindow {
    window: gtk4::ApplicationWindow,
    surface: Rc<TerminalSurface<()>>,
    _reload: Rc<ConfigReload>,
}

impl DevWindow {
    fn check_pacing(
        &self,
        rate: ShaderFrameRate,
        duration: PacingCheckDuration,
        verdict: &PacingVerdict,
    ) {
        dev_pacing::check(&self.window, self.surface.widget(), rate, duration, verdict);
    }
}

pub(crate) fn run(arguments: DevTerminalArguments) -> anyhow::Result<ExitCode> {
    let DevTerminalArguments {
        config,
        columns,
        rows,
        pacing_check_seconds,
        pacing_spinner,
        command,
    } = arguments;
    let pacing_check = pacing_check_seconds.map(PacingCheckDuration::new);
    let pacing_verdict = PacingVerdict::default();
    let mut words = command.into_iter();
    let program = words
        .next()
        .context("dev-terminal needs a program to run")?;
    let command = ProgramCommand::new(program, words.collect());
    ensure!(
        config.is_file(),
        "the configuration file `{}` does not exist",
        config.display()
    );

    let application = dev_scene::register(APPLICATION_ID)?;
    let source = ConfigSource::File(config);
    let loaded = source
        .load(application::expected_content_scale())
        .context("measuring the terminal font")?;
    loaded.log();
    let config_files = loaded.watched_files();
    let config_earlier = loaded.earlier();
    let config = loaded.config;
    let metrics = config.initial_metrics();
    let layout = SurfaceLayout {
        grid: GridSize::new(columns, rows),
        cell: metrics.cell,
        padding: metrics.padding,
    };
    let backend = Backend::new()?;
    let (terminal, events) = backend
        .start_program(&command, &config.ghostty, layout)
        .with_context(|| format!("starting `{command}`"))?;
    terminal.set_settings(terminal_settings(&config));
    let terminal = Rc::new(terminal);
    let events = RefCell::new(Some(events));
    let size = window_size(layout, application::expected_scale());

    let shader_rate = config.ghostty.custom_shader_fps;
    let pending = RefCell::new(Some((config, source, config_files, config_earlier)));
    let window = Rc::new(RefCell::new(None));
    application.connect_activate(glib::clone!(
        #[strong]
        terminal,
        #[strong]
        window,
        #[strong]
        pacing_verdict,
        move |application| {
            if let (Some((config, source, files, earlier)), Some(events)) =
                (pending.take(), events.take())
            {
                let open = open_window(
                    application,
                    config,
                    (source, &files, earlier),
                    &terminal,
                    events,
                    (size, pacing_spinner),
                );
                if let Some(duration) = pacing_check {
                    open.check_pacing(shader_rate, duration, &pacing_verdict);
                }
                window.replace(Some(open));
            }
        }
    ));
    close_on_signals(&backend, &application, &window);

    let exit_code = application.run_with_args(&[APPLICATION_ID]);
    window.take();
    terminal.close();
    let end = backend
        .block_on(async { tokio::time::timeout(STOP_DURATION_MAX, terminal.finished()).await });
    backend.shut_down();
    Ok(match end {
        Err(_) => {
            eprintln!(
                "the program's session did not stop within {} seconds",
                STOP_DURATION_MAX.as_secs()
            );
            ExitCode::FAILURE
        }
        Ok(TabTerminalEnd::TerminalFailed(error)) => {
            eprintln!("the terminal failed: {error}");
            ExitCode::FAILURE
        }
        Ok(_) if pacing_check.is_some() && pacing_verdict.get() != Some(true) => ExitCode::FAILURE,
        Ok(_) if exit_code == glib::ExitCode::SUCCESS => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
    })
}

/// Closes the window, or quits before it opens, on the first `SIGTERM`, `SIGINT`, or `SIGHUP`.
fn close_on_signals(
    backend: &Backend,
    application: &libadwaita::Application,
    window: &Rc<RefCell<Option<DevWindow>>>,
) {
    let (closing, closing_signal) = tokio::sync::oneshot::channel();
    backend.spawn(async move {
        match wait_for_closing_signal().await {
            Ok(name) => {
                let _ = closing.send(name);
            }
            Err(error) => eprintln!("closing signals do not reach the window: {error}"),
        }
    });
    glib::spawn_future_local(glib::clone!(
        #[weak]
        application,
        #[strong]
        window,
        async move {
            let Ok(name) = closing_signal.await else {
                return;
            };
            eprintln!("closing the window on {name}");
            let open = window.borrow().as_ref().map(|open| open.window.clone());
            match open {
                Some(window) => window.close(),
                None => application.quit(),
            }
        }
    ));
}

/// Opens the window around `terminal`, with a spinner turning over its corner when `spinner`,
/// answers its clipboard requests, reloads the configuration from `source` when one of `files`
/// changes, and closes the window once the terminal ends.
fn open_window(
    application: &libadwaita::Application,
    config: TerminalConfig,
    (source, files, earlier): (ConfigSource, &[PathBuf], EarlierLoads),
    terminal: &Rc<TabTerminal>,
    events: TabTerminalEvents,
    ((width, height), spinner): ((i32, i32), bool),
) -> DevWindow {
    let colors = ChromeColors::from_config(&config.ghostty);
    let surface = Rc::new(TerminalSurface::new(config));
    // libadwaita windows always draw client-side decorations, whose frame would shrink the
    // surface, so the undecorated window is a plain GTK one.
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .title(WINDOW_TITLE)
        .decorated(false)
        .default_width(width)
        .default_height(height)
        .child(&window_content(&surface, spinner))
        .build();
    let provider = style::load(&WidgetExt::display(&window), colors);
    style::show_window_background(&window, colors);
    let bindings = Rc::new(DevBindings {
        window: window.downgrade(),
        surface: Rc::downgrade(&surface),
        terminal: Rc::downgrade(terminal),
        reload: RefCell::new(Weak::new()),
    });
    surface.set_shader_workshop(Rc::new(ShaderWorkshop::new(&source)));
    let reload = ConfigReload::new(
        ConfigWatch {
            source,
            files: files.to_vec(),
            earlier,
        },
        reload_handler(Rc::downgrade(&bindings), provider),
    );
    bindings.reload.replace(Rc::downgrade(&reload));
    surface.set_binding_window(bindings);
    let weak_surface = Rc::downgrade(&surface);
    let weak_terminal = Rc::downgrade(terminal);
    surface.widget().connect_resize(move |_, pixels| {
        follow_resize(&weak_surface, &weak_terminal, pixels);
    });
    let weak_surface = Rc::downgrade(&surface);
    window.connect_is_active_notify(move |_| {
        if let Some(surface) = weak_surface.upgrade() {
            surface.update_focus();
        }
    });
    if surface.show(Some(&ShownTerminal {
        id: (),
        frame: terminal.frame(),
        frame_updates: terminal.frame_updates(),
        input: terminal.input(),
    })) {
        surface.widget().grab_focus();
    }
    answer_clipboard_requests(&window, terminal, events);
    let finished = terminal.finished();
    glib::spawn_future_local(glib::clone!(
        #[weak]
        window,
        async move {
            let end = finished.await;
            eprintln!("the terminal ended: {end:?}");
            window.close();
        }
    ));
    window.present();
    DevWindow {
        window,
        surface,
        _reload: reload,
    }
}

/// The window's content: the surface's canvas, under a turning spinner when `spinner`, whose
/// animation keeps the window's frame clock painting every refresh.
fn window_content(surface: &TerminalSurface<()>, spinner: bool) -> gtk4::Widget {
    if !spinner {
        return surface.widget().clone().upcast();
    }
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    let overlay = gtk4::Overlay::builder().child(surface.widget()).build();
    overlay.add_overlay(
        &gtk4::Spinner::builder()
            .spinning(true)
            .width_request(SPINNER_SIZE_PX)
            .height_request(SPINNER_SIZE_PX)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::End)
            .can_target(false)
            .build(),
    );
    overlay.upcast()
}

/// Applies each reloaded configuration while the window lives.
fn reload_handler(
    bindings: Weak<DevBindings>,
    provider: style::Stylesheet,
) -> impl Fn(TerminalConfigLoad) + 'static {
    move |load| {
        if let Some(bindings) = bindings.upgrade() {
            bindings.apply_config(&provider, load);
        }
    }
}

/// The development window's side of its keybindings, which has no tabs or palette.
struct DevBindings {
    window: glib::WeakRef<gtk4::ApplicationWindow>,
    surface: Weak<TerminalSurface<()>>,
    terminal: Weak<TabTerminal>,
    reload: RefCell<Weak<ConfigReload>>,
}

impl DevBindings {
    fn apply_config(&self, provider: &style::Stylesheet, load: TerminalConfigLoad) {
        let (Some(window), Some(surface), Some(terminal)) = (
            self.window.upgrade(),
            self.surface.upgrade(),
            self.terminal.upgrade(),
        ) else {
            return;
        };
        let config = load.config;
        let colors = ChromeColors::from_config(&config.ghostty);
        style::set_colors(provider, colors);
        style::show_window_background(&window, colors);
        terminal.set_settings(terminal_settings(&config));
        surface.apply_config(config);
        relayout(&surface, &terminal);
    }
}

impl BindingWindow for DevBindings {
    fn perform(&self, action: WindowAction) -> bool {
        match action {
            WindowAction::ReloadConfig => {
                let reload = self.reload.borrow().upgrade();
                reload.inspect(ConfigReload::reload).is_some()
            }
            WindowAction::FontSize(change) => {
                let (Some(surface), Some(terminal)) =
                    (self.surface.upgrade(), self.terminal.upgrade())
                else {
                    return false;
                };
                let changed = surface.change_font_size(change);
                relayout(&surface, &terminal);
                changed
            }
            WindowAction::ToggleFullscreen
            | WindowAction::ToggleMaximize
            | WindowAction::CloseWindow => self
                .window
                .upgrade()
                .is_some_and(|window| perform_toplevel_action(&window, action)),
            WindowAction::OpenPalette
            | WindowAction::ToggleAgentsPanel
            | WindowAction::ToggleBranchesPanel
            | WindowAction::TogglePin
            | WindowAction::ToggleTaskPicker
            | WindowAction::OpenSettings
            | WindowAction::TogglePalette
            | WindowAction::CloseTab(_)
            | WindowAction::PreviousTab
            | WindowAction::NextTab
            | WindowAction::LastTab
            | WindowAction::GotoTab(_)
            | WindowAction::MoveTab(_)
            | WindowAction::Paste(_) => false,
        }
    }

    /// The development terminal has one tab.
    fn swipe_tab(&self, _step: TabStep) {}

    fn terminals(&self) -> Vec<UserInputSender> {
        self.terminal
            .upgrade()
            .map_or_default(|terminal| vec![terminal.input()])
    }
}

/// Lays the terminal out again after its font or padding changed.
fn relayout(surface: &TerminalSurface<()>, terminal: &TabTerminal) {
    if let Some(pixels) = surface.pixels() {
        let scale = session_window::gtk_content_scale(pixels.scale);
        terminal.set_layout(surface.layout(pixels, scale));
    }
}

fn answer_clipboard_requests(
    window: &gtk4::ApplicationWindow,
    terminal: &TabTerminal,
    mut events: TabTerminalEvents,
) {
    let input = terminal.input();
    glib::spawn_future_local(glib::clone!(
        #[weak]
        window,
        async move {
            while let Some(event) = events.next().await {
                if let TabTerminalEvent::Clipboard(request) = event {
                    terminal_clipboard::handle(&window, input.clone(), request);
                }
            }
        }
    ));
}

/// Lays the terminal out for the surface's new size, as the session window does for its shown
/// tab.
fn follow_resize(
    surface: &Weak<TerminalSurface<()>>,
    terminal: &Weak<TabTerminal>,
    pixels: SurfacePixels,
) {
    let (Some(surface), Some(terminal)) = (surface.upgrade(), terminal.upgrade()) else {
        return;
    };
    let scale = session_window::gtk_content_scale(pixels.scale);
    terminal.set_layout(surface.layout(pixels, scale));
}

/// Resolves with the name of the first of `SIGTERM`, `SIGINT`, or `SIGHUP` to arrive.
async fn wait_for_closing_signal() -> std::io::Result<&'static str> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(tokio::select! {
        _ = terminate.recv() => "SIGTERM",
        _ = interrupt.recv() => "SIGINT",
        _ = hangup.recv() => "SIGHUP",
    })
}

/// The window's size in logical pixels at `scale`: `layout`'s grid inside its padding.
pub(crate) fn window_size(layout: SurfaceLayout, scale: FramebufferScale) -> (i32, i32) {
    let physical = |cells: u16, cell: u32, padding: u32| {
        u32::from(cells)
            .saturating_mul(cell)
            .saturating_add(padding)
    };
    let logical = |pixels: u32| i32::try_from(scale.logical_ceil(pixels)).unwrap_or(i32::MAX);
    let padding = layout.padding;
    (
        logical(physical(
            layout.grid.columns(),
            layout.cell.width(),
            padding.left.saturating_add(padding.right),
        )),
        logical(physical(
            layout.grid.rows(),
            layout.cell.height(),
            padding.top.saturating_add(padding.bottom),
        )),
    )
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU16, NonZeroU32};

    use mimux_terminal_engine::{CellPixelSize, Padding};

    use super::*;

    #[test]
    fn the_window_fits_the_grid_inside_its_padding_in_logical_pixels() {
        let layout = SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(80).unwrap(), NonZeroU16::new(24).unwrap()),
            cell: CellPixelSize::new(NonZeroU32::new(8).unwrap(), NonZeroU32::new(17).unwrap()),
            padding: Padding {
                top: 4,
                right: 4,
                bottom: 3,
                left: 4,
            },
        };
        assert_eq!(window_size(layout, FramebufferScale::UNSCALED), (648, 415));
        assert_eq!(
            window_size(layout, FramebufferScale::from_surface_scale(1.5).unwrap()),
            (432, 277)
        );
        assert_eq!(
            window_size(layout, FramebufferScale::from_surface_scale(2.0).unwrap()),
            (324, 208)
        );
    }
}
