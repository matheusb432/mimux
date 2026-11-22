//! The render thread's OpenGL context: desktop OpenGL 4.3 core on GDK's own EGL display, so it
//! draws on the GPU GTK draws with, or on Mesa's surfaceless display when GDK has no EGL display,
//! as when it draws with GLX. It shares no objects with GDK's contexts. A helper thread creates it
//! once the main thread hands over the display, while the render thread opens the font; the render
//! thread then makes it current, without a surface, and keeps it current until it destroys it.

use std::{
    rc::Rc,
    sync::mpsc,
    thread::{self, JoinHandle},
};

use mimux_gui::headless_gl::{self, Egl, HeadlessGlError, SurfacelessContext};

use crate::frame_probe::drm_clients::DisplayScan;

/// GDK's EGL display, which the main thread looks up and the render thread draws on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkEglDisplay(khronos_egl::Display);

// SAFETY: an EGL display is a process-wide handle that EGL takes on any thread.
unsafe impl Send for GdkEglDisplay {}

impl GdkEglDisplay {
    pub(crate) const fn new(display: khronos_egl::Display) -> Self {
        Self(display)
    }
}

/// Why the render thread has no context.
#[derive(Debug, thiserror::Error)]
pub(super) enum ContextStartError {
    /// The main thread let go of the render thread before handing it a display, as when it stops
    /// the thread.
    #[error("the main thread handed the render thread no display")]
    NoDisplay,
    #[error("the thread creating the OpenGL context did not start: {0}")]
    HelperUnavailable(std::io::Error),
    #[error("the thread creating the OpenGL context panicked")]
    HelperPanicked,
    #[error(transparent)]
    Unavailable(#[from] HeadlessGlError),
}

/// The render thread's context, which a helper thread creates.
pub(super) struct ContextCreation(
    Result<JoinHandle<Result<CreatedContext, ContextStartError>>, std::io::Error>,
);

impl ContextCreation {
    /// Starts a helper thread that creates the context on the display `displays` hands over:
    /// GDK's EGL display, or none for Mesa's surfaceless one.
    pub(super) fn start(displays: mpsc::Receiver<Option<GdkEglDisplay>>) -> Self {
        Self(
            thread::Builder::new()
                .name("mimux-gui-context".to_owned())
                .spawn(move || {
                    let display = displays.recv().map_err(|_| ContextStartError::NoDisplay)?;
                    Ok(CreatedContext::new(display)?)
                }),
        )
    }

    /// Waits for the helper thread and makes its context current on this thread.
    pub(super) fn finish(self) -> Result<CanvasContext, ContextStartError> {
        let helper = self.0.map_err(ContextStartError::HelperUnavailable)?;
        let created = helper
            .join()
            .map_err(|_| ContextStartError::HelperPanicked)??;
        Ok(created.make_current()?)
    }
}

/// A context current on no thread.
struct CreatedContext {
    egl: Egl,
    context: SurfacelessContext,
}

// SAFETY: EGL takes its display and a context on any thread, and a context current on no thread
// may be made current on another; the loaded library's entry points are process-wide.
unsafe impl Send for CreatedContext {}

impl CreatedContext {
    /// Creates the context on `display`, or on Mesa's surfaceless display without one.
    fn new(display: Option<GdkEglDisplay>) -> Result<Self, HeadlessGlError> {
        let scan = DisplayScan::before_display();
        let egl = headless_gl::load_egl()?;
        let egl_display = match display {
            Some(GdkEglDisplay(display)) => display,
            None => headless_gl::surfaceless_display(&egl)?,
        };
        let context = SurfacelessContext::new(&egl, egl_display)?;
        if let Some(scan) = scan {
            scan.after_display();
        }
        Ok(Self { egl, context })
    }

    /// Makes the context current on this thread.
    fn make_current(self) -> Result<CanvasContext, HeadlessGlError> {
        if let Err(error) = self.context.make_current(&self.egl) {
            self.context.destroy(&self.egl);
            return Err(error);
        }
        Ok(CanvasContext {
            egl: Rc::new(self.egl),
            context: self.context,
        })
    }
}

/// The context, current on the render thread.
pub(super) struct CanvasContext {
    egl: Rc<Egl>,
    context: SurfacelessContext,
}

impl CanvasContext {
    pub(super) const fn egl(&self) -> &Rc<Egl> {
        &self.egl
    }

    pub(super) const fn display(&self) -> khronos_egl::Display {
        self.context.display()
    }

    pub(super) const fn context(&self) -> khronos_egl::Context {
        self.context.context()
    }

    /// Releases the context from this thread, destroys it, and leaves the display to GDK.
    pub(super) fn destroy(self) {
        self.context.destroy(&self.egl);
    }
}
