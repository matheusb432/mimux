//! The desk pet's X11 edge: a depth-32 ARGB override-redirect window that shows a canvas, clips its
//! input to opaque pixels, and reports the pointer, expose, and monitor events the loop needs,
//! with the menu and the card of waiting sessions it opens. Transparency needs a compositor on
//! the server.

mod argb;
mod card;
mod grab;
mod input_shape;
pub(super) mod menu;
pub(super) mod picker;
mod raster;
mod session_rows;
#[cfg(test)]
mod test_canvas;

use std::{io, time::Duration};

use anyhow::Context;
use argb::{ArgbScreen, ArgbWindow, ArgbWindowRequest, create_argb_window};
pub(super) use card::CardPlace;
use card::{Card, CardInput};
use input_shape::{input_shape_rects, same_rects};
use menu::{Menu, MenuOutcome};
use picker::BoundsPicker;
use raster::{premultiplied_bgra, put_bands, scaled_rect, union_rects};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
};
use x11rb::{
    NONE,
    connection::{Connection, RequestConnection as _},
    errors::{ConnectError, DisplayParsingError},
    protocol::{
        Event,
        randr::{self, ConnectionExt as _},
        shape::{self, ConnectionExt as _, SK, SO},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, Colormap,
            ConfigureWindowAux, ConnectionExt as _, CreateGCAux, EventMask, Gcontext, Pixmap,
            PropMode, Rectangle, Screen, StackMode, Window,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::{
    gui_launch::StartupAnnouncer,
    hover::HoverTarget,
    menu::{MenuAction, MenuSettings, MenuStatus},
    monitor::{Monitor, MonitorLayout, MonitorName},
    place::{ScreenRect, WindowPosition},
    scale::PixelRepeat,
    startup::{self, BEGIN_ATOM, CONTINUATION_ATOM},
    waiting::WaitingRow,
};
use crate::{FrameSize, canvas::Canvas, paint::Layout};

const BUTTON_LEFT: u8 = 1;
const BUTTON_RIGHT: u8 = 3;
const EVENTS_PER_POLL_MAX: usize = 256;
/// Names the whole root window when the server reports no monitors.
const ROOT_MONITOR_NAME: &str = "root";
const MONITORS_OFF_MESSAGE: &str = "no monitor is on";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeskInput {
    GrabStart {
        pointer: (i32, i32),
        time_ms: u32,
    },
    PointerMoved {
        pointer: (i32, i32),
        time_ms: u32,
    },
    GrabEnd {
        pointer: (i32, i32),
        time_ms: u32,
    },
    MenuRequested {
        pointer: (i32, i32),
        time_ms: u32,
    },
    /// The pointer entered or left Clawd or his card.
    Crossed {
        target: HoverTarget,
        is_inside: bool,
    },
    /// An action without an X11 click behind it, such as one from the settings picker.
    Action(MenuAction),
    /// An action a row of the menu or the card was chosen for, at the X time of that input.
    Chosen {
        action: MenuAction,
        time_ms: u32,
    },
    Exposed,
    /// The server's monitors changed; read them again with `monitor_layout`.
    MonitorsChanged,
}

/// Why Clawd could not reach the X server before opening his windows.
#[derive(Debug, thiserror::Error)]
pub(super) enum DisplayConnectError {
    #[error("could not connect to the X server, as no graphical session runs")]
    NoSession(#[source] ConnectError),
    #[error(transparent)]
    Failed(anyhow::Error),
}

impl From<ConnectError> for DisplayConnectError {
    fn from(error: ConnectError) -> Self {
        if is_no_session(&error) {
            Self::NoSession(error)
        } else {
            Self::Failed(anyhow::Error::new(error).context("could not connect to the X server"))
        }
    }
}

/// Whether `error` says nothing serves the display, as after its session ended, rather than that
/// a server refused or misread the connection.
fn is_no_session(error: &ConnectError) -> bool {
    match error {
        ConnectError::DisplayParsingError(DisplayParsingError::DisplayNotSet) => true,
        ConnectError::IoError(error) => matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        ),
        _ => false,
    }
}

/// A connection of its own to the X server, for reading the monitors before a desk window opens
/// and waiting for one to turn on; `DeskWindow::monitor_layout` reuses the window's connection.
pub(super) struct MonitorWatch {
    conn: RustConnection,
    root: Window,
}

impl MonitorWatch {
    pub(super) fn connect() -> Result<Self, DisplayConnectError> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let root = screen_of(&conn, screen_num)
            .map_err(DisplayConnectError::Failed)?
            .root;
        Ok(Self { conn, root })
    }

    /// Every monitor, or `None` while none is on.
    pub(super) fn monitor_layout_if_on(&self) -> anyhow::Result<Option<MonitorLayout>> {
        read_monitor_layout(&self.conn, self.root)
    }

    /// Has the server report from now on whenever a monitor joins, leaves, or moves.
    pub(super) fn watch_monitors(&self) -> anyhow::Result<()> {
        select_monitor_changes(&self.conn, self.root)
    }

    /// Returns once the server reports an event or `timeout` passes, with its events read.
    pub(super) fn wait_for_change(&self, timeout: Duration) -> anyhow::Result<()> {
        if self.read_events()? {
            return Ok(());
        }
        let mut descriptors = [PollFd::new(self.conn.stream(), PollFlags::IN)];
        match poll(&mut descriptors, Some(&Timespec::try_from(timeout)?)) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(error).context("could not wait for a monitor"),
        }
        self.read_events()?;
        Ok(())
    }

    /// Reads the events waiting on the connection and reports whether there were any.
    fn read_events(&self) -> anyhow::Result<bool> {
        let mut is_any_read = false;
        for _ in 0..EVENTS_PER_POLL_MAX {
            if self
                .conn
                .poll_for_event()
                .context("lost the X connection")?
                .is_none()
            {
                break;
            }
            is_any_read = true;
        }
        Ok(is_any_read)
    }
}

