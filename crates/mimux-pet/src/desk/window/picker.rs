//! The floor and walk-range picker: a transparent window over Clawd's monitor that holds the
//! pointer and keyboard while it draws the guide and reports the floor or range chosen.

use anyhow::Context;
use rustix::event::{PollFd, PollFlags};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{ConnectionExt as _, CoordMode, CreateGCAux, EventMask, Gcontext, Point, Window},
    },
    rust_connection::RustConnection,
};

use super::{
    super::{
        bounds::WalkRange,
        chrome::{FACE, INK},
        place::{ScreenRect, WindowPosition},
    },
    BUTTON_LEFT, EVENTS_PER_POLL_MAX,
    argb::{ArgbScreen, ArgbWindow, ArgbWindowRequest, create_argb_window},
    grab::{KEYSYM_ESCAPE, grab_input, pressed_keysym, release_input},
    raster::argb_pixel,
};
use crate::FrameSize;

#[derive(Clone, Copy)]
pub(in super::super) enum SelectionKind {
    Floor,
    WalkRange,
}

pub(in super::super) enum Selection {
    Floor(i32),
    WalkRange(WalkRange),
}

pub(in super::super) enum PickerOutcome {
    Open,
    Cancel,
    Selected(Selection),
}

/// Checks a selection against Clawd's size when the picker opened, so the desk closes the picker
/// whenever that size or his monitor changes.
pub(in super::super) struct BoundsPicker {
    /// The picker's own, so closing it frees the font, graphics context, and colormap.
    conn: RustConnection,
    /// Read while the desk waited for input, ahead of the connection's next events.
    pending_event: Option<Event>,
    window: Window,
    graphics: Gcontext,
    monitor: ScreenRect,
    kind: SelectionKind,
    floor: i32,
    range: WalkRange,
    pointer: (i32, i32),
    start: Option<i32>,
    width_px_min: u32,
    floor_y_min: i32,
    is_range_too_narrow: bool,
}

impl BoundsPicker {
    pub(in super::super) fn open(
        monitor: ScreenRect,
        kind: SelectionKind,
        floor: i32,
        range: WalkRange,
        width_px_min: u32,
        height_px: u16,
    ) -> anyhow::Result<Self> {
        let (conn, screen_num) =
            x11rb::connect(None).context("could not connect to the X server")?;
        let screen = ArgbScreen::new(&conn, screen_num)?;
        let ArgbWindow { window, .. } = create_argb_window(
            &conn,
            screen,
            &ArgbWindowRequest {
                position: WindowPosition {
                    x: monitor.x,
                    y: monitor.y,
                },
                size: FrameSize {
                    width_px: u16::try_from(monitor.width)?,
                    height_px: u16::try_from(monitor.height)?,
                },
                event_mask: EventMask::EXPOSURE,
                title: "Clawd walking bounds",
                instance: "mimux-pet",
            },
        )?;
        let font = conn.generate_id()?;
        let preferred: &[u8] = if monitor.height >= 1440 {
            b"12x24"
        } else {
            b"9x15"
        };
        let fonts = conn.list_fonts(1, preferred)?.reply()?;
        let font_name = if fonts.names.is_empty() {
            b"fixed"
        } else {
            preferred
        };
        conn.open_font(font, font_name)?.check()?;
        let graphics = conn.generate_id()?;
        conn.create_gc(
            graphics,
            window,
            &CreateGCAux::new()
                .graphics_exposures(0)
                .font(font)
                .foreground(argb_pixel(INK))
                .background(argb_pixel(FACE))
                .line_width(2),
        )?;
        conn.map_window(window)?;
        grab_input(&conn, window)
            .context("could not capture the pointer and keyboard for Clawd's bounds")?;
        let pointer = conn.query_pointer(window)?.reply()?;
        let picker = Self {
            conn,
            pending_event: None,
            window,
            graphics,
            monitor,
            kind,
            floor,
            range,
            pointer: (i32::from(pointer.root_x), i32::from(pointer.root_y)),
            start: None,
            width_px_min,
            floor_y_min: monitor.y + i32::from(height_px),
            is_range_too_narrow: false,
        };
        picker.draw()?;
        Ok(picker)
    }

    pub(in super::super) fn poll(&mut self) -> anyhow::Result<PickerOutcome> {
        let mut is_changed = false;
        for _ in 0..EVENTS_PER_POLL_MAX {
            let event = match self.pending_event.take() {
                Some(event) => Some(event),
                None => self.conn.poll_for_event()?,
            };
            let Some(event) = event else {
                break;
            };
            let outcome = self.handle(&event)?;
            if !matches!(outcome, PickerOutcome::Open) {
                return Ok(outcome);
            }
            is_changed = true;
        }
        if is_changed {
            self.draw()?;
        }
        Ok(PickerOutcome::Open)
    }

