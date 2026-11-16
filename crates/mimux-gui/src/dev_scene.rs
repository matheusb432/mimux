//! What the `mimux-gui dev-*` scenes share: an application of their own, an exit code that a
//! failure anywhere in the scene fails, and the picture each writes of its window.

use std::{cell::Cell, path::Path, process::ExitCode, rc::Rc, time::Duration};

use anyhow::Context as _;
use gtk4::{gio, glib, graphene, prelude::*};
use tokio::sync::oneshot;

/// Bounds the wait for a window to paint the frame its picture shows.
const PAINT_WAIT_MAX: Duration = Duration::from_secs(5);

/// Whether a scene failed. Any part of the scene can fail it, and the scene still runs to its
/// end, so one run reports every failure.
#[derive(Clone, Default)]
pub(crate) struct SceneExit {
    failed: Rc<Cell<bool>>,
}

impl SceneExit {
    /// Reports `error` and fails the scene.
    pub(crate) fn fail(&self, error: impl std::fmt::Display) {
        eprintln!("{error:#}");
        self.failed.set(true);
    }

    /// Reports `result`'s error and fails the scene, if it has one.
    pub(crate) fn report(&self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            self.fail(error);
        }
    }

    fn code(&self) -> ExitCode {
        if self.failed.get() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

/// Registers a development window's application under `application_id` in the dark style, as
/// its own instance, which neither reaches nor answers another one on the session bus.
pub(crate) fn register(application_id: &str) -> anyhow::Result<libadwaita::Application> {
    glib::set_prgname(Some(application_id));
    let application = libadwaita::Application::builder()
        .application_id(application_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    application
        .register(gio::Cancellable::NONE)
        .context("registering the window's application")?;
    libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
    Ok(application)
}

/// Runs a scene under `application_id`, as [`run_registered`] does.
pub(crate) fn run(
    application_id: &str,
    open: impl FnOnce(&libadwaita::Application, &SceneExit) -> anyhow::Result<()> + 'static,
) -> anyhow::Result<ExitCode> {
    Ok(run_registered(&register(application_id)?, open))
}

/// Runs `application`, which [`register`] made, until its windows close, opening the scene with
/// `open` once it activates, and returns how the scene ended. The scene fails and quits when
/// `open` does.
pub(crate) fn run_registered(
    application: &libadwaita::Application,
    open: impl FnOnce(&libadwaita::Application, &SceneExit) -> anyhow::Result<()> + 'static,
) -> ExitCode {
    let exit = SceneExit::default();
    let pending = Cell::new(Some(open));
    let opened = exit.clone();
    application.connect_activate(move |application| {
        if let Some(open) = pending.take()
            && let Err(error) = open(application, &opened)
        {
            opened.fail(error);
            application.quit();
        }
    });
    application.run_with_args::<&str>(&[]);
    exit.code()
}

/// Writes `window` into a PNG file at `output` right after its next frame painted, at the
/// display's scale. A window keeps what it drew only until a widget in it asks to draw again, as
/// a terminal animating its shader does on every frame and a sliding tab or a moving column does
/// while it moves, so a picture taken between that ask and the next paint finds nothing to
/// render; waiting for the paint costs a frame and leaves no scene to that timing. A window that
/// paints no frame within [`PAINT_WAIT_MAX`] is written as it stands.
pub(crate) async fn write_picture(
    window: &gtk4::ApplicationWindow,
    output: &Path,
) -> anyhow::Result<()> {
    let Some(clock) = window.frame_clock() else {
        return write_drawn(window, output);
    };
    let (sender, written) = oneshot::channel();
    let sender = Cell::new(Some(sender));
    let painted_window = window.downgrade();
    let painted_output = output.to_path_buf();
    // Writes within the paint, before anything can ask to draw again.
    let painted = clock.connect_after_paint(move |_| {
        if let (Some(sender), Some(window)) = (sender.take(), painted_window.upgrade()) {
            // The receiver is gone only once the caller stopped waiting.
            let _ = sender.send(write_drawn(&window, &painted_output));
        }
    });
    window.queue_draw();
    let written = glib::future_with_timeout(PAINT_WAIT_MAX, written).await;
    clock.disconnect(painted);
    match written {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => write_drawn(window, output),
    }
}

/// Renders `window` at its display scale into a PNG file at `output`, from what it last drew.
fn write_drawn(window: &gtk4::ApplicationWindow, output: &Path) -> anyhow::Result<()> {
    let paintable = gtk4::WidgetPaintable::new(Some(window));
    let (width, height) = (f64::from(window.width()), f64::from(window.height()));
    let snapshot = gtk4::Snapshot::new();
    let scale = window.surface().map_or_else(
        || f64::from(window.scale_factor()),
        |surface| surface.scale(),
    );
    #[expect(clippy::cast_possible_truncation, reason = "surface scales are small")]
    snapshot.scale(scale as f32, scale as f32);
    paintable.snapshot(&snapshot, width, height);
    let node = snapshot.to_node().context("the window drew nothing")?;
    let renderer = window.renderer().context("the window has no renderer")?;
    // Whole pixels at the surface's scale, rounded as GDK sizes the surface's buffer.
    #[expect(clippy::cast_possible_truncation, reason = "window sizes fit in f32")]
    let viewport = graphene::Rect::new(
        0.0,
        0.0,
        (width * scale).round() as f32,
        (height * scale).round() as f32,
    );
    renderer
        .render_texture(&node, Some(&viewport))
        .save_to_png(output)
        .with_context(|| format!("writing {}", output.display()))
}