fn select_monitor_changes(conn: &RustConnection, root: Window) -> anyhow::Result<()> {
    conn.randr_query_version(1, 5)?
        .reply()
        .context("the X server has no RandR")?;
    conn.randr_select_input(
        root,
        randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::CRTC_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE,
    )?
    .check()
    .context("could not watch the monitors")
}

/// Falls back to the whole root window when the server reports no monitors, unless it has outputs
/// and lights none. `None` while no monitor is on: the server lights none of its outputs, or, as
/// `XWayland` does while every display sleeps, drops every output and shrinks the root window to
/// nothing.
fn read_monitor_layout(
    conn: &RustConnection,
    root: Window,
) -> anyhow::Result<Option<MonitorLayout>> {
    let monitors = match query_monitors(conn, root) {
        Ok(monitors) if !monitors.is_empty() => monitors,
        Ok(_) if is_every_output_off(conn, root).unwrap_or(false) => return Ok(None),
        Ok(_) | Err(_) => vec![(root_monitor(conn, root)?, true)],
    };
    Ok(MonitorLayout::new(monitors))
}

/// Whether the server has outputs and lights none of them.
fn is_every_output_off(conn: &RustConnection, root: Window) -> anyhow::Result<bool> {
    let resources = conn.randr_get_screen_resources_current(root)?.reply()?;
    if resources.outputs.is_empty() {
        return Ok(false);
    }
    let crtcs = resources
        .crtcs
        .iter()
        .map(|crtc| conn.randr_get_crtc_info(*crtc, resources.config_timestamp))
        .collect::<Result<Vec<_>, _>>()?;
    for crtc in crtcs {
        let crtc = crtc.reply()?;
        if crtc.mode != NONE && !crtc.outputs.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn root_monitor(conn: &RustConnection, root: Window) -> anyhow::Result<Monitor> {
    let root_geometry = conn
        .get_geometry(root)?
        .reply()
        .context("could not read the size of the screen")?;
    Ok(Monitor {
        name: MonitorName::new(ROOT_MONITOR_NAME.into()),
        rect: ScreenRect {
            x: 0,
            y: 0,
            width: u32::from(root_geometry.width),
            height: u32::from(root_geometry.height),
        },
    })
}

fn query_monitors(conn: &RustConnection, root: Window) -> anyhow::Result<Vec<(Monitor, bool)>> {
    let reply = conn.randr_get_monitors(root, true)?.reply()?;
    let names = reply
        .monitors
        .iter()
        .map(|monitor| conn.get_atom_name(monitor.name))
        .collect::<Result<Vec<_>, _>>()?;
    reply
        .monitors
        .iter()
        .zip(names)
        .map(|(monitor, name)| {
            Ok((
                Monitor {
                    name: MonitorName::new(String::from_utf8_lossy(&name.reply()?.name).into()),
                    rect: ScreenRect {
                        x: i32::from(monitor.x),
                        y: i32::from(monitor.y),
                        width: u32::from(monitor.width),
                        height: u32::from(monitor.height),
                    },
                },
                monitor.primary,
            ))
        })
        .collect()
}

pub struct DeskWindow {
    conn: RustConnection,
    screen: ArgbScreen,
    window: Window,
    colormap: Colormap,
    graphics: Gcontext,
    back_buffer: Pixmap,
    previous_opaque: Option<Rectangle>,
    /// Whether the window may show something other than the back buffer, as after it opens,
    /// resizes, maps, or is exposed.
    is_window_stale: bool,
    position: WindowPosition,
    max_request_bytes: usize,
    has_shape: bool,
    last_input_shape: Option<Vec<Rectangle>>,
    pixels: Vec<u8>,
    menu: Option<Menu>,
    card: Option<Card>,
    pending_event: Option<Event>,
    screen_number: usize,
    /// The canvas, whose pixels each cover `pixel_repeat` window pixels.
    size_base: FrameSize,
    size: FrameSize,
    pixel_repeat: PixelRepeat,
}

impl DeskWindow {
    pub fn open(
        size_base: FrameSize,
        pixel_repeat: PixelRepeat,
        position: WindowPosition,
        title: &str,
    ) -> anyhow::Result<Self> {
        let size = pixel_repeat.size(size_base)?;
        let (conn, screen_num) =
            x11rb::connect(None).context("could not connect to the X server")?;
        let screen = ArgbScreen::new(&conn, screen_num)?;
        let ArgbWindow { window, colormap } = create_argb_window(
            &conn,
            screen,
            &ArgbWindowRequest {
                position,
                size,
                event_mask: EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::BUTTON1_MOTION
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW
                    | EventMask::EXPOSURE,
                title,
                instance: "mimux-pet",
            },
        )?;

        let atom = |name: &str| -> anyhow::Result<u32> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atom("_NET_WM_STATE")?,
            AtomEnum::ATOM,
            &[
                atom("_NET_WM_STATE_ABOVE")?,
                atom("_NET_WM_STATE_SKIP_TASKBAR")?,
                atom("_NET_WM_STATE_SKIP_PAGER")?,
            ],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atom("_NET_WM_WINDOW_TYPE")?,
            AtomEnum::ATOM,
            &[atom("_NET_WM_WINDOW_TYPE_UTILITY")?],
        )?;

        let (graphics, back_buffer) = create_graphics(&conn, window, size)?;

        let max_request_bytes = conn.maximum_request_bytes();
        // Without XShape, input covers the whole window rectangle.
        let has_shape = conn
            .extension_information(shape::X11_EXTENSION_NAME)?
            .is_some();
        conn.flush()?;

        Ok(Self {
            conn,
            screen,
            window,
            colormap,
            graphics,
            back_buffer,
            previous_opaque: None,
            is_window_stale: true,
            position,
            max_request_bytes,
            has_shape,
            last_input_shape: None,
            pixels: Vec::new(),
            menu: None,
            card: None,
            pending_event: None,
            screen_number: screen_num,
            size_base,
            size,
            pixel_repeat,
        })
    }

    pub(super) fn size(&self) -> FrameSize {
        self.size
    }

    pub(super) fn size_base(&self) -> FrameSize {
        self.size_base
    }

    pub(super) fn layout(&self) -> Layout {
        Layout {
            screen_scale: self.pixel_repeat.factor(),
            ..self.size_base.layout()
        }
    }

    pub(super) fn configure(
        &mut self,
        size_base: FrameSize,
        pixel_repeat: PixelRepeat,
        position: WindowPosition,
    ) -> anyhow::Result<()> {
        let size = pixel_repeat.size(size_base)?;
        let back_buffer = create_back_buffer(&self.conn, self.window, self.graphics, size)?;
        // The server paints exposed and resized areas from the background, which a landing remap
        // set to the back buffer; a freed buffer would live on there with its last frame.
        self.conn.change_window_attributes(
            self.window,
            &ChangeWindowAttributesAux::new().background_pixmap(back_buffer),
        )?;
        self.conn
            .free_pixmap(std::mem::replace(&mut self.back_buffer, back_buffer))?;
        self.previous_opaque = None;
        self.is_window_stale = true;
        self.last_input_shape = None;
        self.conn
            .configure_window(
                self.window,
                &ConfigureWindowAux::new()
                    .x(position.x)
                    .y(position.y)
                    .width(u32::from(size.width_px))
                    .height(u32::from(size.height_px)),
            )?
            .check()
            .context("could not resize the window")?;
        self.size_base = size_base;
        self.size = size;
        self.pixel_repeat = pixel_repeat;
        self.position = position;
        Ok(())
    }

    pub(super) fn pixel_repeat(&self) -> PixelRepeat {
        self.pixel_repeat
    }

    /// Reads every monitor in root coordinates over this window's connection.
    pub(super) fn monitor_layout(&self) -> anyhow::Result<MonitorLayout> {
        self.monitor_layout_if_on()?.context(MONITORS_OFF_MESSAGE)
    }

    /// Every monitor, or `None` while none is on.
    pub(super) fn monitor_layout_if_on(&self) -> anyhow::Result<Option<MonitorLayout>> {
        read_monitor_layout(&self.conn, self.screen.root)
    }

    /// Reports `DeskInput::MonitorsChanged` from now on whenever a monitor joins, leaves, or
    /// moves.
    pub(super) fn watch_monitors(&self) -> anyhow::Result<()> {
        select_monitor_changes(&self.conn, self.screen.root)
    }

    pub fn show(&mut self) -> anyhow::Result<()> {
        self.conn.map_window(self.window)?;
        self.is_window_stale = true;
        self.raise()
    }

    /// Stacks the window above every other, but below its own menu or card while one is open.
    pub(super) fn raise(&self) -> anyhow::Result<()> {
        let above = self
            .menu
            .as_ref()
            .map(Menu::window)
            .or_else(|| self.card.as_ref().map(Card::window));
        let stacking = match above {
            Some(window) => ConfigureWindowAux::new()
                .sibling(window)
                .stack_mode(StackMode::BELOW),
            None => ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        };
        self.conn.configure_window(self.window, &stacking)?;
        self.conn.flush()?;
        Ok(())
    }

    pub(super) fn sync(&self) -> anyhow::Result<()> {
        self.conn
            .sync()
            .context("could not display Clawd's first frame")
    }

    pub fn hide(&mut self) -> anyhow::Result<()> {
        self.close_menu()?;
        self.close_card();
        self.conn.unmap_window(self.window)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Moves the window without restacking it, so it never covers an open menu.
    pub fn move_to(&mut self, position: WindowPosition) -> anyhow::Result<()> {
        self.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new().x(position.x).y(position.y),
        )?;
        self.position = position;
        self.conn.flush()?;
        Ok(())
    }

    pub fn present(&mut self, canvas: &Canvas) -> anyhow::Result<()> {
        self.present_at(canvas, self.position, false)
    }

    pub(super) fn present_at(
        &mut self,
        canvas: &Canvas,
        position: WindowPosition,
        is_relocated: bool,
    ) -> anyhow::Result<()> {
        let mut rects = input_shape_rects(canvas);
        let opaque = rects
            .as_ref()
            .and_then(|rects| rects.iter().copied().reduce(union_rects));
        let mut stale = None;
        if let Some(dirty) = self
            .previous_opaque
            .into_iter()
            .chain(opaque)
            .reduce(union_rects)
        {
            let dirty_window = scaled_rect(dirty, self.pixel_repeat)?;
            premultiplied_bgra(canvas, self.pixel_repeat, dirty, &mut self.pixels)?;
            put_bands(
                &self.conn,
                self.back_buffer,
                self.graphics,
                self.max_request_bytes,
                dirty_window,
                &self.pixels,
            )?;
            stale = Some(dirty_window);
        }
        if self.is_window_stale {
            stale = Some(Rectangle {
                x: 0,
                y: 0,
                width: self.size.width_px,
                height: self.size.height_px,
            });
        }
        self.previous_opaque = opaque;
        if let Some(rects) = &mut rects {
            for rect in rects {
                *rect = scaled_rect(*rect, self.pixel_repeat)?;
            }
        }

        // The compositor takes a move with its pixels and input shape as one change only under a
        // grab, which stalls every other client; a frame in place goes without one. The upload
        // above stays outside it, so no client waits for pixel conversion.
        let is_moving = position != self.position;
        if is_moving {
            self.conn.grab_server()?;
        }
        let presented = self.copy_frame(position, rects, is_relocated, stale);
        let ungrabbed = if is_moving {
            self.conn.ungrab_server().map(|_| ())
        } else {
            Ok(())
        };
        let flushed = self.conn.flush();
        presented?;
        ungrabbed?;
        flushed?;
        self.is_window_stale = false;
        Ok(())
    }

    /// Moves the window to `position` and copies the back buffer's `stale` rectangle into it.
    fn copy_frame(
        &mut self,
        position: WindowPosition,
        rects: Option<Vec<Rectangle>>,
        is_relocated: bool,
        stale: Option<Rectangle>,
    ) -> anyhow::Result<()> {
        let remap = is_relocated && position.x != self.position.x;
        if remap {
            // A compositor can apply ConfigureNotify and Damage in different frames.
            // Remapping starts the landing surface with matching geometry and background pixels.
            self.conn.change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().background_pixmap(self.back_buffer),
            )?;
            self.conn.unmap_window(self.window)?;
        }
        if position != self.position {
            self.conn.configure_window(
                self.window,
                &ConfigureWindowAux::new().x(position.x).y(position.y),
            )?;
            self.position = position;
        }
        if remap {
            self.conn.map_window(self.window)?;
        } else if let Some(stale) = stale {
            self.conn.copy_area(
                self.back_buffer,
                self.window,
                self.graphics,
                stale.x,
                stale.y,
                stale.x,
                stale.y,
                stale.width,
                stale.height,
            )?;
        }
        self.apply_input_shape(rects)
    }

    pub(super) fn open_menu(
        &mut self,
        pointer: (i32, i32),
        settings: MenuSettings,
        status: &MenuStatus,
    ) {
        if let Err(error) = self.try_open_menu(pointer, settings, status) {
            eprintln!("could not open the pet menu: {error:#}");
        }
    }

    fn try_open_menu(
        &mut self,
        pointer: (i32, i32),
        settings: MenuSettings,
        status: &MenuStatus,
    ) -> anyhow::Result<()> {
        self.close_menu()?;
        self.close_card();
        let monitor = self
            .monitor_layout()?
            .at((i64::from(pointer.0), i64::from(pointer.1)))
            .rect;
        self.menu = Some(Menu::open(
            &self.conn,
            self.screen,
            monitor,
            pointer,
            settings,
            status,
        )?);
        Ok(())
    }

    fn close_menu(&mut self) -> anyhow::Result<()> {
        if let Some(menu) = self.menu.take() {
            menu.close(&self.conn)?;
        }
        Ok(())
    }

    pub(super) fn is_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Shows the card of `rows` at `place`, or shows `rows` in the open card where it is.
    /// Failures are logged.
    pub(super) fn show_card(&mut self, rows: Vec<WaitingRow>, place: CardPlace) {
        let shown = match &mut self.card {
            Some(card) if card.rows() == rows.as_slice() => Ok(()),
            Some(card) => card.update(&self.conn, rows),
            None => Card::open(&self.conn, self.screen, rows, place).map(|card| {
                self.card = Some(card);
            }),
        };
        if let Err(error) = shown {
            eprintln!("could not show the card of waiting sessions: {error:#}");
            self.close_card();
        }
    }

    pub(super) fn close_card(&mut self) {
        if let Some(card) = self.card.take()
            && let Err(error) = card.close(&self.conn)
        {
            eprintln!("could not close the card of waiting sessions: {error:#}");
        }
    }

    /// Sends `message` to the window manager as an X startup notification message, from this
    /// window.
    fn broadcast_startup(&self, message: &str) -> anyhow::Result<()> {
        let atom = |name: &str| -> anyhow::Result<u32> {
            Ok(self.conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (begin, continuation) = (atom(BEGIN_ATOM)?, atom(CONTINUATION_ATOM)?);
        for (index, chunk) in startup::message_chunks(message).into_iter().enumerate() {
            let event = ClientMessageEvent::new(
                8,
                self.window,
                if index == 0 { begin } else { continuation },
                chunk,
            );
            self.conn
                .send_event(false, self.screen.root, EventMask::PROPERTY_CHANGE, event)?;
        }
        self.conn.flush()?;
        Ok(())
    }

    pub fn poll_events(&mut self) -> anyhow::Result<Vec<DeskInput>> {
        let mut inputs = Vec::new();
        let mut are_monitors_changed = false;
        for _ in 0..EVENTS_PER_POLL_MAX {
            let event = match self.pending_event.take() {
                Some(event) => Some(event),
                None => self
                    .conn
                    .poll_for_event()
                    .context("lost the X connection")?,
            };
            let Some(event) = event else {
                break;
            };
            match &event {
                Event::Error(error) => eprintln!("X request failed: {error:?}"),
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                    are_monitors_changed = true;
                }
                Event::Expose(expose) if expose.window == self.window => {
                    self.is_window_stale = true;
                    inputs.extend(to_desk_input(&event));
                }
                // Ahead of the menu, whose grab moves the pointer off Clawd.
                Event::EnterNotify(crossing) | Event::LeaveNotify(crossing)
                    if crossing.event == self.window =>
                {
                    inputs.extend(to_desk_input(&event));
                }
                _ if self
                    .card
                    .as_ref()
                    .is_some_and(|card| event_window(&event) == Some(card.window())) =>
                {
                    inputs.extend(self.handle_card(&event)?);
                }
                _ if self.menu.is_some() => inputs.extend(self.handle_menu(&event)?),
                _ if event_window(&event) == Some(self.window) => {
                    inputs.extend(to_desk_input(&event));
                }
                _ => {}
            }
        }
        if are_monitors_changed {
            inputs.push(DeskInput::MonitorsChanged);
        }
        Ok(inputs)
    }

    pub(super) fn wait_for_input(
        &mut self,
        other: &mut Self,
        mut picker: Option<&mut BoundsPicker>,
        timeout: Duration,
    ) -> anyhow::Result<()> {
        // X11 replies can buffer events even after the socket has been drained.
        self.pending_event = self
            .conn
            .poll_for_event()
            .context("lost the X connection")?;
        other.pending_event = other
            .conn
            .poll_for_event()
            .context("lost the X connection")?;
        let is_picker_pending = picker
            .as_deref_mut()
            .is_some_and(BoundsPicker::has_pending_event);
        if self.pending_event.is_some()
            || other.pending_event.is_some()
            || is_picker_pending
            || timeout.is_zero()
        {
            return Ok(());
        }
        let timeout = Timespec::try_from(timeout)?;
        let mut descriptors = vec![
            PollFd::new(self.conn.stream(), PollFlags::IN),
            PollFd::new(other.conn.stream(), PollFlags::IN),
        ];
        descriptors.extend(picker.as_deref().map(BoundsPicker::input_descriptor));
        match poll(&mut descriptors, Some(&timeout)) {
            Ok(_) | Err(Errno::INTR) => Ok(()),
            Err(error) => Err(error).context("could not wait for pet input"),
        }
    }

    fn handle_menu(&mut self, event: &Event) -> anyhow::Result<Option<DeskInput>> {
        if let Some(menu) = &mut self.menu
            && let MenuOutcome::Close(action) = menu.handle(&self.conn, event)?
        {
            self.close_menu()?;
            return Ok(action.map(|action| match input_time(event) {
                Some(time_ms) => DeskInput::Chosen { action, time_ms },
                None => DeskInput::Action(action),
            }));
        }
        Ok(None)
    }

    fn handle_card(&mut self, event: &Event) -> anyhow::Result<Option<DeskInput>> {
        let Some(card) = &mut self.card else {
            return Ok(None);
        };
        Ok(match card.handle(&self.conn, event)? {
            Some(CardInput::Crossed { is_inside }) => Some(DeskInput::Crossed {
                target: HoverTarget::Card,
                is_inside,
            }),
            Some(CardInput::Chosen { row, time_ms }) => {
                card.rows().get(row).map(|row| DeskInput::Chosen {
                    action: MenuAction::OpenSession(row.session.clone()),
                    time_ms,
                })
            }
            None => None,
        })
    }

    fn apply_input_shape(&mut self, rects: Option<Vec<Rectangle>>) -> anyhow::Result<()> {
        if !self.has_shape {
            return Ok(());
        }
        // A fully transparent frame keeps the previous region, so the pet stays clickable.
        let Some(rects) = rects else {
            return Ok(());
        };
        if self
            .last_input_shape
            .as_deref()
            .is_some_and(|last| same_rects(last, &rects))
        {
            return Ok(());
        }
        self.conn.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            self.window,
            0,
            0,
            &rects,
        )?;
        self.last_input_shape = Some(rects);
        Ok(())
    }
}

