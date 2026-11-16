//! Desktop helpers that drive the pointer and keyboard through xdotool: pointing, dragging,
//! dropping, and Clawd's menu.

use std::{process::Command, time::Duration};

use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};

use super::{Desktop, MENU_ROW_HEIGHT_PX, MENU_RULE_PX, MENU_TEXT_PIXEL, poll_until, wait_for};

/// How long a right click gets to open the menu before it is clicked again.
const MENU_OPEN_TIMEOUT: Duration = Duration::from_secs(1);
const MENU_CLICK_ATTEMPTS_MAX: usize = 4;

impl Desktop {
    pub(super) fn input(&self, arguments: &[&str]) -> anyhow::Result<()> {
        let output = Command::new("xdotool")
            .env("DISPLAY", &self.display)
            .env_remove("WAYLAND_DISPLAY")
            .args(arguments)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "xdotool failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    pub(super) fn point_at_pet(&self, window: Window) -> anyhow::Result<()> {
        wait_for("pet has a clickable body", || {
            let Some((x, y)) = self.body_center(window)? else {
                return Ok(None);
            };
            self.input(&["mousemove", &x.to_string(), &y.to_string()])?;
            Ok((self.conn.query_pointer(self.root)?.reply()?.child == window).then_some(()))
        })
    }

    pub(super) fn point_at_widget(&self, window: Window) -> anyhow::Result<()> {
        let geometry = self.conn.get_geometry(window)?.reply()?;
        self.input(&[
            "mousemove",
            "--window",
            &window.to_string(),
            &(geometry.width - 24).to_string(),
            "20",
        ])
    }

    pub(super) fn drag_by(&self, x_px: i32, y_px: i32) -> anyhow::Result<()> {
        self.input(&[
            "mousedown",
            "1",
            "mousemove_relative",
            "--",
            &x_px.to_string(),
            &y_px.to_string(),
            "mouseup",
            "1",
        ])
    }

    pub(super) fn hold_drag_by(&self, x_px: i32, y_px: i32) -> anyhow::Result<()> {
        self.input(&[
            "mousedown",
            "1",
            "mousemove_relative",
            "--",
            &x_px.to_string(),
            &y_px.to_string(),
        ])
    }

    /// Releases a held drag after a pause, so Clawd drops instead of flying off with the speed of
    /// the last motion.
    pub(super) fn release_held_drag(&self) -> anyhow::Result<()> {
        self.input(&["sleep", "0.12", "mouseup", "1"])
    }

    pub(super) fn drop_at(&self, pet: Window, x: i32, y: i32) -> anyhow::Result<()> {
        self.point_at_pet(pet)?;
        self.input(&[
            "mousedown",
            "1",
            "mousemove",
            &x.to_string(),
            &y.to_string(),
            "sleep",
            "0.12",
            "mouseup",
            "1",
        ])
    }

    /// Right-clicks `window` until its menu opens. Moving and clicking in one run leaves no gap
    /// for Clawd to move away, and a click that still misses him is retried.
    pub(super) fn open_menu(&self, window: Window) -> anyhow::Result<Window> {
        for _ in 0..MENU_CLICK_ATTEMPTS_MAX {
            let (x, y) = self.menu_point(window)?;
            self.input(&["mousemove", &x.to_string(), &y.to_string(), "click", "3"])?;
            if let Some(menu) = poll_until(MENU_OPEN_TIMEOUT, || self.menu_ready())? {
                return Ok(menu);
            }
        }
        anyhow::bail!("timed out: right click opens menu")
    }

