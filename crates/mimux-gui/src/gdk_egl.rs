//! GDK's own EGL display, which GTK draws windows on, so a context made on it draws on the GPU
//! GTK uses.

use gtk4::{gdk, prelude::*};
use mimux_gui::headless_gl::{self, DrmNode};

/// GDK's EGL display for `display`; `None` when GDK draws with GLX or without OpenGL.
pub(crate) fn egl_display(display: &gdk::Display) -> Option<khronos_egl::Display> {
    display.prepare_gl().ok()?;
    if let Some(wayland) = display.downcast_ref::<gdk4_wayland::WaylandDisplay>() {
        return wayland.egl_display();
    }
    display
        .downcast_ref::<gdk4_x11::X11Display>()?
        .egl_display()
}

/// The DRM device file of the GPU GDK draws the default display's windows on; `None` without
/// a display, GDK's EGL display, or a driver that names its device.
pub(crate) fn default_drm_node() -> Option<DrmNode> {
    let display = egl_display(&gdk::Display::default()?)?;
    let egl = headless_gl::load_egl().ok()?;
    headless_gl::display_drm_node(&egl, display)
}