impl StartupAnnouncer for DeskWindow {
    fn announce(&self, message: &str) -> anyhow::Result<()> {
        self.broadcast_startup(message)
    }

    fn screen(&self) -> usize {
        self.screen_number
    }
}

impl Drop for DeskWindow {
    fn drop(&mut self) {
        let _ = self.close_menu();
        self.close_card();
        let _ = self.conn.free_pixmap(self.back_buffer);
        let _ = self.conn.free_gc(self.graphics);
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.free_colormap(self.colormap);
        let _ = self.conn.flush();
    }
}

fn screen_of(conn: &RustConnection, screen_num: usize) -> anyhow::Result<&Screen> {
    conn.setup()
        .roots
        .get(screen_num)
        .context("the X server reported no screen")
}

fn to_desk_input(event: &Event) -> Option<DeskInput> {
    match event {
        Event::Expose(expose) if expose.count == 0 => Some(DeskInput::Exposed),
        Event::ButtonPress(press) if press.detail == BUTTON_LEFT => Some(DeskInput::GrabStart {
            pointer: root_point(press.root_x, press.root_y),
            time_ms: press.time,
        }),
        Event::MotionNotify(motion) => Some(DeskInput::PointerMoved {
            pointer: root_point(motion.root_x, motion.root_y),
            time_ms: motion.time,
        }),
        Event::ButtonRelease(release) if release.detail == BUTTON_LEFT => {
            Some(DeskInput::GrabEnd {
                pointer: root_point(release.root_x, release.root_y),
                time_ms: release.time,
            })
        }
        Event::ButtonRelease(release) if release.detail == BUTTON_RIGHT => {
            Some(DeskInput::MenuRequested {
                pointer: root_point(release.root_x, release.root_y),
                time_ms: release.time,
            })
        }
        Event::EnterNotify(_) | Event::LeaveNotify(_) => Some(DeskInput::Crossed {
            target: HoverTarget::Pet,
            is_inside: matches!(event, Event::EnterNotify(_)),
        }),
        _ => None,
    }
}

