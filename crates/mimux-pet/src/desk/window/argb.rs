//! Override-redirect depth-32 windows, whose transparent pixels show what lies beneath them when
//! a compositor runs: Clawd, the usage line, the menu, and the bounds picker.

use anyhow::Context;
use x11rb::{
    connection::Connection as _,
    protocol::xproto::{
        AtomEnum, Colormap, ColormapAlloc, ConnectionExt as _, CreateWindowAux, EventMask,
        PropMode, Screen, VisualClass, Visualid, Window, WindowClass,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::super::place::WindowPosition;
use crate::FrameSize;

/// The `WM_CLASS` class every desk window shares, which the `XWayland` grab rules name.
const WINDOW_CLASS: &str = "ClawdDesk";

/// The root window and depth-32 visual of one connection's screen.
#[derive(Clone, Copy, Debug)]
pub(super) struct ArgbScreen {
    pub(super) root: Window,
    visual: Visualid,
}

impl ArgbScreen {
    pub(super) fn new(conn: &RustConnection, screen_num: usize) -> anyhow::Result<Self> {
        let screen = super::screen_of(conn, screen_num)?;
        let visual = argb_visual(screen).context(
            "no depth-32 TrueColor visual; the desk pet needs a compositing server for transparency",
        )?;
        Ok(Self {
            root: screen.root,
            visual,
        })
    }
}

pub(super) struct ArgbWindowRequest<'a> {
    pub(super) position: WindowPosition,
    pub(super) size: FrameSize,
    pub(super) event_mask: EventMask,
    pub(super) title: &'a str,
    /// The `WM_CLASS` instance name.
    pub(super) instance: &'a str,
}

/// A created window and the colormap it needs; both stay until destroyed and freed.
pub(super) struct ArgbWindow {
    pub(super) window: Window,
    pub(super) colormap: Colormap,
}

/// Creates an unmapped, transparent window.
pub(super) fn create_argb_window(
    conn: &RustConnection,
    screen: ArgbScreen,
    request: &ArgbWindowRequest<'_>,
) -> anyhow::Result<ArgbWindow> {
    let x =
        i16::try_from(request.position.x).context("window x is outside the X coordinate range")?;
    let y =
        i16::try_from(request.position.y).context("window y is outside the X coordinate range")?;
    // A depth-32 child of a depth-24 root needs a border pixel and a matching colormap.
    let colormap = conn.generate_id()?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, screen.root, screen.visual)?
        .check()
        .context("could not create the depth-32 colormap")?;
    let window = conn.generate_id()?;
    let created = conn
        .create_window(
            32,
            window,
            screen.root,
            x,
            y,
            request.size.width_px,
            request.size.height_px,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.visual,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(0)
                .border_pixel(0)
                .colormap(colormap)
                .event_mask(request.event_mask),
        )
        .map_err(anyhow::Error::from)
        .and_then(|cookie| {
            cookie
                .check()
                .context("could not create the depth-32 window")
        });
    if let Err(error) = created {
        let _ = conn.free_colormap(colormap);
        return Err(error);
    }
    conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        format!("{}\0{WINDOW_CLASS}\0", request.instance).as_bytes(),
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        request.title.as_bytes(),
    )?;
    Ok(ArgbWindow { window, colormap })
}

fn argb_visual(screen: &Screen) -> Option<Visualid> {
    screen
        .allowed_depths
        .iter()
        .filter(|depth| depth.depth == 32)
        .flat_map(|depth| depth.visuals.iter())
        .find(|visual| visual.class == VisualClass::TRUE_COLOR)
        .map(|visual| visual.visual_id)
}