    /// Whether an event waits that polling the connection would miss, as X buffers events it reads
    /// while waiting for a reply. A broken connection counts, so the desk's next poll reports it.
    pub(super) fn has_pending_event(&mut self) -> bool {
        if self.pending_event.is_none() {
            match self.conn.poll_for_event() {
                Ok(event) => self.pending_event = event,
                Err(_) => return true,
            }
        }
        self.pending_event.is_some()
    }

    pub(super) fn input_descriptor(&self) -> PollFd<'_> {
        PollFd::new(self.conn.stream(), PollFlags::IN)
    }

    fn handle(&mut self, event: &Event) -> anyhow::Result<PickerOutcome> {
        match event {
            Event::MotionNotify(event) => {
                self.pointer = self.point(event.root_x, event.root_y);
            }
            Event::KeyPress(event) => {
                if pressed_keysym(&self.conn, event.detail)? == Some(KEYSYM_ESCAPE) {
                    return Ok(PickerOutcome::Cancel);
                }
            }
            Event::ButtonPress(event) => {
                if event.detail != BUTTON_LEFT {
                    return Ok(PickerOutcome::Cancel);
                }
                self.pointer = self.point(event.root_x, event.root_y);
                self.start = Some(self.pointer.0);
                self.is_range_too_narrow = false;
            }
            Event::ButtonRelease(event) if event.detail == BUTTON_LEFT => {
                self.pointer = self.point(event.root_x, event.root_y);
                if let Some(selection) = self.finish() {
                    return Ok(PickerOutcome::Selected(selection));
                }
            }
            _ => {}
        }
        Ok(PickerOutcome::Open)
    }

    fn point(&self, x: i16, y: i16) -> (i32, i32) {
        (
            i32::from(x).clamp(
                self.monitor.x,
                self.monitor.x.saturating_add_unsigned(self.monitor.width),
            ),
            i32::from(y).clamp(
                self.monitor.y,
                self.monitor.y.saturating_add_unsigned(self.monitor.height),
            ),
        )
    }

    fn finish(&mut self) -> Option<Selection> {
        let start = self.start.take()?;
        match self.kind {
            SelectionKind::Floor => Some(Selection::Floor(self.pointer.1.max(self.floor_y_min))),
            SelectionKind::WalkRange => {
                let range =
                    WalkRange::new(start.min(self.pointer.0), start.max(self.pointer.0)).ok();
                self.is_range_too_narrow =
                    range.is_none_or(|range| range.width() < i64::from(self.width_px_min));
                range
                    .filter(|_| !self.is_range_too_narrow)
                    .map(Selection::WalkRange)
            }
        }
    }

    fn draw(&self) -> anyhow::Result<()> {
        let conn = &self.conn;
        conn.clear_area(false, self.window, 0, 0, 0, 0)?;
        let (left, right, floor, instruction) = match self.kind {
            SelectionKind::Floor => (
                self.range.left(),
                self.range.right(),
                self.pointer.1.max(self.floor_y_min),
                "Click a height for Clawd's floor. Esc or right-click cancels.",
            ),
            SelectionKind::WalkRange => (
                self.start
                    .map_or(self.range.left(), |x| x.min(self.pointer.0)),
                self.start
                    .map_or(self.range.right(), |x| x.max(self.pointer.0)),
                self.floor,
                "Drag from one walking boundary to the other. Esc or right-click cancels.",
            ),
        };
        let details = if self.is_range_too_narrow {
            format!(
                "Choose a wider range: at least {} pixels.",
                self.width_px_min
            )
        } else {
            format!("Floor Y: {floor}    Walk X: {left} to {right}")
        };
        conn.image_text8(self.window, self.graphics, 20, 36, instruction.as_bytes())?;
        conn.image_text8(self.window, self.graphics, 20, 68, details.as_bytes())?;
        let point = |x: i32, y: i32| -> anyhow::Result<Point> {
            Ok(Point {
                x: i16::try_from(x - self.monitor.x)?,
                y: i16::try_from(y - self.monitor.y)?,
            })
        };
        let floor = floor.min(self.monitor.y.saturating_add_unsigned(self.monitor.height) - 2);
        conn.poly_line(
            CoordMode::ORIGIN,
            self.window,
            self.graphics,
            &[
                point(left, floor - 60)?,
                point(left, floor)?,
                point(right, floor)?,
                point(right, floor - 60)?,
            ],
        )?;
        conn.flush()?;
        Ok(())
    }
}

impl Drop for BoundsPicker {
    fn drop(&mut self) {
        let _ = release_input(&self.conn);
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.flush();
    }
}
