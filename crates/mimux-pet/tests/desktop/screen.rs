//! Desktop helpers that read the X server: monitors and displays, windows, pixels, Clawd's
//! body, and settled geometry.

use std::time::{Duration, Instant};

use anyhow::Context;
use x11rb::{
    CURRENT_TIME, NONE,
    errors::ReplyError,
    protocol::{
        ErrorKind,
        randr::{ConnectionExt as _, Crtc, GetCrtcInfoReply, Mode, MonitorInfo, Output, SetConfig},
        xproto::{AtomEnum, ConnectionExt as _, GetGeometryReply, ImageFormat, MapState, Window},
    },
};

use super::{BODY_PIXELS, Desktop, LEFT_MONITOR, RIGHT_MONITOR, TestMonitor, wait_for};

/// The usage widget's height at some of its sizes while it shows one account's message in either
/// look: the message's line inside the panel's padding and border.
const MESSAGE_HEIGHTS_PX: [(u16, u32); 4] = [(100, 32), (150, 50), (200, 64), (300, 96)];
/// How long a window holds still before it counts as settled.
const SETTLE_TIME: Duration = Duration::from_millis(300);

impl Desktop {
    pub(super) fn with_monitors() -> anyhow::Result<Self> {
        let mut desktop = Self::with_screen("2304x1024x24", Some("0 776\n"), None)?;
        wait_for("pet starts before monitor setup", || {
            desktop.window(b"Clawd")
        })?;
        desktop.set_monitors(&[LEFT_MONITOR, RIGHT_MONITOR])?;
        assert_eq!(
            desktop
                .conn
                .randr_get_monitors(desktop.root, true)?
                .reply()?
                .monitors
                .len(),
            2
        );
        desktop.restart()?;
        Ok(desktop)
    }

    /// Replaces the server's monitors without telling clients, as if they changed while Clawd
    /// was not running. The primary monitor holds the screen's output.
    pub(super) fn set_monitors(&self, monitors: &[TestMonitor]) -> anyhow::Result<()> {
        let outputs = self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?
            .outputs;
        // Xvfb refuses to redefine a monitor that holds an output, so every monitor is replaced.
        // The server's own monitor cannot be deleted; it gives way to the one claiming its output.
        for monitor in self
            .conn
            .randr_get_monitors(self.root, false)?
            .reply()?
            .monitors
        {
            if !monitor.automatic {
                self.conn
                    .randr_delete_monitor(self.root, monitor.name)?
                    .check()?;
            }
        }
        for monitor in monitors {
            let name = self.conn.intern_atom(false, monitor.name)?.reply()?.atom;
            self.conn
                .randr_set_monitor(
                    self.root,
                    MonitorInfo {
                        name,
                        primary: monitor.is_primary,
                        automatic: false,
                        x: monitor.x,
                        y: monitor.y,
                        width: monitor.width,
                        height: monitor.height,
                        width_in_millimeters: 300,
                        height_in_millimeters: 200,
                        outputs: if monitor.is_primary {
                            outputs.clone()
                        } else {
                            Vec::new()
                        },
                    },
                )?
                .check()
                .with_context(|| {
                    format!(
                        "could not set monitor {}",
                        String::from_utf8_lossy(monitor.name)
                    )
                })?;
        }
        Ok(())
    }

    /// Sends clients the change events a monitor joining or leaving sends. Xvfb sends none for
    /// `set_monitors`, but does when the primary output changes.
    pub(super) fn announce_monitors(&self) -> anyhow::Result<()> {
        let output = self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?
            .outputs[0];
        let primary = self
            .conn
            .randr_get_output_primary(self.root)?
            .reply()?
            .output;
        self.conn
            .randr_set_output_primary(self.root, if primary == output { NONE } else { output })?
            .check()?;
        Ok(())
    }

    /// Turns every display off, as a server does while they all sleep: each CRTC stops driving
    /// its outputs. Returns what each drove, for `turn_displays_on`.
    pub(super) fn turn_displays_off(&self) -> anyhow::Result<Vec<(Crtc, GetCrtcInfoReply)>> {
        let resources = self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?;
        let mut lit = Vec::new();
        for crtc in resources.crtcs {
            let info = self
                .conn
                .randr_get_crtc_info(crtc, resources.config_timestamp)?
                .reply()?;
            if info.mode == NONE {
                continue;
            }
            self.set_crtc(crtc, &info, NONE, &[])?;
            lit.push((crtc, info));
        }
        anyhow::ensure!(!lit.is_empty(), "the server lit no display to turn off");
        Ok(lit)
    }

