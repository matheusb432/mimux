//! X11 window hints and shapes Iced does not expose. They are set while the window is still
//! unmapped, because window managers read stacking state and user positions when a window maps.

use std::time::{Duration, Instant};

use anyhow::Context;
use x11rb::{
    CURRENT_TIME,
    connection::{Connection, RequestConnection},
    properties::{WmSizeHints, WmSizeHintsSpecification},
    protocol::{
        Event,
        shape::{self, ConnectionExt as _, SK, SO},
        xproto::{
            Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering,
            ConfigureWindowAux, ConnectionExt as _, EventMask, PropMode, Rectangle, Window,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::{
    place::{PanelSize, Placement, panel_position},
    style,
};

const STATE_NAMES: [&str; 3] = [
    "_NET_WM_STATE_ABOVE",
    "_NET_WM_STATE_SKIP_TASKBAR",
    "_NET_WM_STATE_SKIP_PAGER",
];
const STATE_COUNT_MAX: u32 = 64;
const ACTIVATION_SOURCE_PAGER: u32 = 2;
/// The property a panel touches to learn the X server's time.
const SERVER_TIME_PROPERTY: &str = "_MIMUX_PET_SERVER_TIME";
/// The X server stamps the touch at once; past this, the panel goes without the time.
const SERVER_TIME_WAIT_MAX: Duration = Duration::from_millis(500);
const SERVER_TIME_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// A panel's X11 window, with the one connection that sets what Iced does not.
pub struct X11Window {
    connection: RustConnection,
    root: Window,
    window: Window,
    active_window_atom: Atom,
}

impl X11Window {
    pub fn connect(window: Window) -> anyhow::Result<Self> {
        let (connection, screen_index) =
            x11rb::connect(None).context("could not connect to the X server")?;
        let root = connection
            .setup()
            .roots
            .get(screen_index)
            .context("the X server has no such screen")?
            .root;
        let active_window_atom = atom(&connection, "_NET_ACTIVE_WINDOW")?;
        Ok(Self {
            connection,
            root,
            window,
            active_window_atom,
        })
    }

    /// Keeps the unmapped window above others and out of the taskbar, then fits it.
    pub fn prepare(
        &self,
        placement: Option<Placement>,
        layout_width_px: f32,
    ) -> anyhow::Result<()> {
        let connection = &self.connection;
        let state_atom = atom(connection, "_NET_WM_STATE")?;
        let mut states: Vec<u32> = connection
            .get_property(
                false,
                self.window,
                state_atom,
                AtomEnum::ATOM,
                0,
                STATE_COUNT_MAX,
            )?
            .reply()?
            .value32()
            .into_iter()
            .flatten()
            .collect();
        for name in STATE_NAMES {
            let state = atom(connection, name)?;
            if !states.contains(&state) {
                states.push(state);
            }
        }
        connection
            .change_property32(
                PropMode::REPLACE,
                self.window,
                state_atom,
                AtomEnum::ATOM,
                &states,
            )?
            .check()?;
        self.fit(placement, layout_width_px)
    }

    /// Pins the window where `placement` puts a window of its current size and cuts away the
    /// corner above the block's far side. `layout_width_px` is the width the panel lays out in, so
    /// the cut scales with the window.
    pub fn fit(&self, placement: Option<Placement>, layout_width_px: f32) -> anyhow::Result<()> {
        let connection = &self.connection;
        let geometry = connection.get_geometry(self.window)?.reply()?;
        if let Some(placement) = placement {
            let (x, y) = panel_position(
                placement,
                PanelSize {
                    width_px: u32::from(geometry.width),
                    height_px: u32::from(geometry.height),
                },
            );
            let mut hints = WmSizeHints::get_normal_hints(connection, self.window)?
                .reply()?
                .unwrap_or_default();
            hints.position = Some((WmSizeHintsSpecification::UserSpecified, x, y));
            hints.set_normal_hints(connection, self.window)?.check()?;
            connection
                .configure_window(self.window, &ConfigureWindowAux::new().x(x).y(y))?
                .check()?;
        }
        if connection
            .extension_information(shape::X11_EXTENSION_NAME)?
            .is_some()
        {
            let cut = BlockCut::at(geometry.width, layout_width_px);
            connection
                .shape_rectangles(
                    SO::SET,
                    SK::BOUNDING,
                    ClipOrdering::UNSORTED,
                    self.window,
                    0,
                    0,
                    &block_rectangles(geometry.width, geometry.height, cut),
                )?
                .check()?;
        }
        Ok(())
    }

    /// Asks the window manager to focus the mapped window. The pet opens panels on the user's
    /// click, so it asks as a pager does: window managers refuse an application's own request that
    /// carries no fresh user timestamp.
    pub fn activate(&self) -> anyhow::Result<()> {
        let request = ClientMessageEvent::new(
            32,
            self.window,
            self.active_window_atom,
            [ACTIVATION_SOURCE_PAGER, CURRENT_TIME, 0, 0, 0],
        );
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                request,
            )?
            .check()?;
        Ok(())
    }
}

impl X11Window {
    /// The X server's time now, which stamps a launch the user's click in this window asked for:
    /// Iced keeps the click's own time to itself. The panel touches a property of its window and
    /// reads the time of the change.
    pub fn server_time(&self) -> anyhow::Result<u32> {
        let connection = &self.connection;
        let property = atom(connection, SERVER_TIME_PROPERTY)?;
        connection
            .change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        connection
            .change_property8(
                PropMode::APPEND,
                self.window,
                property,
                AtomEnum::STRING,
                &[],
            )?
            .check()?;
        let deadline = Instant::now() + SERVER_TIME_WAIT_MAX;
        while Instant::now() < deadline {
            match connection.poll_for_event()? {
                Some(Event::PropertyNotify(change)) if change.atom == property => {
                    return Ok(change.time);
                }
                Some(_) => {}
                None => std::thread::sleep(SERVER_TIME_POLL_INTERVAL),
            }
        }
        anyhow::bail!("the X server did not stamp the property change in time")
    }
}

/// The corner the window's shape cuts above a block's far side, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BlockCut {
    width_px: u16,
    height_px: u16,
}

impl BlockCut {
    /// The cut at the scale the window shows its layout at.
    fn at(window_width_px: u16, layout_width_px: f32) -> Self {
        if layout_width_px <= 0.0 {
            return Self {
                width_px: 0,
                height_px: 0,
            };
        }
        let scale = f32::from(window_width_px) / layout_width_px;
        let limit_px = f32::from(window_width_px / 4);
        Self {
            width_px: scaled_px(style::BLOCK_SIDE_PX * scale, limit_px),
            height_px: scaled_px(style::BLOCK_BASE_PX * scale, limit_px),
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the cut is a few pixels, rounded and clamped to the window"
)]
fn scaled_px(length_px: f32, limit_px: f32) -> u16 {
    length_px.round().clamp(0.0, limit_px) as u16
}

/// The window minus `cut` at its top-left corner.
fn block_rectangles(width_px: u16, height_px: u16, cut: BlockCut) -> Vec<Rectangle> {
    let cut_height_px = cut.height_px.min(height_px.saturating_sub(1));
    let cut_width_px = cut.width_px.min(width_px.saturating_sub(1));
    [
        Rectangle {
            x: i16::try_from(cut_width_px).unwrap_or(i16::MAX),
            y: 0,
            width: width_px - cut_width_px,
            height: cut_height_px,
        },
        Rectangle {
            x: 0,
            y: i16::try_from(cut_height_px).unwrap_or(i16::MAX),
            width: width_px,
            height: height_px - cut_height_px,
        },
    ]
    .into_iter()
    .filter(|rectangle| rectangle.width > 0 && rectangle.height > 0)
    .collect()
}

fn atom(connection: &RustConnection, name: &str) -> anyhow::Result<Atom> {
    Ok(connection
        .intern_atom(false, name.as_bytes())?
        .reply()?
        .atom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_window_omits_only_the_corner_above_its_far_side() {
        let rectangles = block_rectangles(
            100,
            40,
            BlockCut {
                width_px: 6,
                height_px: 3,
            },
        );

        let area: u32 = rectangles
            .iter()
            .map(|rectangle| u32::from(rectangle.width) * u32::from(rectangle.height))
            .sum();
        assert_eq!(area, 100 * 40 - 6 * 3);
        assert!(
            rectangles
                .iter()
                .all(|rectangle| rectangle.x != 0 || rectangle.y >= 3)
        );
    }

    #[test]
    fn the_cut_follows_the_windows_scale() {
        let cut = |window_width_px| BlockCut::at(window_width_px, 480.0);

        assert_eq!(
            cut(480),
            BlockCut {
                width_px: 6,
                height_px: 3
            }
        );
        assert_eq!(
            cut(960),
            BlockCut {
                width_px: 12,
                height_px: 6
            }
        );
        assert_eq!(
            cut(8),
            BlockCut {
                width_px: 0,
                height_px: 0
            }
        );
    }

    #[test]
    fn a_tiny_window_keeps_its_body() {
        let rectangles = block_rectangles(
            4,
            2,
            BlockCut {
                width_px: 6,
                height_px: 3,
            },
        );

        assert!(rectangles.iter().any(|rectangle| rectangle.width == 4));
    }
}