    /// Where a right click opens `window`'s menu: Clawd's body, or inside the usage line's right
    /// end.
    pub(super) fn menu_point(&self, window: Window) -> anyhow::Result<(i32, i32)> {
        let title = self
            .conn
            .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64)?
            .reply()?;
        if title.value == b"Clawd" {
            return wait_for("pet has a clickable body", || self.body_center(window));
        }
        let geometry = self.conn.get_geometry(window)?.reply()?;
        Ok((
            i32::from(geometry.x) + i32::from(geometry.width) - 24,
            i32::from(geometry.y) + 20,
        ))
    }

    pub(super) fn menu_ready(&self) -> anyhow::Result<Option<Window>> {
        let Some(window) = self.window(b"Clawd actions")? else {
            return Ok(None);
        };
        let Some(pixels) = self.viewable_pixels(window)? else {
            return Ok(None);
        };
        Ok(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == MENU_TEXT_PIXEL)
            .then_some(window))
    }

    pub(super) fn menu_key(&self, key: &str) -> anyhow::Result<()> {
        self.input(&["key", key])?;
        wait_for("menu closes", || {
            Ok(self.window(b"Clawd actions")?.is_none().then_some(()))
        })
    }

    pub(super) fn focus_menu_row(&self, row: usize) -> anyhow::Result<()> {
        self.input(&["key", "Home"])?;
        for _ in 0..row {
            self.input(&["key", "Down"])?;
        }
        Ok(())
    }

    pub(super) fn menu_row(&self, window: Window, row: usize) -> anyhow::Result<()> {
        self.open_menu(window)?;
        self.focus_menu_row(row)?;
        self.menu_key("Return")
    }

    /// Points at Clawd's body left of the open menu, which opens rightward from the pointer.
    pub(super) fn point_at_pet_beside(&self, pet: Window, menu: Window) -> anyhow::Result<()> {
        let menu_x = i32::from(self.conn.get_geometry(menu)?.reply()?.x);
        wait_for("pointer rests on Clawd beside the menu", || {
            let Some((left, _, y)) = self.body_bounds(pet)? else {
                return Ok(None);
            };
            let x = left + 3;
            if x >= menu_x {
                return Ok(None);
            }
            self.input(&["mousemove", &x.to_string(), &y.to_string()])?;
            Ok((self.conn.query_pointer(self.root)?.reply()?.child == pet).then_some(()))
        })
    }

    /// Drags the attached tag until it detaches. The tag follows Clawd, who can walk off between
    /// finding it and pressing it, so a drag that misses is retried.
    pub(super) fn drag_attached_tag(
        &self,
        widget: Window,
        x_px: i32,
        y_px: i32,
    ) -> anyhow::Result<()> {
        let free = serde_json::json!("free");
        for _ in 0..MENU_CLICK_ATTEMPTS_MAX {
            self.point_at_widget(widget)?;
            self.drag_by(x_px, y_px)?;
            let is_detached = poll_until(MENU_OPEN_TIMEOUT, || {
                Ok(
                    (self.published_value("usageAttachment")?.as_ref() == Some(&free))
                        .then_some(()),
                )
            })?;
            if is_detached.is_some() {
                return Ok(());
            }
        }
        anyhow::bail!("timed out: dragging the attached tag detaches it")
    }

    /// Drags the line past the bottom-right corner, its centre still on the screen, then `show`
    /// fits it back on its monitor.
    pub(super) fn drag_line_off_screen_and_show(&self, widget: Window) -> anyhow::Result<()> {
        let geometry = self.conn.get_geometry(widget)?.reply()?;
        let grip = (geometry.width - 24, geometry.height / 2 + 4);
        self.input(&[
            "mousemove",
            "--window",
            &widget.to_string(),
            &grip.0.to_string(),
            &grip.1.to_string(),
        ])?;
        self.input(&["mousedown", "1", "mousemove", "1023", "767", "mouseup", "1"])?;
        let dragged = (1023 - i16::try_from(grip.0)?, 767 - i16::try_from(grip.1)?);
        wait_for("widget is dragged beyond the screen edge", || {
            let geometry = self.conn.get_geometry(widget)?.reply()?;
            Ok(((geometry.x, geometry.y) == dragged).then_some(()))
        })?;
        self.show()?;
        wait_for("show fits the line back on its monitor", || {
            let geometry = self.conn.get_geometry(widget)?.reply()?;
            Ok(((geometry.x, geometry.y)
                == (
                    1024 - i16::try_from(geometry.width)?,
                    768 - i16::try_from(geometry.height)?,
                ))
                .then_some(()))
        })?;
        Ok(())
    }

    pub(super) fn quit_through_the_menu(&self, pet: Window) -> anyhow::Result<()> {
        self.open_menu(pet)?;
        self.input(&["key", "End"])?;
        self.menu_key("Return")?;
        wait_for("detached pet quits", || {
            Ok(self.window(b"Clawd")?.is_none().then_some(()))
        })
    }

    /// Waits until the menu lists `count` waiting sessions above its rows of a quiet desk, whose
    /// height is `plain_height`.
    pub(super) fn wait_for_session_rows(
        &self,
        pet: Window,
        plain_height: u16,
        count: u16,
    ) -> anyhow::Result<()> {
        wait_for("the menu lists the waiting sessions", || {
            let menu = self.open_menu(pet)?;
            let height = self.conn.get_geometry(menu)?.reply()?.height;
            self.menu_key("Escape")?;
            Ok((height == plain_height + count * MENU_ROW_HEIGHT_PX + MENU_RULE_PX).then_some(()))
        })
    }

    pub(super) fn menu_height(&self, pet: Window) -> anyhow::Result<u16> {
        let menu = self.open_menu(pet)?;
        let height = self.conn.get_geometry(menu)?.reply()?.height;
        self.menu_key("Escape")?;
        Ok(height)
    }
}
