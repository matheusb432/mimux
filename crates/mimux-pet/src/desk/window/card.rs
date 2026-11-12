//! Clawd's card of the sessions waiting on the user, beside him: a block of his menu material that
//! takes neither the pointer nor the keyboard, so it never steals them from the window the user
//! works in. `model` decides where everything sits and `paint` draws it; the `Card` window here
//! shows it and reports the pointer crossing it and the row it clicks.

use mimux_wire::pet::Scale;
mod model;
mod paint;

use model::{CardLayout, card_position, layout_card};
use x11rb::{
    connection::{Connection, RequestConnection as _},
    protocol::{
        Event,
        xproto::{
            Colormap, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, EventMask, Gcontext,
            Rectangle, StackMode, Window,
        },
    },
    rust_connection::RustConnection,
};

use super::{
    BUTTON_LEFT,
    argb::{ArgbScreen, ArgbWindow, ArgbWindowRequest, create_argb_window},
    menu::MenuMetrics,
    raster::{premultiplied_bgra, put_bands},
};
use crate::{
    FrameSize,
    canvas::Canvas,
    desk::{
        chrome::{ChromeMetrics, typeface::Typesetter},
        place::{ScreenRect, WindowPosition},
        scale::PixelRepeat,
        waiting::WaitingRow,
    },
};

const CARD_TITLE: &str = "Clawd waiting sessions";

/// Where the card opens: beside `pet`, Clawd's own column, inside `monitor`, at Clawd's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desk) struct CardPlace {
    pub(in crate::desk) pet: ScreenRect,
    pub(in crate::desk) monitor: ScreenRect,
    pub(in crate::desk) scale: Scale,
}

/// What an event on the card means to the desk.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CardInput {
    Crossed {
        is_inside: bool,
    },
    /// The left button went down and came up on the same row, at the release's X time.
    Chosen {
        row: usize,
        time_ms: u32,
    },
}

pub(super) struct Card {
    window: Window,
    colormap: Colormap,
    graphics: Gcontext,
    position: WindowPosition,
    max_request_bytes: usize,
    rows: Vec<WaitingRow>,
    place: CardPlace,
    layout: CardLayout,
    metrics: MenuMetrics,
    typesetter: Typesetter,
    canvas: Canvas,
    pixels: Vec<u8>,
    hovered_row: Option<usize>,
    pressed_row: Option<usize>,
}

impl Card {
    pub(super) fn open(
        conn: &RustConnection,
        screen: ArgbScreen,
        rows: Vec<WaitingRow>,
        place: CardPlace,
    ) -> anyhow::Result<Self> {
        let chrome = ChromeMetrics::at(place.scale);
        let typesetter = Typesetter::new(chrome.text_size_px);
        let metrics = MenuMetrics::new(chrome, &typesetter);
        let layout = layout_card(&rows, &metrics, &typesetter);
        let (size, position) = frame(&layout, &metrics, place)?;
        let ArgbWindow { window, colormap } = create_argb_window(
            conn,
            screen,
            &ArgbWindowRequest {
                position,
                size,
                event_mask: EventMask::EXPOSURE
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW
                    | EventMask::POINTER_MOTION
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE,
                title: CARD_TITLE,
                instance: "clawd-card",
            },
        )?;
        let graphics = conn.generate_id()?;
        conn.create_gc(graphics, window, &CreateGCAux::new().graphics_exposures(0))?;
        let mut card = Self {
            window,
            colormap,
            graphics,
            position,
            max_request_bytes: conn.maximum_request_bytes(),
            canvas: Canvas::new(layout.width_px, layout.height_px),
            rows,
            place,
            layout,
            metrics,
            typesetter,
            pixels: Vec::new(),
            hovered_row: None,
            pressed_row: None,
        };
        let shown = conn
            .map_window(card.window)
            .map_err(anyhow::Error::from)
            .and_then(|_| {
                conn.configure_window(
                    card.window,
                    &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                )?;
                card.draw(conn)
            });
        if let Err(error) = shown {
            card.close(conn)?;
            return Err(error);
        }
        Ok(card)
    }

    pub(super) fn window(&self) -> Window {
        self.window
    }

    pub(super) fn rows(&self) -> &[WaitingRow] {
        &self.rows
    }

    /// Shows `rows` instead, resizing the card where it is.
    pub(super) fn update(
        &mut self,
        conn: &RustConnection,
        rows: Vec<WaitingRow>,
    ) -> anyhow::Result<()> {
        let layout = layout_card(&rows, &self.metrics, &self.typesetter);
        let (size, position) = frame(&layout, &self.metrics, self.place)?;
        conn.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .x(position.x)
                .y(position.y)
                .width(u32::from(size.width_px))
                .height(u32::from(size.height_px)),
        )?;
        self.position = position;
        self.canvas = Canvas::new(layout.width_px, layout.height_px);
        self.layout = layout;
        self.rows = rows;
        self.hovered_row = None;
        self.pressed_row = None;
        self.draw(conn)
    }

    pub(super) fn close(self, conn: &RustConnection) -> anyhow::Result<()> {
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
    ) -> anyhow::Result<Option<CardInput>> {
        match event {
            Event::Expose(expose) if expose.count == 0 => self.upload(conn)?,
            Event::EnterNotify(enter) => {
                self.hover(conn, self.row_at(enter.root_x, enter.root_y))?;
                return Ok(Some(CardInput::Crossed { is_inside: true }));
            }
            Event::LeaveNotify(_) => {
                self.pressed_row = None;
                self.hover(conn, None)?;
                return Ok(Some(CardInput::Crossed { is_inside: false }));
            }
            Event::MotionNotify(motion) => {
                self.hover(conn, self.row_at(motion.root_x, motion.root_y))?;
            }
            Event::ButtonPress(press) if press.detail == BUTTON_LEFT => {
                self.pressed_row = self.row_at(press.root_x, press.root_y);
            }
            Event::ButtonRelease(release) if release.detail == BUTTON_LEFT => {
                let row = self.row_at(release.root_x, release.root_y);
                if let Some(row) = row.filter(|row| self.pressed_row.take() == Some(*row)) {
                    return Ok(Some(CardInput::Chosen {
                        row,
                        time_ms: release.time,
                    }));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn hover(&mut self, conn: &RustConnection, row: Option<usize>) -> anyhow::Result<()> {
        if self.hovered_row != row {
            self.hovered_row = row;
            self.draw(conn)?;
        }
        Ok(())
    }

    fn row_at(&self, root_x: i16, root_y: i16) -> Option<usize> {
        let point = (
            usize::try_from(i32::from(root_x) - self.position.x).ok()?,
            usize::try_from(i32::from(root_y) - self.position.y).ok()?,
        );
        self.layout.row_at(point)
    }

    fn draw(&mut self, conn: &RustConnection) -> anyhow::Result<()> {
        self.canvas.clear();
        paint::paint(
            &mut self.canvas,
            (&self.rows, self.hovered_row),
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

/// The card's window size and where it opens beside Clawd.
fn frame(
    layout: &CardLayout,
    metrics: &MenuMetrics,
    place: CardPlace,
) -> anyhow::Result<(FrameSize, WindowPosition)> {
    let size = FrameSize {
        width_px: u16::try_from(layout.width_px)?,
        height_px: u16::try_from(layout.height_px)?,
    };
    let position = card_position(
        place.pet,
        place.monitor,
        (u32::from(size.width_px), u32::from(size.height_px)),
        u32::try_from(metrics.chrome.pixel_px)?,
    );
    Ok((size, position))
}