fn event_window(event: &Event) -> Option<Window> {
    match event {
        Event::Expose(expose) => Some(expose.window),
        Event::ButtonPress(press) => Some(press.event),
        Event::ButtonRelease(release) => Some(release.event),
        Event::MotionNotify(motion) => Some(motion.event),
        Event::EnterNotify(crossing) | Event::LeaveNotify(crossing) => Some(crossing.event),
        _ => None,
    }
}

/// The X time of the click or key that chose a row.
fn input_time(event: &Event) -> Option<u32> {
    match event {
        Event::ButtonRelease(release) => Some(release.time),
        Event::KeyPress(press) => Some(press.time),
        _ => None,
    }
}

/// Root coordinates stay stable while the window moves under the pointer, so drags use them.
fn root_point(x: i16, y: i16) -> (i32, i32) {
    (i32::from(x), i32::from(y))
}

fn create_graphics(
    conn: &RustConnection,
    window: Window,
    size: FrameSize,
) -> anyhow::Result<(Gcontext, Pixmap)> {
    let graphics = conn.generate_id()?;
    conn.create_gc(graphics, window, &CreateGCAux::new().graphics_exposures(0))?;
    Ok((graphics, create_back_buffer(conn, window, graphics, size)?))
}

/// A transparent pixmap the size of the window.
fn create_back_buffer(
    conn: &RustConnection,
    window: Window,
    graphics: Gcontext,
    size: FrameSize,
) -> anyhow::Result<Pixmap> {
    let pixmap = conn.generate_id()?;
    conn.create_pixmap(32, pixmap, window, size.width_px, size.height_px)?
        .check()?;
    conn.poly_fill_rectangle(
        pixmap,
        graphics,
        &[Rectangle {
            x: 0,
            y: 0,
            width: size.width_px,
            height: size.height_px,
        }],
    )?;
    Ok(pixmap)
}