    /// Wakes the displays `turn_displays_off` turned off.
    pub(super) fn turn_displays_on(&self, lit: &[(Crtc, GetCrtcInfoReply)]) -> anyhow::Result<()> {
        for (crtc, info) in lit {
            self.set_crtc(*crtc, info, info.mode, &info.outputs)?;
        }
        Ok(())
    }

    pub(super) fn set_crtc(
        &self,
        crtc: Crtc,
        info: &GetCrtcInfoReply,
        mode: Mode,
        outputs: &[Output],
    ) -> anyhow::Result<()> {
        let config_timestamp = self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?
            .config_timestamp;
        let status = self
            .conn
            .randr_set_crtc_config(
                crtc,
                CURRENT_TIME,
                config_timestamp,
                info.x,
                info.y,
                mode,
                info.rotation,
                outputs,
            )?
            .reply()?
            .status;
        anyhow::ensure!(
            status == SetConfig::SUCCESS,
            "could not configure CRTC {crtc}: {status:?}"
        );
        Ok(())
    }

    pub(super) fn window(&self, name: &[u8]) -> anyhow::Result<Option<Window>> {
        self.named_window(name, AtomEnum::WM_NAME.into(), AtomEnum::STRING)
    }

    pub(super) fn gui_window(&self, name: &str) -> anyhow::Result<Option<Window>> {
        let property = self.conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
        self.named_window(name.as_bytes(), property, AtomEnum::ANY)
    }

