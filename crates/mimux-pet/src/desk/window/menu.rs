//! The right-click menu: a block of Clawd's material holding a status strip of the sessions and
//! usage above its grouped rows. `model` decides what it says, where everything sits, and how the
//! pointer and keys move between rows, and `paint` draws them; the `Menu` window here shows them,
//! holds the grabs, and hands the focus back when it closes.

mod model;
mod paint;

use anyhow::Context;
use model::{MenuKey, MenuLayout, MenuState, layout_menu, menu_position};
pub(super) use model::{MenuMetrics, MenuOutcome};
use x11rb::{
    CURRENT_TIME,
    connection::{Connection, RequestConnection as _},
    errors::ReplyError,
    protocol::{
        Event,
        xproto::{
            Colormap, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, EventMask,
            FocusOutEvent, Gcontext, InputFocus, Keycode, NotifyDetail, NotifyMode, Rectangle,
            Window,
        },
    },
    rust_connection::RustConnection,
};

use super::{
    BUTTON_LEFT,
    argb::{ArgbScreen, ArgbWindow, ArgbWindowRequest, create_argb_window},
    grab::{grab_input, pressed_keysym, release_input},
    raster::{premultiplied_bgra, put_bands},
};
use crate::{
    FrameSize,
    canvas::Canvas,
    desk::{
        chrome::{ChromeMetrics, typeface::Typesetter},
        menu::{MenuSettings, MenuStatus},
        place::{ScreenRect, WindowPosition},
        scale::PixelRepeat,
    },
};

/// Far outside any monitor arrangement, where a dismissed menu waits for its button release.
const DISMISSED_X_PX: i32 = -30_000;
const DISMISSED_Y_PX: i32 = -30_000;

/// Whether the menu lost the focus to another window, rather than to its own grabs.
fn is_focus_lost(menu: Window, focus: &FocusOutEvent) -> bool {
    focus.event == menu
        && matches!(focus.mode, NotifyMode::NORMAL | NotifyMode::WHILE_GRABBED)
        && !matches!(
            focus.detail,
            NotifyDetail::INFERIOR | NotifyDetail::POINTER | NotifyDetail::POINTER_ROOT
        )
}

/// The focus the menu took when it opened.
#[derive(Clone, Copy, Debug)]
struct FocusBefore {
    window: Window,
    revert_to: InputFocus,
}

pub(super) struct Menu {
    window: Window,
    colormap: Colormap,
    graphics: Gcontext,
    position: WindowPosition,
    max_request_bytes: usize,
    state: MenuState,
    layout: MenuLayout,
    metrics: MenuMetrics,
    typesetter: Typesetter,
    canvas: Canvas,
    pixels: Vec<u8>,
    /// The row the left button went down on, which its release must match to act.
    pressed: Option<usize>,
    /// The button whose press outside dismissed the menu; its release is swallowed so it never
    /// reaches the window under the pointer.
    dismissing_button: Option<u8>,
    focus_before: Option<FocusBefore>,
}

impl Menu {
    pub(super) fn open(
        conn: &RustConnection,
        screen: ArgbScreen,
        monitor: ScreenRect,
        pointer: (i32, i32),
        settings: MenuSettings,
        status: &MenuStatus,
    ) -> anyhow::Result<Self> {
        let chrome = ChromeMetrics::at(settings.scale);
        let typesetter = Typesetter::new(chrome.text_size_px);
        let metrics = MenuMetrics::new(chrome, &typesetter);
        let groups = settings.groups(&status.waiting);
        let layout = layout_menu(status, &groups, &metrics, &typesetter);
        let size = FrameSize {
            width_px: u16::try_from(layout.width_px)?,
            height_px: u16::try_from(layout.height_px)?,
        };
        let position = menu_position(pointer, monitor, (size.width_px, size.height_px));
        let ArgbWindow { window, colormap } = create_argb_window(
            conn,
            screen,
            &ArgbWindowRequest {
                position,
                size,
                event_mask: EventMask::EXPOSURE
                    | EventMask::POINTER_MOTION
                    | EventMask::FOCUS_CHANGE,
                title: "Clawd actions",
                instance: "clawd-menu",
            },
        )?;
        let graphics = conn.generate_id()?;
        conn.create_gc(graphics, window, &CreateGCAux::new().graphics_exposures(0))?;
        let mut menu = Self {
            window,
            colormap,
            graphics,
            position,
            max_request_bytes: conn.maximum_request_bytes(),
            state: MenuState::new(&groups),
            canvas: Canvas::new(layout.width_px, layout.height_px),
            layout,
            metrics,
            typesetter,
            pixels: Vec::new(),
            pressed: None,
            dismissing_button: None,
            focus_before: None,
        };
        if let Err(error) = menu.show(conn) {
            menu.close(conn)?;
            return Err(error);
        }
        Ok(menu)
    }