#[cfg(test)]
mod tests {
    use x11rb::protocol::xproto::{
        ButtonPressEvent, ButtonReleaseEvent, EnterNotifyEvent, ExposeEvent, FocusOutEvent,
        KeyPressEvent, MotionNotifyEvent,
    };

    use super::*;

    #[test]
    fn a_pointer_press_on_the_left_button_starts_a_grab_at_root_coordinates() {
        let event = Event::ButtonPress(ButtonPressEvent {
            detail: BUTTON_LEFT,
            time: 1234,
            root_x: 100,
            root_y: 200,
            ..ButtonPressEvent::default()
        });

        assert_eq!(
            to_desk_input(&event),
            Some(DeskInput::GrabStart {
                pointer: (100, 200),
                time_ms: 1234,
            })
        );
    }

    #[test]
    fn other_buttons_do_not_start_a_grab() {
        let event = Event::ButtonPress(ButtonPressEvent {
            detail: BUTTON_RIGHT,
            ..ButtonPressEvent::default()
        });

        assert_eq!(to_desk_input(&event), None);
    }

    #[test]
    fn motion_reports_root_coordinates() {
        let event = Event::MotionNotify(MotionNotifyEvent {
            time: 1256,
            root_x: -5,
            root_y: 6,
            ..MotionNotifyEvent::default()
        });

        assert_eq!(
            to_desk_input(&event),
            Some(DeskInput::PointerMoved {
                pointer: (-5, 6),
                time_ms: 1256
            })
        );
    }