    pub(super) fn named_window(
        &self,
        name: &[u8],
        property: u32,
        value_type: AtomEnum,
    ) -> anyhow::Result<Option<Window>> {
        for window in self.conn.query_tree(self.root)?.reply()?.children {
            let title = self
                .conn
                .get_property(false, window, property, value_type, 0, 64)?
                .reply();
            let title = match title {
                Ok(title) => title,
                Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Window => {
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            if title.value == name && self.is_visible(window)? {
                return Ok(Some(window));
            }
        }
        Ok(None)
    }

    pub(super) fn is_visible(&self, window: Window) -> anyhow::Result<bool> {
        match self.conn.get_window_attributes(window)?.reply() {
            Ok(attributes) => Ok(attributes.map_state == MapState::VIEWABLE),
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Window => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn pixels(&self, window: Window) -> anyhow::Result<Vec<u8>> {
        self.viewable_pixels(window)?
            .context("the window is not viewable")
    }

    /// The window's pixels, or `None` while it is unmapped or gone, as Clawd is for a moment
    /// whenever he remaps.
    pub(super) fn viewable_pixels(&self, window: Window) -> anyhow::Result<Option<Vec<u8>>> {
        let geometry = match self.conn.get_geometry(window)?.reply() {
            Ok(geometry) => geometry,
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Drawable => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let image = self.conn.get_image(
            ImageFormat::Z_PIXMAP,
            window,
            0,
            0,
            geometry.width,
            geometry.height,
            u32::MAX,
        )?;
        match image.reply() {
            Ok(image) => Ok(Some(image.data)),
            Err(ReplyError::X11Error(error))
                if matches!(error.error_kind, ErrorKind::Match | ErrorKind::Drawable) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn body_center_x(&self, pet: Window) -> anyhow::Result<i32> {
        Ok(self
            .body_center(pet)?
            .context("Clawd has not painted his body")?
            .0)
    }

    pub(super) fn body_center(&self, pet: Window) -> anyhow::Result<Option<(i32, i32)>> {
        Ok(self
            .body_bounds(pet)?
            .map(|(left, right, y)| (i32::midpoint(left, right), y)))
    }

    /// Clawd's body as its left and right screen columns and its middle screen row.
    pub(super) fn body_bounds(&self, pet: Window) -> anyhow::Result<Option<(i32, i32, i32)>> {
        let geometry = self.conn.get_geometry(pet)?.reply()?;
        let Some(pixels) = self.viewable_pixels(pet)? else {
            return Ok(None);
        };
        let mut points = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, pixel)| BODY_PIXELS.contains(pixel))
            .map(|(index, _)| {
                (
                    index % usize::from(geometry.width),
                    index / usize::from(geometry.width),
                )
            });
        let Some((x, y)) = points.next() else {
            return Ok(None);
        };
        let (left, top, right, bottom) =
            points.fold((x, y, x, y), |(left, top, right, bottom), (x, y)| {
                (left.min(x), top.min(y), right.max(x), bottom.max(y))
            });
        Ok(Some((
            i32::from(geometry.x) + i32::try_from(left)?,
            i32::from(geometry.x) + i32::try_from(right)?,
            i32::from(geometry.y) + i32::try_from(usize::midpoint(top, bottom))?,
        )))
    }

    pub(super) fn scaled_frame(
        &self,
        window: Window,
        width: u16,
        height: u16,
        percentage: u16,
    ) -> anyhow::Result<()> {
        wait_for("window displays a scaled frame", || {
            let geometry = self.conn.get_geometry(window)?.reply()?;
            if (u32::from(geometry.width), u32::from(geometry.height))
                != (
                    u32::from(width) * u32::from(percentage) / 100,
                    u32::from(height) * u32::from(percentage) / 100,
                )
            {
                return Ok(None);
            }
            let pixels = self.pixels(window)?;
            let row_pixels = usize::from(geometry.width);
            let percentage = usize::from(percentage);
            let is_scaled = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .all(|(index, pixel)| {
                    let (x, y) = (index % row_pixels, index / row_pixels);
                    let source_x = ((x + 1) * 100 - 1) / percentage;
                    let source_y = ((y + 1) * 100 - 1) / percentage;
                    let source = (source_y * percentage / 100 * row_pixels
                        + source_x * percentage / 100)
                        * 4;
                    *pixel == pixels[source..source + 4]
                });
            Ok((is_scaled && pixels.iter().any(|&byte| byte != 0)).then_some(()))
        })
    }

    /// The usage line's geometry once its text stops changing its width.
    pub(super) fn settled_line(&self, line: Window) -> anyhow::Result<GetGeometryReply> {
        self.settled(line, "the usage line settles on its text")
    }

    /// Clawd's geometry once a drop or a throw has landed him.
    pub(super) fn settled_pet(&self, pet: Window) -> anyhow::Result<GetGeometryReply> {
        self.settled(pet, "Clawd lands and holds still")
    }

    pub(super) fn settled(
        &self,
        window: Window,
        description: &str,
    ) -> anyhow::Result<GetGeometryReply> {
        let bounds =
            |geometry: &GetGeometryReply| (geometry.x, geometry.y, geometry.width, geometry.height);
        let mut previous = self.conn.get_geometry(window)?.reply()?;
        let mut stable_since = Instant::now();
        wait_for(description, || {
            let geometry = self.conn.get_geometry(window)?.reply()?;
            if bounds(&geometry) != bounds(&previous) {
                previous = geometry;
                stable_since = Instant::now();
                return Ok(None);
            }
            Ok((stable_since.elapsed() >= SETTLE_TIME).then_some(geometry))
        })
    }

    /// Waits for the usage widget to take its height at `percentage` and be painted.
    pub(super) fn line_at(&self, line: Window, percentage: u16) -> anyhow::Result<()> {
        let height_px = MESSAGE_HEIGHTS_PX
            .iter()
            .find(|(size, _)| *size == percentage)
            .map(|(_, height_px)| *height_px)
            .context("no message height is known at that size")?;
        wait_for("the usage line takes its size", || {
            let geometry = self.conn.get_geometry(line)?.reply()?;
            Ok((u32::from(geometry.height) == height_px
                && self.pixels(line)?.iter().any(|&byte| byte != 0))
            .then_some(()))
        })
    }

    pub(super) fn assert_line_bounds(
        &self,
        line: Window,
        expected: &GetGeometryReply,
    ) -> anyhow::Result<()> {
        let actual = self.settled_line(line)?;
        assert_eq!(
            (actual.x, actual.y, actual.width, actual.height),
            (expected.x, expected.y, expected.width, expected.height),
        );
        Ok(())
    }

    pub(super) fn assert_bounds(
        &self,
        window: Window,
        expected: &GetGeometryReply,
    ) -> anyhow::Result<()> {
        let actual = self.conn.get_geometry(window)?.reply()?;
        assert_eq!(
            (actual.x, actual.y, actual.width, actual.height),
            (expected.x, expected.y, expected.width, expected.height),
        );
        Ok(())
    }
}