    pub(super) fn window(&self) -> Window {
        self.window
    }

    fn show(&mut self, conn: &RustConnection) -> anyhow::Result<()> {
        conn.map_window(self.window)?;
        let focus = conn.get_input_focus()?.reply()?;
        self.focus_before = Some(FocusBefore {
            window: focus.focus,
            revert_to: focus.revert_to,
        });
        // Under XWayland a pointer grab never sees clicks on Wayland windows, but focusing one
        // moves the X focus away from the menu, so holding the focus lets those clicks close it.
        conn.set_input_focus(InputFocus::PARENT, self.window, CURRENT_TIME)?;
        grab_input(conn, self.window).context("could not grab the input for the menu")?;
        self.draw(conn)
    }

    pub(super) fn close(self, conn: &RustConnection) -> anyhow::Result<()> {
        if let Some(focus_before) = self.focus_before {
            return_focus(conn, self.window, focus_before)?;
        }
        release_input(conn)?;
        conn.destroy_window(self.window)?;
        conn.free_gc(self.graphics)?;
        conn.free_colormap(self.colormap)?;
        conn.flush()?;
        Ok(())
    }

    pub(super) fn handle(
        &mut self,
        conn: &RustConnection,
        event: &Event,
    ) -> anyhow::Result<MenuOutcome> {
        // Ahead of a dismissal: a compositor that broke the grab may never send its release.
        if let Event::FocusOut(focus) = event
            && is_focus_lost(self.window, focus)
        {
            return Ok(MenuOutcome::Close(None));
        }
        if let Some(button) = self.dismissing_button {
            return Ok(match event {
                Event::ButtonRelease(release) if release.detail == button => {
                    MenuOutcome::Close(None)
                }
                _ => MenuOutcome::Open,
            });
        }
        match event {
            Event::Expose(expose) if expose.count == 0 => self.upload(conn)?,
            Event::MotionNotify(motion) => {
                if let Some(row) = self.row_at(motion.root_x, motion.root_y)
                    && self.state.hover(row)
                {
                    self.draw(conn)?;
                }
            }
            Event::ButtonPress(press) => {
                if !self.contains(press.root_x, press.root_y) {
                    self.dismiss(conn, press.detail)?;
                    return Ok(MenuOutcome::Open);
                }
                self.pressed = (press.detail == BUTTON_LEFT)
                    .then(|| self.row_at(press.root_x, press.root_y))
                    .flatten();
            }
            Event::ButtonRelease(release) if release.detail == BUTTON_LEFT => {
                if let Some(row) = self.row_at(release.root_x, release.root_y)
                    && self.pressed.take() == Some(row)
                {
                    let outcome = self.state.activate(row);
                    return self.finish_input(conn, outcome);
                }
            }
            Event::KeyPress(press) => return self.handle_key(conn, press.detail),
            _ => {}
        }
        Ok(MenuOutcome::Open)
    }

    fn handle_key(
        &mut self,
        conn: &RustConnection,
        keycode: Keycode,
    ) -> anyhow::Result<MenuOutcome> {
        let Some(key) = pressed_keysym(conn, keycode)?.and_then(MenuKey::from_keysym) else {
            return Ok(MenuOutcome::Open);
        };
        let outcome = self.state.key(key);
        self.finish_input(conn, outcome)
    }