    #[test]
    fn releases_end_a_grab_or_open_the_menu_at_the_pointer() {
        let release = |detail| {
            Event::ButtonRelease(ButtonReleaseEvent {
                detail,
                time: 1278,
                root_x: 150,
                root_y: 240,
                ..ButtonReleaseEvent::default()
            })
        };

        assert_eq!(
            to_desk_input(&release(BUTTON_LEFT)),
            Some(DeskInput::GrabEnd {
                pointer: (150, 240),
                time_ms: 1278,
            })
        );
        assert_eq!(
            to_desk_input(&release(BUTTON_RIGHT)),
            Some(DeskInput::MenuRequested {
                pointer: (150, 240),
                time_ms: 1278,
            })
        );
        assert_eq!(to_desk_input(&release(2)), None);
    }

    #[test]
    fn crossing_clawd_reports_the_pointer_entering_and_leaving_him() {
        let crossed = |is_inside| {
            Some(DeskInput::Crossed {
                target: HoverTarget::Pet,
                is_inside,
            })
        };

        assert_eq!(
            to_desk_input(&Event::EnterNotify(EnterNotifyEvent::default())),
            crossed(true)
        );
        assert_eq!(
            to_desk_input(&Event::LeaveNotify(EnterNotifyEvent::default())),
            crossed(false)
        );
    }