    fn finish_input(
        &mut self,
        conn: &RustConnection,
        outcome: MenuOutcome,
    ) -> anyhow::Result<MenuOutcome> {
        if matches!(outcome, MenuOutcome::Open) {
            self.draw(conn)?;
        }
        Ok(outcome)
    }

    /// Hides the menu at once but keeps the grab until `button` is released. Unmapping would end
    /// the grab, so the menu moves off every screen instead.
    fn dismiss(&mut self, conn: &RustConnection, button: u8) -> anyhow::Result<()> {
        conn.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .x(DISMISSED_X_PX)
                .y(DISMISSED_Y_PX),
        )?;
        conn.flush()?;
        self.dismissing_button = Some(button);
        Ok(())
    }

    fn local_point(&self, root_x: i16, root_y: i16) -> Option<(usize, usize)> {
        Some((
            usize::try_from(i32::from(root_x) - self.position.x).ok()?,
            usize::try_from(i32::from(root_y) - self.position.y).ok()?,
        ))
    }

    fn contains(&self, root_x: i16, root_y: i16) -> bool {
        self.local_point(root_x, root_y)
            .is_some_and(|(x_px, y_px)| x_px < self.layout.width_px && y_px < self.layout.height_px)
    }

    fn row_at(&self, root_x: i16, root_y: i16) -> Option<usize> {
        self.layout.row_at(self.local_point(root_x, root_y)?)
    }

    fn draw(&mut self, conn: &RustConnection) -> anyhow::Result<()> {
        self.canvas.clear();
        paint::paint(
            &mut self.canvas,
            &self.state,
            &self.layout,
            &self.metrics,
            &mut self.typesetter,
        );
        self.upload(conn)
    }

    fn upload(&mut self, conn: &RustConnection) -> anyhow::Result<()> {
        let area = Rectangle {
            x: 0,
            y: 0,
            width: u16::try_from(self.layout.width_px)?,
            height: u16::try_from(self.layout.height_px)?,
        };
        premultiplied_bgra(&self.canvas, PixelRepeat::One, area, &mut self.pixels)?;
        put_bands(
            conn,
            self.window,
            self.graphics,
            self.max_request_bytes,
            area,
            &self.pixels,
        )?;
        conn.flush()?;
        Ok(())
    }
}

/// Destroying the focused menu would revert the focus to the root, so the window that held it
/// gets it back, unless the focus has already moved on from the menu.
fn return_focus(
    conn: &RustConnection,
    menu: Window,
    focus_before: FocusBefore,
) -> anyhow::Result<()> {
    if conn.get_input_focus()?.reply()?.focus != menu {
        return Ok(());
    }
    match conn
        .set_input_focus(focus_before.revert_to, focus_before.window, CURRENT_TIME)?
        .check()
    {
        // That window closed or unmapped while the menu was open.
        Ok(()) | Err(ReplyError::X11Error(_)) => Ok(()),
        Err(ReplyError::ConnectionError(error)) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_focus_moving_to_another_window_closes_the_menu() {
        let focus_out = |event, mode, detail| FocusOutEvent {
            event,
            mode,
            detail,
            ..FocusOutEvent::default()
        };
        let menu = 7;

        assert!(is_focus_lost(
            menu,
            &focus_out(menu, NotifyMode::NORMAL, NotifyDetail::NONLINEAR)
        ));
        assert!(is_focus_lost(
            menu,
            &focus_out(menu, NotifyMode::WHILE_GRABBED, NotifyDetail::ANCESTOR)
        ));
        assert!(!is_focus_lost(
            menu,
            &focus_out(menu, NotifyMode::GRAB, NotifyDetail::NONLINEAR)
        ));
        assert!(!is_focus_lost(
            menu,
            &focus_out(menu, NotifyMode::UNGRAB, NotifyDetail::NONLINEAR)
        ));
        assert!(!is_focus_lost(
            menu,
            &focus_out(menu, NotifyMode::NORMAL, NotifyDetail::POINTER)
        ));
        assert!(!is_focus_lost(
            menu,
            &focus_out(8, NotifyMode::NORMAL, NotifyDetail::NONLINEAR)
        ));
    }
}