    #[test]
    fn a_row_chosen_by_a_click_or_a_key_carries_that_inputs_time() {
        let release = Event::ButtonRelease(ButtonReleaseEvent {
            time: 4321,
            ..ButtonReleaseEvent::default()
        });
        let key = Event::KeyPress(KeyPressEvent {
            time: 8765,
            ..KeyPressEvent::default()
        });

        assert_eq!(input_time(&release), Some(4321));
        assert_eq!(input_time(&key), Some(8765));
        assert_eq!(input_time(&Event::FocusOut(FocusOutEvent::default())), None);
    }

    #[test]
    fn only_the_final_exposure_requests_a_present() {
        let expose = |count| {
            Event::Expose(ExposeEvent {
                count,
                ..ExposeEvent::default()
            })
        };

        assert_eq!(to_desk_input(&expose(1)), None);
        assert_eq!(to_desk_input(&expose(0)), Some(DeskInput::Exposed));
    }

    #[test]
    fn a_display_nothing_serves_means_no_session_but_a_refusing_or_misnamed_one_fails() {
        let io_error = |kind| ConnectError::IoError(io::Error::from(kind));

        assert!(is_no_session(&io_error(io::ErrorKind::NotFound)));
        assert!(is_no_session(&io_error(io::ErrorKind::ConnectionRefused)));
        assert!(is_no_session(&ConnectError::DisplayParsingError(
            DisplayParsingError::DisplayNotSet
        )));
        assert!(!is_no_session(&io_error(io::ErrorKind::PermissionDenied)));
        assert!(!is_no_session(&ConnectError::DisplayParsingError(
            DisplayParsingError::MalformedValue("invalid-display".into())
        )));
        assert!(!is_no_session(&ConnectError::InvalidScreen));
    }
}
