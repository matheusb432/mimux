#![cfg(target_os = "linux")]

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    ops::Range,
    os::unix::{net::UnixDatagram, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::Context;
use tempfile::TempDir;
use x11rb::{
    NONE,
    connection::Connection,
    errors::ReplyError,
    protocol::{
        ErrorKind, Event,
        randr::{ConnectionExt as _, MonitorInfo},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
            GetGeometryReply, ImageFormat, InputFocus, MapState, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
};

#[path = "support/server.rs"]
mod server;
#[path = "support/tray.rs"]
mod tray;

use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use mimux_models::{
    agents::{
        AgentCacheTtl, AgentContextTokens, AgentEvent, AgentPromptCache, AgentQuestion,
        AgentQuestions, AgentStatusLine, AgentStep, AgentText, AgentTime, AgentToolName,
    },
    claude_usage::ClaudeAccountName,
};
use mimux_wire::usage_display::AccountVisibility;
use server::MimuxServer;

/// The menu's text color as a depth-32 window stores it, blue first.
const MENU_TEXT_PIXEL: [u8; 3] = [0xe4, 0xeb, 0xf6];
/// The muted color a session row's project is written in, blue first.
const MUTED_TEXT_PIXEL: [u8; 3] = [0x94, 0x9d, 0xb2];
/// Rows of both menus while nobody is asking, in the order the keyboard reaches them.
const ROW_SETTINGS: usize = 1;
const ROW_BOTH: usize = 2;
const ROW_PET: usize = 3;
const ROW_USAGE_LINE: usize = 4;
/// The menu's row height, the space above its first row, and the rule between groups, at 100%.
/// Above the first row sit the block's lit edge and the status strip's two lines, sessions and
/// the one unnamed account these desktops track.
const MENU_ROW_HEIGHT_PX: u16 = 28;
const MENU_TOP_PX: u16 = 63;
const MENU_RULE_PX: u16 = 7;
/// The card's first row at 100%, below the block's lit edge and its one-line heading.
const CARD_FIRST_ROW_TOP_PX: u16 = 41;
const CARD_TITLE: &[u8] = b"Clawd waiting sessions";
/// The stand-in that runs in place of mimux-gui and records each launch's process, startup ID,
/// and arguments beside itself. Like a launch that finds no mimux-gui window and becomes it, the
/// run that takes the hold file keeps running, for at most 30 seconds, until its held file goes.
const GUI_STAND_IN: &str = r#"#!/bin/sh
printf '%s\t%s\t%s\n' "$$" "$DESKTOP_STARTUP_ID" "$*" >> "$0.launches"
mv "$0.hold" "$0.held.$$" 2>/dev/null || exit 0
i=0
while [ -e "$0.held.$$" ] && [ "$i" -lt 300 ]; do sleep 0.1; i=$((i + 1)); done
"#;
const GUI_STAND_IN_NAME: &str = "mimux-gui";
/// The stand-in that runs in place of `systemctl` on every pet's `PATH`, so no test reaches the
/// user's service manager: it records each call beside itself and reports the Mimux service
/// registered and stopped.
const SYSTEMCTL_STAND_IN: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.calls"
case "$2" in
  status) exit 3 ;;
esac
"#;
/// Where the stand-ins on the pet's `PATH` live, in the desktop's directory.
const STAND_IN_DIRECTORY_NAME: &str = "stand-in-bin";
const STARTUP_BEGIN_ATOM: &[u8] = b"_NET_STARTUP_INFO_BEGIN";
const STARTUP_CONTINUATION_ATOM: &[u8] = b"_NET_STARTUP_INFO";
/// Requests the settings window sends Clawd's control socket.
const FLOOR_BOTTOM: &str = r#"{"request":"floor-bottom"}"#;
const CHOOSE_FLOOR: &str = r#"{"request":"choose-floor"}"#;
const WALK_SCREEN: &str = r#"{"request":"walk-screen"}"#;
const CHOOSE_WALK_RANGE: &str = r#"{"request":"choose-walk-range"}"#;
const RESET_PET_POSITION: &str = r#"{"request":"reset-pet-position"}"#;
const RESET_USAGE_POSITION: &str = r#"{"request":"reset-usage-position"}"#;
const ATTACH_USAGE: &str = r#"{"request":"set-usage-attachment","attachment":"pet-feet"}"#;
/// Where the settings window's first Size key, 50%, sits inside it at 100%: past its frame, the
/// rail, and the label column, and below its title bar, Clawd's preview, and the On screen row.
const SETTINGS_HALF_SIZE_POINT: (i32, i32) = (382, 220);
/// The usage widget's height at some of its sizes while it shows one account's message in either
/// look: the message's line inside the panel's padding and border.
const MESSAGE_HEIGHTS_PX: [(u16, u32); 4] = [(100, 32), (150, 50), (200, 64), (300, 96)];
/// How long a window holds still before it counts as settled.
const SETTLE_TIME: Duration = Duration::from_millis(300);
const WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Past the server link's longest wait between attempts on a lost server, and the idle timeout
/// that tells it a server stopped without closing its streams.
const RECONNECT_TIMEOUT: Duration = Duration::from_secs(12);
/// How long a right click gets to open the menu before it is clicked again.
const MENU_OPEN_TIMEOUT: Duration = Duration::from_secs(1);
const MENU_CLICK_ATTEMPTS_MAX: usize = 4;
const BODY_PIXELS: [[u8; 4]; 2] = [[0x57, 0x77, 0xd7, 255], [0x50, 0x6e, 0xcc, 255]];
const CLASSIC_BODY_PIXEL: [u8; 4] = [0x57, 0x77, 0xd7, 255];
const DONE_BADGE_PIXEL: [u8; 4] = [0xa1, 0xe3, 0xa6, 255];
/// The sand of the hourglass a cooling session wears in the dashboard, blue first.
const HOURGLASS_SAND_PIXEL: [u8; 3] = [0xdc, 0xe0, 0xf5];
/// The lost-server strip's edge, as the X server stores it (BGR).
const STRIP_EDGE_PIXEL: [u8; 3] = [0x87, 0xb3, 0xfa];
/// A raised key's face and a key pressed down in clay.
const RAISED_KEY_PIXEL: [u8; 3] = [0x2c, 0x30, 0x3d];
const CLAY_KEY_PIXEL: [u8; 3] = [0x57, 0x77, 0xd7];
/// The plug at the end of the cord Clawd trails while the server is lost.
const PLUG_PIXEL: [u8; 3] = [0xc7, 0xbd, 0xb9];
/// A column through the strip's edge, past the panel block's far side and the panel's margin.
const STRIP_EDGE_X: usize = 25;
/// The strip's head: its padding and the row holding its keys.
const STRIP_HEAD_HEIGHT_PX: usize = 38;
/// The dashboard's margin, and the Open key at the right end of each row within it.
const DASHBOARD_MARGIN_PX: usize = 18;
const OPEN_KEY_WIDTH_PX: usize = 40;
/// Below the dashboard's title.
const DASHBOARD_BODY_TOP_PX: usize = 46;

/// The two monitors `Desktop::with_monitors` starts with: a primary one and a taller one on its
/// right.
const LEFT_MONITOR: TestMonitor = TestMonitor {
    name: b"left",
    is_primary: true,
    x: 0,
    y: 128,
    width: 1024,
    height: 768,
};
const RIGHT_MONITOR: TestMonitor = TestMonitor {
    name: b"right",
    is_primary: false,
    x: 1024,
    y: 0,
    width: 1280,
    height: 1024,
};

struct TestMonitor {
    name: &'static [u8],
    is_primary: bool,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Desktop {
    pet: Process,
    /// The pet's `PATH`, its stand-ins first.
    path: OsString,
    mimux: MimuxServer,
    conn: RustConnection,
    root: Window,
    display: String,
    directory: TempDir,
    _server: Process,
}

impl Desktop {
    fn new() -> anyhow::Result<Self> {
        Self::with_placement(None, None)
    }

    fn with_monitors() -> anyhow::Result<Self> {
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
    fn set_monitors(&self, monitors: &[TestMonitor]) -> anyhow::Result<()> {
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
    fn announce_monitors(&self) -> anyhow::Result<()> {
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

    fn with_placement(
        pet_position: Option<&str>,
        widget_placement: Option<&str>,
    ) -> anyhow::Result<Self> {
        Self::with_screen("1024x768x24", pet_position, widget_placement)
    }

    fn with_screen(
        screen: &str,
        pet_position: Option<&str>,
        widget_placement: Option<&str>,
    ) -> anyhow::Result<Self> {
        let directory = tempfile::tempdir()?;
        let display_path = directory.path().join("display");
        let server = Process(
            Command::new("Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    screen,
                    "-nolisten",
                    "tcp",
                    "-noreset",
                ])
                .stdout(File::create(&display_path)?)
                .stderr(Stdio::null())
                .spawn()
                .context("desktop tests require Xvfb")?,
        );
        let display = wait_for("isolated X display", || {
            let number = fs::read_to_string(&display_path)?;
            Ok(number
                .trim()
                .parse::<u32>()
                .ok()
                .map(|number| format!(":{number}")))
        })?;
        let (conn, screen) = x11rb::connect(Some(&display))?;
        let root = conn.setup().roots[screen].root;
        let mimux = MimuxServer::start(directory.path())?;
        write_stand_in(&directory.path().join(GUI_STAND_IN_NAME), GUI_STAND_IN)?;
        let stand_ins = directory.path().join(STAND_IN_DIRECTORY_NAME);
        fs::create_dir_all(&stand_ins)?;
        write_stand_in(&stand_ins.join("systemctl"), SYSTEMCTL_STAND_IN)?;
        mimux.report("garden", AgentEvent::PromptSubmitted)?;
        mimux.report("garden", tool_started("WebFetch")?)?;
        let state = directory.path().join("mimux-pet");
        fs::create_dir_all(&state)?;
        if let Some(position) = pet_position {
            fs::write(state.join("desk-position"), position)?;
        }
        if let Some(placement) = widget_placement {
            fs::write(state.join("desk-usage.json"), placement)?;
        }
        let path = stand_in_path(directory.path())?;
        let pet = spawn_pet(&display, directory.path(), &path, mimux.port())?;
        Ok(Self {
            pet,
            path,
            mimux,
            conn,
            root,
            display,
            directory,
            _server: server,
        })
    }

    fn window(&self, name: &[u8]) -> anyhow::Result<Option<Window>> {
        for window in self.conn.query_tree(self.root)?.reply()?.children {
            let title = self
                .conn
                .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64)?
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

    fn is_visible(&self, window: Window) -> anyhow::Result<bool> {
        match self.conn.get_window_attributes(window)?.reply() {
            Ok(attributes) => Ok(attributes.map_state == MapState::VIEWABLE),
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Window => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn input(&self, arguments: &[&str]) -> anyhow::Result<()> {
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

    fn pixels(&self, window: Window) -> anyhow::Result<Vec<u8>> {
        self.viewable_pixels(window)?
            .context("the window is not viewable")
    }

    /// The window's pixels, or `None` while it is unmapped or gone, as Clawd is for a moment
    /// whenever he remaps.
    fn viewable_pixels(&self, window: Window) -> anyhow::Result<Option<Vec<u8>>> {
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

    fn point_at_pet(&self, window: Window) -> anyhow::Result<()> {
        wait_for("pet has a clickable body", || {
            let Some((x, y)) = self.body_center(window)? else {
                return Ok(None);
            };
            self.input(&["mousemove", &x.to_string(), &y.to_string()])?;
            Ok((self.conn.query_pointer(self.root)?.reply()?.child == window).then_some(()))
        })
    }

    fn point_at_widget(&self, window: Window) -> anyhow::Result<()> {
        let geometry = self.conn.get_geometry(window)?.reply()?;
        self.input(&[
            "mousemove",
            "--window",
            &window.to_string(),
            &(geometry.width - 24).to_string(),
            "20",
        ])
    }

    fn drag_by(&self, x_px: i32, y_px: i32) -> anyhow::Result<()> {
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

    fn hold_drag_by(&self, x_px: i32, y_px: i32) -> anyhow::Result<()> {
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
    fn release_held_drag(&self) -> anyhow::Result<()> {
        self.input(&["sleep", "0.12", "mouseup", "1"])
    }

    fn drop_at(&self, pet: Window, x: i32, y: i32) -> anyhow::Result<()> {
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
    fn open_menu(&self, window: Window) -> anyhow::Result<Window> {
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
    fn menu_point(&self, window: Window) -> anyhow::Result<(i32, i32)> {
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

    fn menu_ready(&self) -> anyhow::Result<Option<Window>> {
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

    fn menu_key(&self, key: &str) -> anyhow::Result<()> {
        self.input(&["key", key])?;
        wait_for("menu closes", || {
            Ok(self.window(b"Clawd actions")?.is_none().then_some(()))
        })
    }

    fn focus_menu_row(&self, row: usize) -> anyhow::Result<()> {
        self.input(&["key", "Home"])?;
        for _ in 0..row {
            self.input(&["key", "Down"])?;
        }
        Ok(())
    }

    fn menu_row(&self, window: Window, row: usize) -> anyhow::Result<()> {
        self.open_menu(window)?;
        self.focus_menu_row(row)?;
        self.menu_key("Return")
    }

    /// Sends `request` to Clawd's control socket, as the settings window does, and waits until
    /// he has carried it out.
    fn request(&self, request: &str) -> anyhow::Result<()> {
        let handled_before = self.requests_handled()?;
        let socket_path = self.directory.path().join("clawd-stage/desk.sock");
        let socket = UnixDatagram::unbound()?;
        wait_for("Clawd takes settings requests", || {
            match socket.send_to(request.as_bytes(), &socket_path) {
                Ok(_) => Ok(Some(())),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    Ok(None)
                }
                Err(error) => Err(error.into()),
            }
        })?;
        wait_for(&format!("Clawd carries out {request}"), || {
            Ok((self.requests_handled()? > handled_before).then_some(()))
        })
    }

    /// How many settings requests the running pet has carried out, as it last published.
    fn requests_handled(&self) -> anyhow::Result<u64> {
        Ok(self
            .published_value("requestsHandled")?
            .and_then(|value| value.as_u64())
            .unwrap_or_default())
    }

    /// The value at `key` of what Clawd last published, or `None` while he publishes nothing.
    fn published_value(&self, key: &str) -> anyhow::Result<Option<serde_json::Value>> {
        let path = self.directory.path().join("clawd-stage/desk-settings.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(None);
        };
        let mut settings: serde_json::Value = serde_json::from_str(&text)?;
        Ok(settings.get_mut(key).map(serde_json::Value::take))
    }

    /// Waits until the settings Clawd publishes for the settings window hold `value` at `key`.
    fn published(&self, key: &str, value: &serde_json::Value) -> anyhow::Result<()> {
        wait_for(&format!("Clawd publishes {key} = {value}"), || {
            Ok((self.published_value(key)?.as_ref() == Some(value)).then_some(()))
        })
    }

    fn choose_floor(&self, floor_y: i32) -> anyhow::Result<()> {
        self.request(CHOOSE_FLOOR)?;
        wait_for("floor picker opens", || {
            self.window(b"Clawd walking bounds")
        })?;
        self.input(&["mousemove", "200", &floor_y.to_string(), "click", "1"])?;
        wait_for("floor selection closes", || {
            Ok(self
                .window(b"Clawd walking bounds")?
                .is_none()
                .then_some(()))
        })
    }

    fn choose_walk_range(&self, from: i32, to: i32) -> anyhow::Result<()> {
        self.request(CHOOSE_WALK_RANGE)?;
        wait_for("range picker opens", || {
            self.window(b"Clawd walking bounds")
        })?;
        self.input(&[
            "mousemove",
            &from.to_string(),
            "300",
            "mousedown",
            "1",
            "mousemove",
            &to.to_string(),
            "300",
            "mouseup",
            "1",
        ])?;
        wait_for("range selection closes", || {
            Ok(self
                .window(b"Clawd walking bounds")?
                .is_none()
                .then_some(()))
        })
    }

    fn body_center_x(&self, pet: Window) -> anyhow::Result<i32> {
        Ok(self
            .body_center(pet)?
            .context("Clawd has not painted his body")?
            .0)
    }

    /// Points at Clawd's body left of the open menu, which opens rightward from the pointer.
    fn point_at_pet_beside(&self, pet: Window, menu: Window) -> anyhow::Result<()> {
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

    fn body_center(&self, pet: Window) -> anyhow::Result<Option<(i32, i32)>> {
        Ok(self
            .body_bounds(pet)?
            .map(|(left, right, y)| (i32::midpoint(left, right), y)))
    }

    /// Clawd's body as its left and right screen columns and its middle screen row.
    fn body_bounds(&self, pet: Window) -> anyhow::Result<Option<(i32, i32, i32)>> {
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

    /// Drags the attached tag until it detaches. The tag follows Clawd, who can walk off between
    /// finding it and pressing it, so a drag that misses is retried.
    fn drag_attached_tag(&self, widget: Window, x_px: i32, y_px: i32) -> anyhow::Result<()> {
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

    fn set_scale(&self, percentage: u16) -> anyhow::Result<()> {
        let factor = f64::from(percentage) / 100.0;
        self.request(&format!(r#"{{"request":"set-scale","scale":{factor}}}"#))
    }

    fn set_widget_scale(&self, percentage: u16) -> anyhow::Result<()> {
        self.request(&format!(
            r#"{{"request":"set-usage-scale","scale":{percentage}}}"#
        ))
    }

    fn scaled_frame(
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
    fn settled_line(&self, line: Window) -> anyhow::Result<GetGeometryReply> {
        self.settled(line, "the usage line settles on its text")
    }

    /// Clawd's geometry once a drop or a throw has landed him.
    fn settled_pet(&self, pet: Window) -> anyhow::Result<GetGeometryReply> {
        self.settled(pet, "Clawd lands and holds still")
    }

    fn settled(&self, window: Window, description: &str) -> anyhow::Result<GetGeometryReply> {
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
    fn line_at(&self, line: Window, percentage: u16) -> anyhow::Result<()> {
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

    /// Drags the line past the bottom-right corner, its centre still on the screen, then `show`
    /// fits it back on its monitor.
    fn drag_line_off_screen_and_show(&self, widget: Window) -> anyhow::Result<()> {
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

    fn assert_line_bounds(&self, line: Window, expected: &GetGeometryReply) -> anyhow::Result<()> {
        let actual = self.settled_line(line)?;
        assert_eq!(
            (actual.x, actual.y, actual.width, actual.height),
            (expected.x, expected.y, expected.width, expected.height),
        );
        Ok(())
    }

    fn assert_bounds(&self, window: Window, expected: &GetGeometryReply) -> anyhow::Result<()> {
        let actual = self.conn.get_geometry(window)?.reply()?;
        assert_eq!(
            (actual.x, actual.y, actual.width, actual.height),
            (expected.x, expected.y, expected.width, expected.height),
        );
        Ok(())
    }

    /// The pet's command, isolated to this desktop.
    fn command(&self) -> Command {
        self.command_from(Path::new(env!("CARGO_BIN_EXE_mimux-pet")))
    }

    /// The pet's command run from `executable_path`, isolated to this desktop.
    fn command_from(&self, executable_path: &Path) -> Command {
        let mut command = Command::new(executable_path);
        command
            .env("DISPLAY", &self.display)
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", self.directory.path())
            .env("XDG_STATE_HOME", self.directory.path())
            .env("XDG_CONFIG_HOME", self.directory.path())
            .env("XDG_DATA_HOME", self.directory.path())
            .env("MIMUX_PORT", self.mimux.port().to_string())
            .env("CLAUDE_CONFIG_DIR", self.directory.path())
            .env(
                "MIMUX_TEST_GUI",
                self.directory.path().join(GUI_STAND_IN_NAME),
            )
            .env("PATH", &self.path)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                bus_address(self.directory.path()),
            )
            .env_remove("CLAUDE_CODE_OAUTH_TOKEN");
        command
    }

    fn show(&self) -> anyhow::Result<()> {
        let status = self.command().arg("show").status()?;
        anyhow::ensure!(status.success(), "show failed");
        Ok(())
    }

    fn quit_through_the_menu(&self, pet: Window) -> anyhow::Result<()> {
        self.open_menu(pet)?;
        self.input(&["key", "End"])?;
        self.menu_key("Return")?;
        wait_for("detached pet quits", || {
            Ok(self.window(b"Clawd")?.is_none().then_some(()))
        })
    }

    fn restart(&mut self) -> anyhow::Result<()> {
        self.stop()?;
        self.start()
    }

    fn stop(&mut self) -> anyhow::Result<()> {
        self.pet.0.kill()?;
        self.pet.0.wait()?;
        // A killed pet cannot withdraw what it published, which would read as the new pet's.
        let published = self.directory.path().join("clawd-stage/desk-settings.json");
        if let Err(error) = fs::remove_file(published)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        Ok(())
    }

    fn start(&mut self) -> anyhow::Result<()> {
        self.pet = spawn_pet(
            &self.display,
            self.directory.path(),
            &self.path,
            self.mimux.port(),
        )?;
        Ok(())
    }

    /// Saves an account's choice as the settings picker does, beside whatever the pet saved.
    fn save_account_choice(&self, name: &str, visibility: AccountVisibility) -> anyhow::Result<()> {
        usage_display::save_account_visibility_in(
            &PetStateDirectory::in_state_home(self.directory.path().to_owned()),
            ClaudeAccountName::try_new(name.to_owned())?,
            visibility,
        )?;
        Ok(())
    }
}

/// A running `pet` process as `/proc` shows it.
struct PetProcess {
    executable: PathBuf,
    arguments: Vec<String>,
    environment: Vec<String>,
}

impl Desktop {
    /// Every `pet` process isolated to this desktop, found by the runtime directory its
    /// environment names.
    fn pet_processes(&self) -> anyhow::Result<Vec<PetProcess>> {
        let runtime_entry = format!("XDG_RUNTIME_DIR={}", self.directory.path().display());
        let split_nul = |bytes: &[u8]| -> Vec<String> {
            bytes
                .split(|byte| *byte == 0)
                .filter(|part| !part.is_empty())
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect()
        };
        let mut pets = Vec::new();
        for entry in fs::read_dir("/proc")? {
            let process = entry?.path();
            // Other users' processes, and ones that exit mid-scan, cannot be read.
            let (Ok(environment), Ok(arguments), Ok(executable)) = (
                fs::read(process.join("environ")),
                fs::read(process.join("cmdline")),
                fs::read_link(process.join("exe")),
            ) else {
                continue;
            };
            let environment = split_nul(&environment);
            let arguments = split_nul(&arguments);
            if environment.contains(&runtime_entry)
                && arguments.get(1).map(String::as_str) == Some("pet")
            {
                pets.push(PetProcess {
                    executable,
                    arguments,
                    environment,
                });
            }
        }
        Ok(pets)
    }
}

fn spawn_pet(
    display: &str,
    directory: &Path,
    path: &OsStr,
    mimux_port: u16,
) -> anyhow::Result<Process> {
    Ok(Process(
        Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
            .arg("pet")
            .env("DISPLAY", display)
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", directory)
            .env("XDG_STATE_HOME", directory)
            .env("XDG_CONFIG_HOME", directory)
            .env("XDG_DATA_HOME", directory)
            .env("MIMUX_PORT", mimux_port.to_string())
            .env("CLAUDE_CONFIG_DIR", directory)
            .env("MIMUX_TEST_GUI", directory.join(GUI_STAND_IN_NAME))
            .env("PATH", path)
            .env("DBUS_SESSION_BUS_ADDRESS", bus_address(directory))
            .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
            .spawn()?,
    ))
}

/// Writes the stand-in `script` at `path` in a `sh` process, for the reason
/// `copy_pet_executable` gives.
fn write_stand_in(path: &Path, script: &str) -> anyhow::Result<()> {
    let status = Command::new("sh")
        .args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .arg(script)
        .status()?;
    anyhow::ensure!(status.success(), "could not write {}", path.display());
    Ok(())
}

/// The inherited `PATH` behind the desktop's stand-ins.
fn stand_in_path(directory: &Path) -> anyhow::Result<OsString> {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    Ok(std::env::join_paths(
        std::iter::once(directory.join(STAND_IN_DIRECTORY_NAME))
            .chain(std::env::split_paths(&inherited)),
    )?)
}

/// Copies the pet's executable to `path` in a `cp` process: a write handle this multithreaded
/// process held could leak into another test's forked child and fail an exec with "Text file busy".
fn copy_pet_executable(path: &Path) -> anyhow::Result<()> {
    let status = Command::new("cp")
        .arg(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg(path)
        .status()?;
    anyhow::ensure!(status.success(), "could not copy the pet's executable");
    Ok(())
}

/// What a hook reports as the main thread starts calling `tool`.
fn tool_started(tool: &str) -> anyhow::Result<AgentEvent> {
    Ok(AgentEvent::ToolStarted {
        step: AgentStep {
            tool: AgentToolName::from_text(tool).context("valid tool name")?,
            summary: AgentText::from_text("a call"),
        },
        tool_use: None,
        subagent: None,
    })
}

fn bus_address(directory: &Path) -> String {
    format!("unix:path={}/bus", directory.display())
}

fn wait_for<T>(
    description: &str,
    probe: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<T> {
    poll_until(WAIT_TIMEOUT, probe)?.with_context(|| format!("timed out: {description}"))
}

fn poll_until<T>(
    timeout: Duration,
    mut probe: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<Option<T>> {
    let deadline = Instant::now() + timeout;
    loop {
        match probe() {
            Ok(Some(value)) => return Ok(Some(value)),
            Ok(None) => {}
            // A window found a moment ago can be destroyed before the probe asks about it, as one
            // that closes and reopens is: it is not ready yet.
            Err(error) if is_window_gone(&error) => {}
            Err(error) => return Err(error),
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn is_window_gone(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<ReplyError>(),
            Some(ReplyError::X11Error(error))
                if matches!(error.error_kind, ErrorKind::Drawable | ErrorKind::Window)
        )
    })
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn pet_menu_controls_animation_position_visibility_and_exit() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    wait_for("first frame", || {
        Ok(desktop
            .pixels(pet)?
            .iter()
            .any(|&byte| byte != 0)
            .then_some(()))
    })?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;

    desktop.open_menu(pet)?;
    assert!(
        desktop.is_visible(pet)?,
        "right click must keep the pet visible"
    );
    desktop.menu_key("Escape")?;
    desktop.open_menu(pet)?;
    desktop.input(&["mousemove", "0", "0", "click", "1"])?;
    wait_for("outside click dismisses menu", || {
        Ok(desktop.window(b"Clawd actions")?.is_none().then_some(()))
    })?;

    let before = desktop.pixels(pet)?;
    wait_for("pet animates", || {
        Ok((desktop.pixels(pet)? != before).then_some(()))
    })?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -80)?;
    wait_for("drag moves pet", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == original.x - 100 && geometry.y == original.y - 80).then_some(()))
    })?;
    desktop.release_held_drag()?;
    desktop.settled_pet(pet)?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    let menu = desktop.open_menu(pet)?;
    let geometry = desktop.conn.get_geometry(menu)?.reply()?;
    let usage_row = u16::try_from(ROW_USAGE_LINE)?;
    desktop.input(&[
        "mousemove",
        &(geometry.x + 30).to_string(),
        &(i32::from(geometry.y)
            + i32::from(MENU_TOP_PX + usage_row * MENU_ROW_HEIGHT_PX + MENU_RULE_PX)
            + i32::from(MENU_ROW_HEIGHT_PX / 2))
        .to_string(),
        "click",
        "1",
    ])?;
    wait_for("a clicked switch acts and closes the menu", || {
        Ok(
            (desktop.window(b"Clawd actions")?.is_none() && !desktop.is_visible(widget)?)
                .then_some(()),
        )
    })?;
    desktop.choose_floor(500)?;
    desktop.request(RESET_PET_POSITION)?;
    wait_for("reset returns Clawd to where he started", || {
        let reset = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((reset.x, reset.y) == (original.x, original.y)).then_some(()))
    })?;

    desktop.open_menu(pet)?;
    desktop.focus_menu_row(ROW_PET)?;
    desktop.menu_key("Return")?;
    wait_for("hide unmaps pet", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show restores same pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    assert!(desktop.pet.0.try_wait()?.is_none());

    desktop.open_menu(pet)?;
    desktop.input(&["key", "End"])?;
    desktop.menu_key("Return")?;
    let exit = wait_for("quit exits pet", || Ok(desktop.pet.0.try_wait()?))?;
    assert!(exit.success());
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn outside_clicks_and_focus_loss_close_the_menu_without_acting_on_clawd() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let typing = desktop.conn.generate_id()?;
    desktop
        .conn
        .create_window(
            0,
            typing,
            desktop.root,
            0,
            0,
            64,
            64,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(1),
        )?
        .check()?;
    desktop.conn.map_window(typing)?.check()?;
    desktop
        .conn
        .set_input_focus(InputFocus::PARENT, typing, x11rb::CURRENT_TIME)?
        .check()?;
    let menu = desktop.open_menu(pet)?;
    assert_eq!(
        desktop.conn.get_input_focus()?.reply()?.focus,
        menu,
        "the open menu holds the focus"
    );
    desktop.point_at_pet_beside(pet, menu)?;
    desktop.input(&["click", "3"])?;
    wait_for("a right click outside unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    assert_eq!(
        desktop.conn.get_input_focus()?.reply()?.focus,
        typing,
        "closing the menu returns the focus to the window that held it"
    );
    thread::sleep(Duration::from_millis(300));
    assert!(
        desktop.window(b"Clawd actions")?.is_none(),
        "the right click that closed the menu must not reach Clawd and reopen it"
    );

    let menu = desktop.open_menu(pet)?;
    desktop.point_at_pet_beside(pet, menu)?;
    let before = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&[
        "mousedown",
        "1",
        "mousemove_relative",
        "--",
        "-90",
        "-60",
        "mouseup",
        "1",
    ])?;
    wait_for("a left drag outside unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(300));
    desktop.assert_bounds(pet, &before)?;

    // Under XWayland, clicking a Wayland window moves the X focus away instead of reaching the
    // grab.
    let menu = desktop.open_menu(pet)?;
    desktop
        .conn
        .set_input_focus(InputFocus::PARENT, typing, x11rb::CURRENT_TIME)?
        .check()?;
    wait_for("losing the focus unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn usage_widget_keeps_its_own_position_across_moves_resets_and_restarts() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    let pet_original = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_original = desktop.settled_line(widget)?;
    let widget_default = (
        960 - i16::try_from(widget_original.width)?,
        768 - 96 - i16::try_from(widget_original.height)?,
    );
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-350, -270)?;
    wait_for("widget moves on its own", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(
            (geometry.x == widget_original.x - 350 && geometry.y == widget_original.y - 270)
                .then_some(()),
        )
    })?;
    let pet_after = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((pet_after.x, pet_after.y), (pet_original.x, pet_original.y));

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-80, -60)?;
    let pet_expected = (pet_original.x, pet_original.y);
    wait_for("pet moves independently", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_original.x - 80, pet_original.y - 60)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    desktop.settled_pet(pet)?;
    let expected = (widget_original.x - 350, widget_original.y - 270);
    let geometry = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((geometry.x, geometry.y), expected);

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    wait_for("usage can be hidden alone", || {
        Ok((!desktop.is_visible(widget)?).then_some(()))
    })?;
    assert!(desktop.is_visible(pet)?);
    desktop.open_menu(pet)?;
    desktop.menu_key("Escape")?;
    desktop.restart()?;
    let pet = wait_for("pet returns after restart", || desktop.window(b"Clawd"))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    let widget = wait_for("hidden widget can be shown again", || {
        desktop.window(b"Clawd usage")
    })?;
    let restored = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((restored.x, restored.y), expected);
    desktop.open_menu(pet)?;
    desktop.focus_menu_row(ROW_PET)?;
    desktop.menu_key("Return")?;
    wait_for("hiding Clawd leaves the widget visible", || {
        Ok((!desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show restores both windows", || {
        Ok((desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    let restored = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((restored.x, restored.y), expected);

    desktop.request(RESET_USAGE_POSITION)?;
    wait_for("widget resets to its own default position", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == widget_default).then_some(()))
    })?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.x, geometry.y), pet_expected);

    desktop.request(RESET_PET_POSITION)?;
    wait_for("pet resets without moving the widget", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_original.x, pet_original.y)).then_some(()))
    })?;
    let geometry = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((geometry.x, geometry.y), widget_default);

    desktop.drag_line_off_screen_and_show(widget)?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.x, geometry.y), (pet_original.x, pet_original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn clawd_and_the_widget_resize_apart_and_keep_their_sizes_across_restarts() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_screen(
        "3840x2160x24",
        None,
        Some(r#"{"position":{"x":800,"y":600},"is_visible":true,"scale":3}"#),
    )?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    for percentage in [200, 300, 100, 150] {
        desktop.set_scale(percentage)?;
        desktop.scaled_frame(pet, 480, 120, percentage)?;
        desktop.line_at(widget, 100)?;
    }
    for percentage in [300, 200] {
        desktop.set_widget_scale(percentage)?;
        desktop.line_at(widget, percentage)?;
    }
    desktop.published("usageScale", &serde_json::json!(200))?;
    desktop.published("scale", &serde_json::json!(1.5))?;
    let pet_scaled = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_scaled = desktop.settled_line(widget)?;
    assert_eq!(i32::from(pet_scaled.y) + i32::from(pet_scaled.height), 2160);
    desktop.point_at_widget(widget)?;
    desktop.drag_by(100, 60)?;
    wait_for("200% widget remains draggable", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(
            ((geometry.x, geometry.y) == (widget_scaled.x + 100, widget_scaled.y + 60))
                .then_some(()),
        )
    })?;
    desktop.assert_bounds(pet, &pet_scaled)?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-180, -120)?;
    wait_for("150% pet retains its input shape", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_scaled.x - 180, pet_scaled.y - 120)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    let widget_moved = desktop.settled_line(widget)?;
    desktop.restart()?;
    let pet = wait_for("scaled pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("scaled widget returns", || desktop.window(b"Clawd usage"))?;
    desktop.scaled_frame(pet, 480, 120, 150)?;
    desktop.line_at(widget, 200)?;
    desktop.assert_bounds(pet, &pet_scaled)?;
    let widget_restored = desktop.settled_line(widget)?;
    assert_eq!(
        (widget_restored.x, widget_restored.y),
        (widget_moved.x, widget_moved.y)
    );

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    desktop.set_widget_scale(300)?;
    assert!(!desktop.is_visible(widget)?);
    desktop.restart()?;
    let pet = wait_for("pet returns with hidden widget", || {
        desktop.window(b"Clawd")
    })?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    let widget = wait_for("hidden widget returns at its own size", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.scaled_frame(pet, 480, 120, 150)?;
    desktop.line_at(widget, 300)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_widget_saved_before_its_own_size_starts_at_clawds() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    desktop.set_scale(200)?;
    desktop.scaled_frame(pet, 480, 120, 200)?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-usage.json");
    wait_for("the widget saves its placement", || {
        Ok(fs::read_to_string(&saved_path)
            .is_ok_and(|text| text.contains("scale_percent"))
            .then_some(()))
    })?;
    let mut saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&saved_path)?)?;
    saved
        .as_object_mut()
        .context("the widget saves an object")?
        .remove("scale_percent");
    fs::write(&saved_path, serde_json::to_vec(&saved)?)?;
    desktop.restart()?;
    let widget = wait_for("widget returns", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 200)?;
    desktop.published("usageScale", &serde_json::json!(200))?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn sizes_below_100_shrink_clawd_but_not_the_menu_or_the_usage_line() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let menu = desktop.open_menu(pet)?;
    let menu_at_one = desktop.conn.get_geometry(menu)?.reply()?;
    desktop.menu_key("Escape")?;
    for (percentage, width, height) in [(50, 240, 60), (67, 320, 80)] {
        desktop.set_scale(percentage)?;
        wait_for("Clawd paints a smaller frame on the floor", || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.width, geometry.height) == (width, height)
                && i32::from(geometry.y) + i32::from(height) == 768
                && desktop.body_center(pet)?.is_some())
            .then_some(()))
        })?;
        desktop.line_at(widget, 100)?;
        let menu = desktop.open_menu(pet)?;
        let menu_geometry = desktop.conn.get_geometry(menu)?.reply()?;
        // The status strip's usage message can change between opens, which moves only the
        // menu's width; every line and row keeps its 100 height.
        assert_eq!(menu_geometry.height, menu_at_one.height);
        desktop.menu_key("Escape")?;
    }
    desktop.restart()?;
    let pet = wait_for("small pet returns", || desktop.window(b"Clawd"))?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.width, geometry.height), (320, 80));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn initial_and_legacy_widget_positions_are_saved_before_the_pet_moves() -> anyhow::Result<()> {
    for (placement, legacy_expected, is_visible) in [
        (None, None, true),
        (
            Some(r#"{"offset_x_px":-70,"offset_y_px":170,"is_visible":false}"#),
            Some((30, 270)),
            false,
        ),
    ] {
        let mut desktop = Desktop::with_placement(Some("100 100\n"), placement)?;
        let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
        let mut expected = legacy_expected.unwrap_or_default();
        if is_visible {
            let widget = wait_for("initial widget appears", || desktop.window(b"Clawd usage"))?;
            let geometry = desktop.settled_line(widget)?;
            assert!(
                (100..580).contains(&geometry.x),
                "the line starts above Clawd"
            );
            assert_eq!(
                i32::from(geometry.y) + i32::from(geometry.height),
                648,
                "the line sits on Clawd's head when there is no room below him"
            );
            expected = (geometry.x, geometry.y);
        }
        desktop.choose_floor(400)?;
        desktop.choose_walk_range(300, 780)?;
        wait_for("pet moves before the widget is touched", || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y) == (300, 280)).then_some(()))
        })?;
        wait_for("pet position is saved before restarting", || {
            let position =
                fs::read_to_string(desktop.directory.path().join("mimux-pet/desk-position"))?;
            Ok((position == "300 280\n").then_some(()))
        })?;
        desktop.restart()?;
        let pet = wait_for("pet returns", || desktop.window(b"Clawd"))?;
        desktop.open_menu(pet)?;
        assert_eq!(desktop.window(b"Clawd usage")?.is_some(), is_visible);
        if is_visible {
            desktop.menu_key("Escape")?;
        } else {
            desktop.focus_menu_row(ROW_USAGE_LINE)?;
            desktop.menu_key("Return")?;
        }
        let widget = wait_for("widget is visible", || desktop.window(b"Clawd usage"))?;
        let geometry = desktop.settled_line(widget)?;
        assert_eq!((geometry.x, geometry.y), expected);
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        assert_eq!((geometry.x, geometry.y), (300, 280));
    }
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn dragging_reacts_and_keeps_the_pointer_grab_until_release() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.point_at_pet(pet)?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&["mousedown", "1"])?;
    let has_heart = |pixels: &[u8]| pixels.as_chunks::<4>().0.contains(&[0x8f, 0x7b, 0xf2, 255]);
    wait_for("picking up Clawd shows his heart", || {
        Ok(has_heart(&desktop.pixels(pet)?).then_some(()))
    })?;
    for distance in [-120, 60] {
        desktop.input(&["mousemove_relative", "--", &distance.to_string(), "-40"])?;
        let expected_x = if distance == -120 {
            original.x - 120
        } else {
            original.x - 60
        };
        wait_for(
            "Clawd follows the held pointer outside his original shape",
            || {
                let position = desktop.conn.get_geometry(pet)?.reply()?;
                Ok((position.x == expected_x).then_some(()))
            },
        )?;
        assert!(has_heart(&desktop.pixels(pet)?));
    }
    desktop.input(&["mouseup", "1"])?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-position");
    let expected = format!("{} {}\n", original.x, original.y);
    wait_for("release preserves the configured area", || {
        Ok(fs::read_to_string(&saved_path)
            .ok()
            .filter(|saved| *saved == expected))
    })?;
    desktop.input(&["mousemove", "0", "0"])?;
    wait_for("release ends the held reaction", || {
        Ok((!has_heart(&desktop.pixels(pet)?)).then_some(()))
    })?;
    wait_for("Clawd falls back to his floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (original.x, original.y)).then_some(()))
    })?;
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((released.x, released.y), (original.x, original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_queued_drag_ends_at_the_release_coordinates() -> anyhow::Result<()> {
    use x11rb::protocol::xproto::{
        BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent, EventMask, MOTION_NOTIFY_EVENT,
        MotionNotifyEvent,
    };

    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.point_at_pet(pet)?;
    let center_original = desktop.body_center_x(pet)?;
    let press = ButtonPressEvent {
        response_type: BUTTON_PRESS_EVENT,
        detail: 1,
        event: pet,
        root: desktop.root,
        root_x: 700,
        root_y: 600,
        same_screen: true,
        ..ButtonPressEvent::default()
    };
    desktop
        .conn
        .send_event(false, pet, EventMask::BUTTON_PRESS, press)?;
    for step in 0..600_i16 {
        desktop.conn.send_event(
            false,
            pet,
            EventMask::BUTTON1_MOTION,
            MotionNotifyEvent {
                response_type: MOTION_NOTIFY_EVENT,
                event: pet,
                root: desktop.root,
                root_x: 700 - step / 10,
                root_y: 600 - step / 20,
                same_screen: true,
                ..MotionNotifyEvent::default()
            },
        )?;
    }
    desktop.conn.send_event(
        false,
        pet,
        EventMask::BUTTON_RELEASE,
        ButtonPressEvent {
            response_type: BUTTON_RELEASE_EVENT,
            root_x: 580,
            root_y: 520,
            ..press
        },
    )?;
    desktop.conn.flush()?;
    wait_for("release catches up with a burst of queued motion", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        let center = desktop.body_center_x(pet)?;
        Ok(((geometry.x, geometry.y) == (original.x, original.y)
            && (center - (center_original - 120)).abs() < 20)
            .then_some(()))
    })?;
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((released.x, released.y), (original.x, original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn floor_and_walk_range_survive_resizing_dragging_and_restart() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let widget_original = desktop.settled_line(widget)?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!(original.y + i16::try_from(original.height)?, 768);

    desktop.choose_floor(500)?;
    desktop.choose_walk_range(900, 100)?;
    wait_for("chosen floor and horizontal boundaries apply", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (100, 380, 800, 120))
                .then_some(()),
        )
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.scaled_frame(pet, 400, 120, 200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    let scaled = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!(
        (scaled.x, scaled.y, scaled.width, scaled.height),
        (100, 260, 800, 240)
    );
    desktop.assert_line_bounds(widget, &widget_original)?;
    desktop.restart()?;
    let pet = wait_for("bounded pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("independent widget returns", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.scaled_frame(pet, 400, 120, 200)?;
    desktop.assert_bounds(pet, &scaled)?;
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.request(CHOOSE_WALK_RANGE)?;
    wait_for("range picker opens", || {
        desktop.window(b"Clawd walking bounds")
    })?;
    desktop.input(&[
        "mousemove",
        "200",
        "300",
        "mousedown",
        "1",
        "mousemove",
        "210",
        "300",
        "mouseup",
        "1",
    ])?;
    desktop.input(&["key", "Escape"])?;
    wait_for("cancel closes the picker", || {
        Ok(desktop
            .window(b"Clawd walking bounds")?
            .is_none()
            .then_some(()))
    })?;
    desktop.assert_bounds(pet, &scaled)?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-300, -100)?;
    wait_for("Clawd can be picked up outside the range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (-200, 160)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    wait_for("Clawd lands back inside his saved bounds", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (100, 260)).then_some(()))
    })?;

    desktop.request(FLOOR_BOTTOM)?;
    wait_for("bottom preset retains the horizontal range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y, geometry.width) == (100, 528, 800)).then_some(()))
    })?;
    desktop.request(WALK_SCREEN)?;
    wait_for("full-screen preset expands the walking range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y, geometry.width) == (0, 528, 1024)).then_some(()))
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn dropping_on_another_monitor_keeps_the_default_walking_width() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.drop_at(pet, 1600, 400)?;
    let landed = wait_for(
        "default walking area lands on the destination monitor",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok((geometry.x >= 1024
                && geometry.x + 480 <= 2304
                && (geometry.y, geometry.width, geometry.height) == (904, 480, 120))
                .then_some(geometry))
        },
    )?;
    assert!((desktop.body_center_x(pet)? - 1600).abs() < 80);
    desktop.restart()?;
    let pet = wait_for(
        "default walking area restarts on the destination monitor",
        || desktop.window(b"Clawd"),
    )?;
    desktop.assert_bounds(pet, &landed)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn dropping_on_another_monitor_moves_custom_bounds_and_survives_restart() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.choose_floor(696)?;
    desktop.choose_walk_range(128, 896)?;
    desktop.drop_at(pet, 1500, 400)?;
    let landed = wait_for(
        "drop uses the other monitor's floor and walking range",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y, geometry.width) == (1152, 704, 768)).then_some(geometry))
        },
    )?;
    assert!((1152..1920).contains(&desktop.body_center_x(pet)?));
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.restart()?;
    let pet = wait_for("pet restarts on the destination monitor", || {
        desktop.window(b"Clawd")
    })?;
    desktop.assert_bounds(pet, &landed)?;
    desktop.drop_at(pet, 500, 400)?;
    wait_for(
        "returning restores the equivalent original floor and range",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y, geometry.width) == (128, 576, 768)).then_some(()))
        },
    )?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn clawd_and_the_usage_line_follow_their_monitor_when_another_joins_or_leaves() -> anyhow::Result<()>
{
    let joined = TestMonitor {
        name: b"joined",
        is_primary: false,
        x: 0,
        y: 0,
        width: 1280,
        height: 1024,
    };
    let left_pushed_right = TestMonitor {
        x: 1280,
        ..LEFT_MONITOR
    };
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let pet_alone = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_alone = desktop.settled_line(widget)?;
    assert!(pet_alone.x < 1024 && widget_alone.x < 1024);
    let shifted = |geometry: &GetGeometryReply| (geometry.x + 1280, geometry.y);

    desktop.set_monitors(&[joined, left_pushed_right])?;
    desktop.announce_monitors()?;
    wait_for("Clawd moves with his monitor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == shifted(&pet_alone)).then_some(()))
    })?;
    wait_for("the usage line moves with its monitor", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == shifted(&widget_alone)).then_some(()))
    })?;
    assert!((1280..2304).contains(&desktop.body_center_x(pet)?));

    desktop.set_monitors(&[LEFT_MONITOR, RIGHT_MONITOR])?;
    desktop.restart()?;
    let pet = wait_for("pet restarts on his moved monitor", || {
        desktop.window(b"Clawd")
    })?;
    let widget = wait_for("widget restarts on its moved monitor", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.assert_bounds(pet, &pet_alone)?;
    desktop.assert_line_bounds(widget, &widget_alone)?;

    desktop.drop_at(pet, 1600, 400)?;
    wait_for("Clawd lands on the right monitor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x >= 1024).then_some(()))
    })?;
    desktop.set_monitors(&[LEFT_MONITOR])?;
    desktop.announce_monitors()?;
    wait_for(
        "Clawd returns to the primary monitor once his is gone",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok((geometry.x >= 0
                && geometry.x + i16::try_from(geometry.width)? <= 1024
                && geometry.y + i16::try_from(geometry.height)? == 896)
                .then_some(()))
        },
    )?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn dropping_across_a_monitor_edge_refits_the_full_screen_walking_area() -> anyhow::Result<()> {
    let desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.set_scale(200)?;
    desktop.request(WALK_SCREEN)?;
    for (x, home_x, home_y, width) in [(1040, 1024, 784, 1280), (980, 0, 656, 1024)] {
        desktop.drop_at(pet, x, 400)?;
        wait_for(
            "release pointer selects the monitor and refits its walking area",
            || {
                let geometry = desktop.conn.get_geometry(pet)?.reply()?;
                Ok(((geometry.x, geometry.y, geometry.width, geometry.height)
                    == (home_x, home_y, width, 240))
                    .then_some(()))
            },
        )?;
        assert!(
            (i32::from(home_x)..i32::from(home_x) + i32::from(width))
                .contains(&desktop.body_center_x(pet)?)
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_drop_animates_to_a_custom_floor_and_can_be_caught_midair() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.scaled_frame(pet, 480, 120, 200)?;
    desktop
        .choose_floor(1600)
        .context("choosing the falling floor")?;
    desktop
        .choose_walk_range(800, 2800)
        .context("choosing the falling range")?;
    let home = wait_for("custom floor and range are applied", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (800, 1360, 2000, 240))
                .then_some(geometry),
        )
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -600)?;
    wait_for("Clawd is held above his floor", || {
        Ok((desktop.conn.get_geometry(pet)?.reply()?.y == home.y - 600).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(120));
    desktop.input(&["mouseup", "1"])?;
    let mut heights = Vec::new();
    wait_for("falling frames end at the configured floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        heights.push(geometry.y);
        assert!(geometry.y >= home.y - 600 && geometry.y <= home.y);
        assert!(
            desktop.body_center(pet)?.is_some(),
            "Clawd stays visible while falling"
        );
        Ok(((geometry.x, geometry.y) == (home.x, home.y)).then_some(()))
    })?;
    heights.dedup();
    assert!(
        heights.len() >= 6,
        "fall must show intermediate frames: {heights:?}"
    );
    assert!(
        heights[0] < home.y - 400,
        "release must not teleport toward the floor"
    );
    assert!(heights.windows(2).all(|pair| pair[1] >= pair[0]));
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(0, -800)?;
    thread::sleep(Duration::from_millis(120));
    desktop.input(&["mouseup", "1"])?;
    wait_for("second fall starts", || {
        let y = desktop.conn.get_geometry(pet)?.reply()?.y;
        Ok((y > home.y - 750 && y < home.y - 400).then_some(()))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["mousedown", "1"])?;
    wait_for("catching him restores the held heart", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&[0x8f, 0x7b, 0xf2, 255])
            .then_some(()))
    })?;
    let caught = desktop.conn.get_geometry(pet)?.reply()?;
    assert!(caught.y < home.y - 300);
    thread::sleep(Duration::from_millis(120));
    desktop.assert_bounds(pet, &caught)?;
    desktop.input(&["mouseup", "1"])?;
    desktop.command().arg("hide").status()?;
    wait_for("hiding cancels the active fall", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show returns him to the saved floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            (desktop.is_visible(pet)? && (geometry.x, geometry.y) == (home.x, home.y))
                .then_some(()),
        )
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn landing_presents_the_new_position_and_pixels_together() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.set_scale(200)?;
    desktop.request(WALK_SCREEN)?;
    let home = wait_for("walking range spans the 4K display", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == 0 && geometry.width == 3840).then_some(geometry))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-600, -1000)?;
    wait_for("Clawd is held above and left of his floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == -600 && geometry.y == home.y - 1000).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(120));
    let expected_x = desktop.body_center_x(pet)?;
    desktop
        .conn
        .change_window_attributes(
            pet,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;
    desktop.input(&["mouseup", "1"])?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        anyhow::ensure!(Instant::now() < deadline, "Clawd did not land");
        if let Some(Event::ConfigureNotify(event)) = desktop.conn.poll_for_event()?
            && event.window == pet
            && event.x == home.x
            && event.y == home.y
        {
            // Keep the observation from mixing geometry and pixels from different frames.
            desktop.conn.grab_server()?;
            let landed_x = desktop.body_center_x(pet);
            desktop.conn.ungrab_server()?;
            desktop.conn.flush()?;
            let landed_x = landed_x?;
            assert!(
                (landed_x - expected_x).abs() <= 48,
                "landing flashed at x={landed_x}, expected near {expected_x}"
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_flick_throws_clawd_in_an_arc_within_his_configured_bounds() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.choose_floor(1600)?;
    desktop.choose_walk_range(800, 2800)?;
    let home = wait_for("throwing bounds are applied", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (800, 1360, 2000, 240))
                .then_some(geometry),
        )
    })?;
    desktop.point_at_pet(pet)?;
    let held_x = desktop.body_center_x(pet)?;
    desktop.hold_drag_by(1900 - held_x, -400)?;
    thread::sleep(Duration::from_millis(120));
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&[
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "mouseup",
        "1",
    ])?;
    let released = (released.x - 120, released.y - 120);
    wait_for("release continues upward and sideways", || {
        let position = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((position.y < released.1 - 40 && position.x < released.0 - 40).then_some(()))
    })?;
    let mut heights = Vec::new();
    wait_for(
        "the arc bounces and settles on the configured floor",
        || {
            let position = desktop.conn.get_geometry(pet)?.reply()?;
            heights.push(position.y);
            let (x, _) = desktop
                .body_center(pet)?
                .context("Clawd disappeared during the throw")?;
            assert!(
                (800..=2800).contains(&x),
                "throw escaped its range at x={x}"
            );
            assert!((0..=home.y).contains(&position.y));
            Ok(((position.x, position.y) == (home.x, home.y)).then_some(()))
        },
    )?;
    assert!(heights.iter().min().copied().unwrap() < released.1 - 80);
    assert!(heights.windows(2).any(|pair| pair[1] > pair[0]));
    desktop.assert_line_bounds(widget, &widget_original)?;
    assert_eq!(
        fs::read_to_string(desktop.directory.path().join("mimux-pet/desk-position"))?,
        format!("{} {}\n", home.x, home.y),
    );
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn show_recovers_an_unmapped_pet_without_stealing_focus() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let focus = desktop.conn.get_input_focus()?.reply()?.focus;
    desktop.conn.unmap_window(pet)?.check()?;
    assert!(!desktop.is_visible(pet)?);
    desktop.show()?;
    wait_for("show remaps the existing pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    wait_for("recovered pet has painted pixels", || {
        Ok(desktop
            .pixels(pet)?
            .iter()
            .any(|&byte| byte != 0)
            .then_some(()))
    })?;
    assert_eq!(desktop.conn.get_input_focus()?.reply()?.focus, focus);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn visibility_switches_keep_usage_live_without_the_pet_and_recover_from_the_tray()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    bus.checked(&service, "Desktop pet", true)?;
    bus.checked(&service, "Usage widget", true)?;

    desktop.menu_row(pet, ROW_PET)?;
    wait_for("only the pet hides", || {
        Ok((!desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    bus.checked(&service, "Desktop pet", false)?;
    desktop.published("isPetVisible", &serde_json::json!(false))?;
    desktop.set_scale(150)?;
    desktop.set_widget_scale(150)?;
    desktop.line_at(widget, 150)?;
    assert!(!desktop.is_visible(pet)?);
    desktop.published("scale", &serde_json::json!(1.5))?;
    let before = desktop.settled_line(widget)?;
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-100, -100)?;
    wait_for("usage still drags with no pet", || {
        let moved = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((moved.x, moved.y) == (before.x - 100, before.y - 100)).then_some(()))
    })?;
    desktop.menu_row(widget, ROW_PET)?;
    wait_for("usage menu restores the pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    bus.checked(&service, "Desktop pet", true)?;

    bus.activate(&service, "Desktop pet")?;
    bus.checked(&service, "Desktop pet", false)?;
    bus.activate(&service, "Usage widget")?;
    wait_for("both windows can be hidden", || {
        Ok((!desktop.is_visible(pet)? && !desktop.is_visible(widget)?).then_some(()))
    })?;
    bus.checked(&service, "Usage widget", false)?;
    bus.activate(&service, "Usage widget")?;
    bus.checked(&service, "Usage widget", true)?;
    assert!(!desktop.is_visible(pet)?);
    assert!(desktop.is_visible(widget)?);
    desktop.published("isUsageVisible", &serde_json::json!(true))?;
    desktop.request(RESET_USAGE_POSITION)?;
    assert!(!desktop.is_visible(pet)?);
    bus.activate(&service, "Desktop pet")?;
    bus.checked(&service, "Desktop pet", true)?;
    assert!(desktop.command().arg("hide").status()?.success());
    bus.checked(&service, "Desktop pet", false)?;
    assert!(desktop.is_visible(widget)?);
    bus.activate(&service, "Quit Clawd")?;
    assert!(
        wait_for("tray quits with the pet hidden", || Ok(desktop
            .pet
            .0
            .try_wait()?))?
        .success()
    );
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn tray_hides_and_shows_both_windows_from_shared_or_independent_visibility() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;

    for hidden_window in [None, Some("Desktop pet"), Some("Usage widget")] {
        if let Some(label) = hidden_window {
            bus.activate(&service, label)?;
            bus.checked(&service, label, false)?;
        }
        bus.activate(&service, "Hide both")?;
        wait_for("one tray action hides both windows", || {
            Ok((!desktop.is_visible(pet)? && !desktop.is_visible(widget)?).then_some(()))
        })?;
        bus.checked(&service, "Desktop pet", false)?;
        bus.checked(&service, "Usage widget", false)?;

        bus.activate(&service, "Show both")?;
        wait_for("one tray action shows both windows", || {
            Ok((desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
        })?;
        bus.checked(&service, "Desktop pet", true)?;
        bus.checked(&service, "Usage widget", true)?;
    }
    desktop.menu_row(pet, ROW_BOTH)?;
    wait_for("the pet menu hides both windows too", || {
        Ok((!desktop.is_visible(pet)? && !desktop.is_visible(widget)?).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn tray_recovers_a_hidden_pet_and_survives_a_late_or_restarted_host() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let pet = wait_for("pet appears before the tray host", || {
        desktop.window(b"Clawd")
    })?;
    wait_for("tray connects before the host starts", || {
        Ok((bus.items()?.len() == 1).then_some(()))
    })?;
    let service = bus.start_watcher()?;
    let item = zbus::blocking::Proxy::new(
        &bus.connection,
        service.as_str(),
        "/StatusNotifierItem",
        "org.kde.StatusNotifierItem",
    )?;
    let icons: Vec<(i32, i32, Vec<u8>)> = item.get_property("IconPixmap")?;
    assert!(icons.iter().any(|(width, height, bytes)| *width == 64
        && *height == 64
        && bytes.len() == 64 * 64 * 4
        && bytes.iter().any(|byte| *byte != 0)));
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.choose_floor(400)?;
    wait_for("pet moved", || {
        Ok((desktop.conn.get_geometry(pet)?.reply()?.y == 280).then_some(()))
    })?;

    bus.activate(&service, "Desktop pet")?;
    wait_for("tray hides pet", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    desktop.request(RESET_PET_POSITION)?;
    wait_for("a reset reveals and restores pet", || {
        let position = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            (desktop.is_visible(pet)? && (position.x, position.y) == (original.x, original.y))
                .then_some(()),
        )
    })?;
    desktop.show()?;
    assert_eq!(bus.items()?, std::slice::from_ref(&service));
    bus.stop_watcher()?;
    assert_eq!(bus.start_watcher()?, service);
    bus.activate(&service, "Desktop pet")?;
    wait_for("pet hides after host restart", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    bus.activate(&service, "Desktop pet")?;
    wait_for("pet shows after host restart", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    bus.activate(&service, "Quit Clawd")?;
    assert!(wait_for("tray quits pet", || Ok(desktop.pet.0.try_wait()?))?.success());
    wait_for("quit removes the tray item", || {
        Ok(bus.items()?.is_empty().then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn launch_reports_display_failure_and_preview_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    for arguments in [vec![], vec!["show"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
            .args(arguments)
            .env("DISPLAY", "invalid-display")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", directory.path())
            .env("XDG_STATE_HOME", directory.path())
            .env("XDG_CONFIG_HOME", directory.path())
            .output()?;
        assert!(!output.status.success());
        assert_eq!(output.stdout, b"");
        let error = String::from_utf8(output.stderr)?;
        assert!(
            error.contains("Clawd did not start")
                && error.contains("could not connect to the X server"),
            "{error}"
        );
    }
    let previous_log = fs::read_to_string(directory.path().join("clawd-stage/desk.log.1"))?;
    assert!(
        previous_log.contains("could not connect to the X server"),
        "{previous_log}"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("preview")
        .env("XDG_RUNTIME_DIR", directory.path().join("unused"))
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(!directory.path().join("unused").exists());
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn commands_refuse_to_run_without_a_runtime_directory() -> anyhow::Result<()> {
    let temporary = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("hide")
        .env_remove("XDG_RUNTIME_DIR")
        .env("TMPDIR", temporary.path())
        .output()?;
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr)?;
    assert!(error.contains("XDG_RUNTIME_DIR"), "{error}");
    assert_eq!(fs::read_dir(temporary.path())?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn bare_launch_paints_before_returning_and_fits_a_saved_position() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    fs::write(
        desktop.directory.path().join("mimux-pet/desk-position"),
        "-200 700\n",
    )?;
    let output = desktop.command().output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"");
    let pet = desktop
        .window(b"Clawd")?
        .context("bare launch returned before mapping Clawd")?;
    let position = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((position.x, position.y), (0, 648));
    assert!(desktop.pixels(pet)?.iter().any(|&byte| byte != 0));
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_first_launch_keeps_the_position_the_legacy_binary_saved() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let state_home = desktop.directory.path().join("state");
    fs::create_dir_all(state_home.join("clawd-stage"))?;
    let legacy_position = state_home.join("clawd-stage/desk-position");
    fs::write(&legacy_position, "-200 700\n")?;

    let output = desktop
        .command()
        .env("XDG_STATE_HOME", &state_home)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pet = desktop
        .window(b"Clawd")?
        .context("bare launch returned before mapping Clawd")?;
    let position = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((position.x, position.y), (0, 648));
    assert!(state_home.join("mimux-pet/desk-position").exists());
    assert_eq!(fs::read_to_string(&legacy_position)?, "-200 700\n");
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn show_starts_the_chosen_look() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let output = desktop
        .command()
        .args(["show", "--look", "classic"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pet = desktop
        .window(b"Clawd")?
        .context("show returned before mapping Clawd")?;
    wait_for("classic Clawd appears", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&CLASSIC_BODY_PIXEL)
            .then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

/// What the hook reports as `session`'s agent asks which soil to use.
fn ask(desktop: &Desktop, session: &str) -> anyhow::Result<()> {
    let text = |raw: &str| AgentText::from_text(raw).context("valid agent text");
    let question = AgentQuestion::try_new(
        Some(text("Soil")?),
        text("Which soil?")?,
        false,
        vec![text("Loam")?, text("Clay")?],
    )?
    .with_descriptions(vec![Some(text("Rich")?), None])?;
    desktop.mimux.report(
        session,
        AgentEvent::QuestionsAsked {
            questions: AgentQuestions::try_new(vec![question])?,
            tool_use: None,
        },
    )
}

/// A new prompt leaves `session`'s agent thinking, with no question to answer.
fn settle(desktop: &Desktop, session: &str) -> anyhow::Result<()> {
    desktop.mimux.report(session, AgentEvent::PromptSubmitted)
}

/// Ends the turn of `session`'s agent, leaving it done.
fn finish_turn(desktop: &Desktop, session: &str) -> anyhow::Result<()> {
    desktop.mimux.report(
        session,
        AgentEvent::TurnStopped {
            background_subagents: None,
        },
    )
}

/// One run of the mimux-gui stand-in: its process, the startup ID it was handed, and its
/// arguments.
#[derive(Debug)]
struct GuiLaunch {
    process_id: u32,
    startup_id: String,
    arguments: String,
}

impl Desktop {
    fn has_done_badge(&self, pet: Window) -> anyhow::Result<bool> {
        Ok(self
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&DONE_BADGE_PIXEL))
    }

    /// Every run of the mimux-gui stand-in so far.
    fn gui_launches(&self) -> anyhow::Result<Vec<GuiLaunch>> {
        let path = self
            .directory
            .path()
            .join(format!("{GUI_STAND_IN_NAME}.launches"));
        let record = fs::read_to_string(path).unwrap_or_default();
        record
            .lines()
            .map(|line| {
                let mut fields = line.splitn(3, '\t');
                let mut field = || fields.next().context("a launch records three fields");
                Ok(GuiLaunch {
                    process_id: field()?.parse()?,
                    startup_id: field()?.to_owned(),
                    arguments: field()?.to_owned(),
                })
            })
            .collect()
    }

    /// Lets the next run of the mimux-gui stand-in keep running, as a launch that becomes the
    /// mimux-gui window does, until `release_gui_launch`.
    fn hold_next_gui_launch(&self) -> anyhow::Result<()> {
        let hold = self
            .directory
            .path()
            .join(format!("{GUI_STAND_IN_NAME}.hold"));
        let status = Command::new("touch").arg(hold).status()?;
        anyhow::ensure!(status.success(), "could not hold the next mimux-gui launch");
        Ok(())
    }

    fn release_gui_launch(&self, launch: &GuiLaunch) -> anyhow::Result<()> {
        fs::remove_file(
            self.directory
                .path()
                .join(format!("{GUI_STAND_IN_NAME}.held.{}", launch.process_id)),
        )?;
        let process = Path::new("/proc").join(launch.process_id.to_string());
        wait_for("the released mimux-gui launch exits", || {
            Ok((!process.exists()).then_some(()))
        })
    }

    /// Waits for the `count`th run of the mimux-gui stand-in and returns it.
    fn gui_launch(&self, count: usize) -> anyhow::Result<GuiLaunch> {
        wait_for("Clawd runs mimux-gui", || {
            let mut launches = self.gui_launches()?;
            Ok((launches.len() >= count).then(|| launches.swap_remove(count - 1)))
        })
    }

    /// The command line mimux-gui gets to open `session` on this desktop's server.
    fn gui_open_arguments(&self, session: &str) -> String {
        format!("--port {} open -- {session}", self.mimux.port())
    }

    /// Delivers the startup notification messages clients broadcast on the root window from now
    /// on to `startup_messages`.
    fn watch_startup_messages(&self) -> anyhow::Result<()> {
        self.conn
            .change_window_attributes(
                self.root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        Ok(())
    }

    /// The startup notification messages broadcast since the last call, each reassembled from
    /// its client messages.
    fn startup_messages(&self) -> anyhow::Result<Vec<String>> {
        let begin = self
            .conn
            .intern_atom(false, STARTUP_BEGIN_ATOM)?
            .reply()?
            .atom;
        let continuation = self
            .conn
            .intern_atom(false, STARTUP_CONTINUATION_ATOM)?
            .reply()?
            .atom;
        let mut messages = Vec::new();
        let mut partial: Vec<u8> = Vec::new();
        while let Some(event) = self.conn.poll_for_event()? {
            let Event::ClientMessage(message) = event else {
                continue;
            };
            if message.type_ == begin {
                partial.clear();
            } else if message.type_ != continuation {
                continue;
            }
            let bytes = message.data.as_data8();
            let end = bytes.iter().position(|&byte| byte == 0);
            partial.extend_from_slice(&bytes[..end.unwrap_or(bytes.len())]);
            if end.is_some() {
                messages.push(String::from_utf8(std::mem::take(&mut partial))?);
            }
        }
        Ok(messages)
    }

    /// The card of waiting sessions, once it shows its text.
    fn card_ready(&self) -> anyhow::Result<Option<Window>> {
        let Some(card) = self.window(CARD_TITLE)? else {
            return Ok(None);
        };
        let Some(pixels) = self.viewable_pixels(card)? else {
            return Ok(None);
        };
        Ok(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == MENU_TEXT_PIXEL)
            .then_some(card))
    }

    /// Whether the card's `row` holds a pixel of `color`.
    fn card_row_shows(&self, card: Window, row: u16, color: [u8; 3]) -> anyhow::Result<bool> {
        let width = usize::from(self.conn.get_geometry(card)?.reply()?.width);
        let top = usize::from(CARD_FIRST_ROW_TOP_PX + row * MENU_ROW_HEIGHT_PX);
        let rows = top..top + usize::from(MENU_ROW_HEIGHT_PX);
        Ok(self
            .pixels(card)?
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .any(|(index, pixel)| rows.contains(&(index / width)) && pixel[..3] == color))
    }

    /// Where the pointer rests on the card's `row`.
    fn card_row_point(&self, card: Window, row: u16) -> anyhow::Result<(i32, i32)> {
        let geometry = self.conn.get_geometry(card)?.reply()?;
        Ok((
            i32::from(geometry.x) + 30,
            i32::from(geometry.y)
                + i32::from(CARD_FIRST_ROW_TOP_PX + row * MENU_ROW_HEIGHT_PX)
                + i32::from(MENU_ROW_HEIGHT_PX / 2),
        ))
    }

    /// Waits until the menu lists `count` waiting sessions above its rows of a quiet desk, whose
    /// height is `plain_height`.
    fn wait_for_session_rows(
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

    fn menu_height(&self, pet: Window) -> anyhow::Result<u16> {
        let menu = self.open_menu(pet)?;
        let height = self.conn.get_geometry(menu)?.reply()?.height;
        self.menu_key("Escape")?;
        Ok(height)
    }
}

/// Asserts that `launch` carries a startup ID that ends in a click's X time and that Clawd
/// announced it to the window manager among `messages`.
fn assert_announced(launch: &GuiLaunch, messages: &[String]) {
    let time = launch
        .startup_id
        .rsplit_once("_TIME")
        .map(|(_, time)| time)
        .unwrap_or_default();
    assert!(
        !time.is_empty() && time.bytes().all(|byte| byte.is_ascii_digit()),
        "the startup ID ends in the click's time: {launch:?}"
    );
    let announcement = format!("new: ID=\"{}\"", launch.startup_id);
    assert!(
        messages
            .iter()
            .any(|message| message.starts_with(&announcement)
                && message.contains(&format!("TIMESTAMP={time}"))),
        "Clawd announces {} before the launch: {messages:?}",
        launch.startup_id
    );
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn resting_on_clawd_while_sessions_wait_shows_the_card_and_a_row_opens_its_session_in_mimux_gui()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    desktop.mimux.create_project("GH", "Greenhouse", "alpha")?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    ask(&desktop, "alpha")?;
    ask(&desktop, "beta")?;
    desktop.wait_for_session_rows(pet, plain_height, 2)?;
    desktop.watch_startup_messages()?;

    // Closing the menu over Clawd holds the card back until the pointer leaves him.
    desktop.input(&["mousemove", "0", "0"])?;
    desktop.point_at_pet(pet)?;
    let card = wait_for("resting on Clawd shows the card", || desktop.card_ready())?;
    wait_for("the card names the project that owns alpha", || {
        Ok(desktop
            .card_row_shows(card, 0, MUTED_TEXT_PIXEL)?
            .then_some(()))
    })?;
    assert!(
        !desktop.card_row_shows(card, 1, MUTED_TEXT_PIXEL)?,
        "beta, outside every project, shows only its name"
    );
    let (x, y) = desktop.card_row_point(card, 1)?;
    desktop.input(&["mousemove", &x.to_string(), &y.to_string()])?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        desktop.is_visible(card)?,
        "the card stays while the pointer is over it"
    );
    desktop.input(&["click", "1"])?;

    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, desktop.gui_open_arguments("beta"));
    wait_for("clicking a row closes the card", || {
        Ok(desktop.window(CARD_TITLE)?.is_none().then_some(()))
    })?;
    assert_announced(&launch, &desktop.startup_messages()?);

    desktop.point_at_pet(pet)?;
    wait_for("the card shows again", || desktop.card_ready())?;
    desktop.input(&["mousemove", "0", "0"])?;
    wait_for("leaving Clawd and the card closes it", || {
        Ok(desktop.window(CARD_TITLE)?.is_none().then_some(()))
    })?;
    assert_eq!(desktop.gui_launches()?.len(), 1, "leaving opens nothing");
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_click_opens_the_only_waiting_session_in_mimux_gui_and_the_menu_opens_any_waiting_one()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    ask(&desktop, "alpha")?;
    desktop.wait_for_session_rows(pet, plain_height, 1)?;
    desktop.watch_startup_messages()?;

    desktop.hold_next_gui_launch()?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let clicked = desktop.gui_launch(1)?;
    assert_eq!(clicked.arguments, desktop.gui_open_arguments("alpha"));
    assert_announced(&clicked, &desktop.startup_messages()?);
    let (process_group, session) = process_group_and_session(clicked.process_id)?;
    assert_eq!(
        process_group, clicked.process_id,
        "mimux-gui runs in a process group of its own"
    );

    ask(&desktop, "orchard")?;
    desktop.wait_for_session_rows(pet, plain_height, 2)?;
    desktop.open_menu(pet)?;
    desktop.input(&["key", "Home", "Down"])?;
    desktop.menu_key("Return")?;
    let chosen = desktop.gui_launch(2)?;
    assert_eq!(chosen.arguments, desktop.gui_open_arguments("orchard"));
    assert_announced(&chosen, &desktop.startup_messages()?);
    assert_ne!(chosen.startup_id, clicked.startup_id);

    settle(&desktop, "alpha")?;
    settle(&desktop, "orchard")?;
    wait_for("the menu drops the sessions once nothing waits", || {
        Ok((desktop.menu_height(pet)? == plain_height).then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)?;
    assert_eq!(
        process_group_and_session(clicked.process_id)?,
        (clicked.process_id, session),
        "the launch that became mimux-gui's window outlives Clawd"
    );
    desktop.release_gui_launch(&clicked)
}

/// The process group and session `/proc` shows for a running process.
fn process_group_and_session(process_id: u32) -> anyhow::Result<(u32, u32)> {
    let stat = fs::read_to_string(format!("/proc/{process_id}/stat"))?;
    let after_name = stat
        .rsplit_once(')')
        .context("a process stat names its command")?
        .1;
    let mut fields = after_name.split_whitespace().skip(2);
    let mut field = || -> anyhow::Result<u32> {
        Ok(fields
            .next()
            .context("a process stat lists its group")?
            .parse()?)
    };
    Ok((field()?, field()?))
}

/// The process ids of the dashboards the pet logged opening.
fn opened_dashboards(log_path: &Path) -> anyhow::Result<Vec<u32>> {
    let log = fs::read_to_string(log_path).unwrap_or_default();
    log.lines()
        .filter_map(|line| line.strip_prefix("opened the sessions dashboard (process "))
        .map(|rest| Ok(rest.trim_end_matches(')').parse::<u32>()?))
        .collect()
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_click_on_the_usage_line_opens_one_dashboard_and_a_drag_opens_none() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let log_path = desktop.directory.path().join("clawd-stage/desk.log");
    desktop.show()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let line = wait_for("usage line appears", || desktop.window(b"Clawd usage"))?;
    desktop.settled_line(line)?;
    desktop.point_at_widget(line)?;
    desktop.drag_by(-200, -100)?;
    wait_for("the drag moves the line", || {
        Ok((desktop.conn.query_pointer(desktop.root)?.reply()?.child == line).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(300));
    assert!(
        opened_dashboards(&log_path)?.is_empty(),
        "a drag opens nothing"
    );

    let before = desktop.conn.get_geometry(line)?.reply()?;
    desktop.input(&["click", "1"])?;
    let opened = wait_for("a click opens the dashboard", || {
        let opened = opened_dashboards(&log_path)?;
        Ok((!opened.is_empty()).then_some(opened))
    })?;
    desktop.assert_bounds(line, &before)?;
    desktop.point_at_widget(line)?;
    desktop.input(&["click", "1"])?;
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        opened_dashboards(&log_path)?,
        opened,
        "one dashboard at a time"
    );
    desktop.quit_through_the_menu(pet)?;
    wait_for("quitting closes the dashboard the pet opened", || {
        Ok((!Path::new("/proc").join(opened[0].to_string()).exists()).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_pet_whose_installed_file_was_replaced_still_opens_the_dashboard() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let log_path = desktop.directory.path().join("clawd-stage/desk.log");
    let installed_path = desktop.directory.path().join("installed-mimux-pet");
    copy_pet_executable(&installed_path)?;
    let status = desktop.command_from(&installed_path).arg("show").status()?;
    anyhow::ensure!(status.success(), "show failed");
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let line = wait_for("usage line appears", || desktop.window(b"Clawd usage"))?;
    fs::remove_file(&installed_path)?;

    desktop.settled_line(line)?;
    desktop.point_at_widget(line)?;
    desktop.input(&["click", "1"])?;
    let opened = wait_for("a click opens the dashboard", || {
        let opened = opened_dashboards(&log_path)?;
        Ok((!opened.is_empty()).then_some(opened))
    })?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        Path::new("/proc").join(opened[0].to_string()).exists(),
        "the dashboard keeps running"
    );
    desktop.quit_through_the_menu(pet)?;
    Ok(())
}

/// Leaves `orchard`'s agent done with an hour-long prompt cache of 150k tokens that goes cold in
/// `minutes_left` minutes.
fn idle_with_cache(desktop: &Desktop, minutes_left: u64) -> anyhow::Result<()> {
    let expires_at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?
        + Duration::from_secs(minutes_left * 60);
    desktop
        .mimux
        .report("orchard", AgentEvent::PromptSubmitted)?;
    desktop.mimux.report(
        "orchard",
        AgentEvent::TurnStopped {
            background_subagents: None,
        },
    )?;
    desktop.mimux.report(
        "orchard",
        AgentEvent::StatusMeasured(AgentStatusLine {
            context_tokens: Some(AgentContextTokens::new(150_000)),
            prompt_cache: Some(AgentPromptCache {
                ttl: AgentCacheTtl::OneHour,
                expires_at: AgentTime::from_unix_micros(i64::try_from(expires_at.as_micros())?),
            }),
            ..AgentStatusLine::default()
        }),
    )
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn the_dashboard_marks_a_session_whose_cache_cools_with_clawds_hourglass() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    idle_with_cache(&desktop, 8)?;
    desktop.show()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let line = wait_for("usage line appears", || desktop.window(b"Clawd usage"))?;
    desktop.settled_line(line)?;
    desktop.point_at_widget(line)?;
    desktop.input(&["click", "1"])?;
    let dashboard = wait_for("the dashboard appears", || desktop.window(b"Sessions"))?;
    let wears_hourglass = |desktop: &Desktop| -> anyhow::Result<bool> {
        Ok(desktop
            .pixels(dashboard)?
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == HOURGLASS_SAND_PIXEL))
    };

    wait_for("the cooling session wears the hourglass", || {
        Ok(wears_hourglass(&desktop)?.then_some(()))
    })?;
    idle_with_cache(&desktop, 40)?;
    wait_for("a session whose cache stays warm wears none", || {
        Ok((!wears_hourglass(&desktop)?).then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_session_done_while_clawd_watches_badges_him_until_a_click_opens_it_in_mimux_gui()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    settle(&desktop, "orchard")?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        !desktop.has_done_badge(pet)?,
        "a working session wears no badge"
    );
    desktop.watch_startup_messages()?;

    finish_turn(&desktop, "orchard")?;
    wait_for("the finished session badges Clawd", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;

    ask(&desktop, "alpha")?;
    desktop.wait_for_session_rows(pet, plain_height, 1)?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let waiting = desktop.gui_launch(1)?;
    assert_eq!(waiting.arguments, desktop.gui_open_arguments("alpha"));
    settle(&desktop, "alpha")?;
    wait_for("nothing waits any more", || {
        Ok((desktop.menu_height(pet)? == plain_height).then_some(()))
    })?;
    assert!(
        desktop.has_done_badge(pet)?,
        "opening a waiting session leaves the done one counted"
    );

    let stand_in = desktop.directory.path().join(GUI_STAND_IN_NAME);
    let stand_in_aside = stand_in.with_extension("aside");
    fs::rename(&stand_in, &stand_in_aside)?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        desktop.has_done_badge(pet)?,
        "a launch that never began leaves the done session counted"
    );
    fs::rename(&stand_in_aside, &stand_in)?;

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let done = desktop.gui_launch(2)?;
    assert_eq!(done.arguments, desktop.gui_open_arguments("orchard"));
    assert_announced(&done, &desktop.startup_messages()?);
    wait_for("opening the done session clears the badge", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_click_opens_the_dashboard_for_several_done_sessions_and_clears_the_badge() -> anyhow::Result<()>
{
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let log_path = desktop.directory.path().join("clawd-stage/desk.log");
    desktop.show()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    settle(&desktop, "orchard")?;
    settle(&desktop, "alpha")?;
    thread::sleep(Duration::from_millis(500));
    finish_turn(&desktop, "orchard")?;
    finish_turn(&desktop, "alpha")?;
    wait_for("the finished sessions badge Clawd", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;
    // The badge shows with the first; the second must count before the click.
    thread::sleep(Duration::from_millis(500));

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let opened = wait_for("a click opens the dashboard", || {
        let opened = opened_dashboards(&log_path)?;
        Ok((!opened.is_empty()).then_some(opened))
    })?;
    let command_line = fs::read(format!("/proc/{}/cmdline", opened[0]))?;
    for flag in [
        b"--done=orchard-session".as_slice(),
        b"--done=alpha-session",
    ] {
        assert!(
            command_line
                .split(|&byte| byte == 0)
                .any(|argument| argument == flag),
            "the dashboard marks every done session"
        );
    }
    wait_for("opening the dashboard clears the badge", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    assert!(
        desktop.gui_launches()?.is_empty(),
        "several done sessions open no session"
    );
    desktop.quit_through_the_menu(pet)?;
    wait_for("quitting closes the dashboard the pet opened", || {
        Ok((!Path::new("/proc").join(opened[0].to_string()).exists()).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_click_opens_the_done_session_before_the_dashboard_for_its_cooling_cache() -> anyhow::Result<()>
{
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    settle(&desktop, "orchard")?;
    thread::sleep(Duration::from_millis(500));
    idle_with_cache(&desktop, 8)?;
    wait_for("the finished session badges Clawd", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, desktop.gui_open_arguments("orchard"));
    wait_for("opening the done session clears the badge", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    assert!(
        desktop.window(b"Sessions")?.is_none(),
        "the done session comes before the dashboard"
    );

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    wait_for("the next click opens the dashboard", || {
        desktop.window(b"Sessions")
    })?;
    assert_eq!(desktop.gui_launches()?.len(), 1);
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn widget_styles_apply_and_survive_restarting_while_hidden() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    // A lone message draws alike in both looks, whose layouts the unit tests tell apart.
    for (requested, style) in [
        ("block", "block"),
        ("ribbon", "card"),
        ("line", "block"),
        ("card", "card"),
    ] {
        desktop.request(&format!(
            r#"{{"request":"set-usage-style","style":"{requested}"}}"#
        ))?;
        desktop.published("usageStyle", &serde_json::json!(style))?;
        desktop.line_at(widget, 100)?;
    }
    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    bus.checked(&service, "Usage widget", false)?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    bus.checked(&service, "Usage widget", false)?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    bus.activate(&service, "Usage widget")?;
    let widget = wait_for("saved style returns", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn account_choices_hide_every_row_persist_and_return_when_usage_is_current() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.mimux.report_usage(SystemTime::UNIX_EPOCH)?;
    desktop.published("usageAccountsDrawn", &serde_json::json!(["main"]))?;
    let accounts = |visibility| {
        serde_json::json!({
            "mode_default": "show", "accounts": {"main": visibility},
        })
    };
    let choose = |visibility| {
        serde_json::json!({
            "request": "set-usage-account-visibility", "name": "main", "visibility": visibility,
        })
        .to_string()
    };

    desktop.request(&choose("hide"))?;
    desktop.published("usageAccountsDrawn", &serde_json::json!([]))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.published("isUsageVisible", &serde_json::json!(true))?;
    bus.checked(&service, "Usage widget", true)?;
    let menu = desktop.open_menu(pet)?;
    assert!(desktop.is_visible(menu)?);
    desktop.menu_key("Escape")?;

    desktop.restart()?;
    wait_for("pet returns with every account hidden", || {
        desktop.window(b"Clawd")
    })?;
    desktop.published("usageAccounts", &accounts("hide"))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.request(&choose("show"))?;
    wait_for("Show restores the account with an expired sample", || {
        desktop.window(b"Clawd usage")
    })?;

    desktop.request(&choose("only-when-current"))?;
    desktop.published("usageAccountsDrawn", &serde_json::json!([]))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.mimux.report_usage(SystemTime::now())?;
    wait_for("a current sample restores the widget automatically", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.published("usageAccountsDrawn", &serde_json::json!(["main"]))?;
    desktop.published("isUsageVisible", &serde_json::json!(true))?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn account_choices_saved_by_another_surface_reach_the_running_and_the_stopped_pet()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.mimux.report_usage(SystemTime::now())?;
    desktop.published("usageAccountsDrawn", &serde_json::json!(["main"]))?;

    desktop.save_account_choice("main", AccountVisibility::Hide)?;
    desktop.published("usageAccountsDrawn", &serde_json::json!([]))?;
    wait_for("the running pet hides the account", || {
        Ok(desktop.window(b"Clawd usage")?.is_none().then_some(()))
    })?;
    desktop.request(r#"{"request":"set-usage-style","style":"card"}"#)?;
    desktop.request(
        r#"{"request":"set-usage-account-visibility","name":"alt","visibility":"only-when-current"}"#,
    )?;
    let both = serde_json::json!({
        "mode_default": "show",
        "accounts": {"alt": "only-when-current", "main": "hide"},
    });
    desktop.published("usageAccounts", &both)?;
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-usage.json");
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&saved_path)?)?;
    assert_eq!(
        saved["accounts_shown"], both,
        "the pet's saves keep both choices"
    );
    assert_eq!(saved["style"], "card");

    desktop.stop()?;
    desktop.save_account_choice("main", AccountVisibility::OnlyWhenCurrent)?;
    desktop.start()?;
    desktop.published(
        "usageAccounts",
        &serde_json::json!({
            "mode_default": "show",
            "accounts": {"alt": "only-when-current", "main": "only-when-current"},
        }),
    )?;
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    wait_for("the current account returns after the restart", || {
        desktop.window(b"Clawd usage")
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn attached_usage_follows_the_pet_restores_free_placement_when_hidden_and_detaches_on_drag()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let bus = tray::SessionBus::start(desktop.directory.path())?;
    desktop.restart()?;
    let service = bus.start_watcher()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-200, -250)?;
    let free = desktop.settled_line(widget)?;
    desktop.choose_floor(500)?;
    desktop.request(ATTACH_USAGE)?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    let attached = wait_for("tag sits under the feet", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((490..510).contains(&geometry.y)).then_some(geometry))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -80)?;
    wait_for("tag follows while Clawd is held", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok((geometry.x < attached.x - 50 && geometry.y < attached.y - 30).then_some(()))
    })?;
    desktop.input(&["mouseup", "1"])?;
    desktop.command().arg("hide").status()?;
    bus.checked(&service, "Desktop pet", false)?;
    wait_for("usage-only mode restores the free position", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == (free.x, free.y)).then_some(()))
    })?;
    assert!(desktop.is_visible(widget)?);
    desktop.menu_row(widget, ROW_PET)?;
    bus.checked(&service, "Desktop pet", true)?;
    desktop.restart()?;
    bus.start_watcher()?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    wait_for("pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("attached tag returns", || desktop.window(b"Clawd usage"))?;
    desktop.drag_attached_tag(widget, -180, -100)?;
    let detached = desktop.settled_line(widget)?;
    desktop.choose_floor(650)?;
    desktop.assert_line_bounds(widget, &detached)?;
    desktop.request(ATTACH_USAGE)?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    desktop.request(RESET_USAGE_POSITION)?;
    desktop.published("usageAttachment", &serde_json::json!("free"))?;
    Ok(())
}

/// The process ids of the settings windows the pet logged opening.
fn opened_settings(log_path: &Path) -> anyhow::Result<Vec<u32>> {
    let log = fs::read_to_string(log_path).unwrap_or_default();
    log.lines()
        .filter_map(|line| line.strip_prefix("opened the settings window (process "))
        .map(|rest| Ok(rest.trim_end_matches(')').parse::<u32>()?))
        .collect()
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn the_settings_window_opens_once_and_applies_a_choice_at_once() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let log_path = desktop.directory.path().join("clawd-stage/desk.log");
    desktop.show()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.menu_row(pet, ROW_SETTINGS)?;
    let settings = wait_for("the settings window appears", || {
        desktop.window(b"Clawd settings")
    })?;
    wait_for("the settings window is painted", || {
        Ok(desktop
            .pixels(settings)?
            .iter()
            .any(|byte| *byte != 0)
            .then_some(()))
    })?;
    desktop.menu_row(pet, ROW_SETTINGS)?;
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        opened_settings(&log_path)?.len(),
        1,
        "one settings window at a time"
    );

    let (x, y) = SETTINGS_HALF_SIZE_POINT;
    desktop.input(&[
        "mousemove",
        "--window",
        &settings.to_string(),
        &x.to_string(),
        &y.to_string(),
        "click",
        "1",
    ])?;
    wait_for("the picked size shrinks Clawd", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.width, geometry.height) == (240, 60)).then_some(()))
    })?;
    desktop.published("scale", &serde_json::json!(0.5))?;
    assert!(
        desktop.is_visible(settings)?,
        "the settings window stays open for the next choice"
    );
    // No window manager hands the window the focus it asks for.
    desktop
        .conn
        .set_input_focus(InputFocus::PARENT, settings, x11rb::CURRENT_TIME)?
        .check()?;
    desktop.input(&["key", "Escape"])?;
    wait_for("Esc closes the settings window", || {
        Ok(desktop.window(b"Clawd settings")?.is_none().then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn restart_replaces_the_running_pet_in_place_and_keeps_a_hidden_one_hidden() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let floor_y = desktop.settled_pet(pet)?.y;

    assert!(desktop.command().arg("restart").status()?.success());
    assert!(
        wait_for("the running pet stops cleanly", || Ok(desktop
            .pet
            .0
            .try_wait()?))?
        .success()
    );
    let pet = wait_for("the restarted pet appears", || desktop.window(b"Clawd"))?;
    assert_eq!(desktop.settled_pet(pet)?.y, floor_y, "he keeps his floor");
    wait_for("the restarted pet takes settings requests", || {
        Ok(desktop
            .directory
            .path()
            .join("clawd-stage/desk.sock")
            .exists()
            .then_some(()))
    })?;

    assert!(desktop.command().arg("hide").status()?.success());
    wait_for("hide unmaps the pet", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    assert!(desktop.command().arg("restart").status()?.success());
    wait_for("a hidden pet restarts hidden beside his usage", || {
        Ok(
            (desktop.window(b"Clawd")?.is_none() && desktop.window(b"Clawd usage")?.is_some())
                .then_some(()),
        )
    })?;

    desktop.show()?;
    let pet = wait_for("show brings him back", || desktop.window(b"Clawd"))?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn restart_replaces_a_legacy_pet_with_this_build_and_keeps_its_arguments_and_environment()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let legacy_path = desktop.directory.path().join("legacy-clawd-stage");
    copy_pet_executable(&legacy_path)?;
    desktop.pet = Process(
        desktop
            .command_from(&legacy_path)
            .arg0("clawd-stage")
            .args(["pet", "--width", "400", "--look", "classic"])
            .env("LEGACY_PET_MARK", "kept")
            .spawn()?,
    );
    wait_for("the legacy pet appears", || desktop.window(b"Clawd"))?;

    assert!(desktop.command().arg("restart").status()?.success());

    assert!(
        wait_for("the legacy pet stops cleanly", || Ok(desktop
            .pet
            .0
            .try_wait()?))?
        .success()
    );
    let pet = wait_for("the restarted pet appears", || desktop.window(b"Clawd"))?;
    let pets = desktop.pet_processes()?;
    assert_eq!(pets.len(), 1, "one pet runs");
    assert_eq!(
        pets[0].executable,
        fs::canonicalize(env!("CARGO_BIN_EXE_mimux-pet"))?
    );
    assert_eq!(
        pets[0].arguments,
        [
            "mimux-pet",
            "pet",
            "--notify-ready",
            "--width",
            "400",
            "--height",
            "120",
            "--look",
            "classic"
        ]
    );
    assert!(
        pets[0]
            .environment
            .iter()
            .any(|entry| entry == "LEGACY_PET_MARK=kept")
    );
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn restart_does_nothing_while_no_pet_runs() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;

    assert!(desktop.command().arg("restart").status()?.success());
    thread::sleep(Duration::from_millis(300));
    assert!(desktop.window(b"Clawd")?.is_none());
    Ok(())
}

impl Desktop {
    /// Opens the sessions dashboard with a click on the usage widget.
    fn open_dashboard(&self) -> anyhow::Result<Window> {
        let line = wait_for("usage line appears", || self.window(b"Clawd usage"))?;
        self.settled_line(line)?;
        self.point_at_widget(line)?;
        self.input(&["click", "1"])?;
        wait_for("the dashboard appears", || self.window(b"Sessions"))
    }

    /// Where `window` shows `color`, as x and y.
    fn points_of(&self, window: Window, color: [u8; 3]) -> anyhow::Result<Vec<(usize, usize)>> {
        let width = usize::from(self.conn.get_geometry(window)?.reply()?.width);
        Ok(self
            .pixels(window)?
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, pixel)| pixel[..3] == color)
            .map(|(index, _)| (index % width, index / width))
            .collect())
    }

    /// The rows the lost-server strip's edge spans in `panel`, or `None` while it shows none.
    fn lost_server_strip(&self, panel: Window) -> anyhow::Result<Option<Range<usize>>> {
        let rows: Vec<usize> = self
            .points_of(panel, STRIP_EDGE_PIXEL)?
            .into_iter()
            .filter(|&(x, _)| x == STRIP_EDGE_X)
            .map(|(_, y)| y)
            .collect();
        Ok(match (rows.first(), rows.last()) {
            (Some(&top), Some(&bottom)) if bottom - top >= STRIP_HEAD_HEIGHT_PX => {
                Some(top..bottom + 1)
            }
            _ => None,
        })
    }

    /// The middle of what `window` shows in `color` inside `region`, or `None` while nothing.
    fn middle_of(
        &self,
        window: Window,
        color: [u8; 3],
        region: impl Fn(usize, usize) -> bool,
    ) -> anyhow::Result<Option<(usize, usize)>> {
        let points: Vec<(usize, usize)> = self
            .points_of(window, color)?
            .into_iter()
            .filter(|&(x, y)| region(x, y))
            .collect();
        let bounds = points.iter().fold(None, |bounds, &(x, y)| {
            let (left, top, right, bottom) = bounds.unwrap_or((x, y, x, y));
            Some((left.min(x), top.min(y), right.max(x), bottom.max(y)))
        });
        Ok(bounds.map(|(left, top, right, bottom)| {
            (usize::midpoint(left, right), usize::midpoint(top, bottom))
        }))
    }

    fn click_in(&self, window: Window, (x, y): (usize, usize)) -> anyhow::Result<()> {
        self.input(&[
            "mousemove",
            "--window",
            &window.to_string(),
            &x.to_string(),
            &y.to_string(),
        ])?;
        self.input(&["click", "1"])
    }

    /// The middle of the dashboard's first Open key, whose arrow is drawn in the muted ink.
    fn first_open_key(&self, dashboard: Window) -> anyhow::Result<Option<(usize, usize)>> {
        let width = usize::from(self.conn.get_geometry(dashboard)?.reply()?.width);
        let keys = width - DASHBOARD_MARGIN_PX - OPEN_KEY_WIDTH_PX..width - DASHBOARD_MARGIN_PX;
        let Some(first_y) = self
            .points_of(dashboard, MUTED_TEXT_PIXEL)?
            .into_iter()
            .find(|&(x, y)| keys.contains(&x) && y > DASHBOARD_BODY_TOP_PX)
            .map(|(_, y)| y)
        else {
            return Ok(None);
        };
        self.middle_of(dashboard, MUTED_TEXT_PIXEL, |x, y| {
            keys.contains(&x) && (first_y..first_y + OPEN_KEY_WIDTH_PX / 2).contains(&y)
        })
    }

    /// The middle of the strip's raised Start server key, or else its clay Retry now key.
    fn strip_key(
        &self,
        panel: Window,
        strip: &Range<usize>,
        color: [u8; 3],
    ) -> anyhow::Result<(usize, usize)> {
        let width = usize::from(self.conn.get_geometry(panel)?.reply()?.width);
        let head = strip.start..strip.start + STRIP_HEAD_HEIGHT_PX;
        self.middle_of(panel, color, |x, y| x > width / 2 && head.contains(&y))?
            .context("the strip shows the key")
    }

    /// Each call the `systemctl` stand-in took.
    fn systemctl_calls(&self) -> Vec<String> {
        let calls = self
            .directory
            .path()
            .join(STAND_IN_DIRECTORY_NAME)
            .join("systemctl.calls");
        fs::read_to_string(calls)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn the_dashboards_open_key_has_clawd_open_the_rows_session_in_mimux_gui() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    ask(&desktop, "alpha")?;
    let dashboard = desktop.open_dashboard()?;
    desktop.watch_startup_messages()?;

    // The asking session heads the board.
    let key = wait_for("the dashboard lists the sessions", || {
        desktop.first_open_key(dashboard)
    })?;
    desktop.click_in(dashboard, key)?;

    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, desktop.gui_open_arguments("alpha"));
    assert_announced(&launch, &desktop.startup_messages()?);
    wait_for("opening a session closes the dashboard", || {
        Ok(desktop.window(b"Sessions")?.is_none().then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_lost_server_unplugs_clawd_and_heads_the_faded_dashboard_with_a_strip_that_starts_it()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let is_unplugged = |desktop: &Desktop| -> anyhow::Result<bool> {
        Ok(!desktop.points_of(pet, PLUG_PIXEL)?.is_empty())
    };
    assert!(!is_unplugged(&desktop)?, "a served Clawd trails no cord");
    let dashboard = desktop.open_dashboard()?;
    wait_for("the dashboard lists the sessions", || {
        desktop.first_open_key(dashboard)
    })?;
    let served_height = desktop.conn.get_geometry(dashboard)?.reply()?.height;
    assert_eq!(desktop.lost_server_strip(dashboard)?, None);

    desktop.mimux.stop()?;
    let strip = poll_until(RECONNECT_TIMEOUT, || desktop.lost_server_strip(dashboard))?
        .context("the strip heads the dashboard")?;
    wait_for("Clawd trails the loose cord", || {
        Ok(is_unplugged(&desktop)?.then_some(()))
    })?;
    wait_for("the dashboard grows by the strip", || {
        Ok((desktop.conn.get_geometry(dashboard)?.reply()?.height > served_height).then_some(()))
    })?;
    assert_eq!(
        desktop
            .first_open_key(dashboard)?
            .filter(|&(_, y)| y > strip.end),
        None,
        "the board waits faded under the strip"
    );

    let start = desktop.strip_key(dashboard, &strip, RAISED_KEY_PIXEL)?;
    desktop.click_in(dashboard, start)?;
    wait_for("Start server starts the registered Mimux service", || {
        Ok(desktop
            .systemctl_calls()
            .contains(&"--user start mimux".to_owned())
            .then_some(()))
    })?;
    assert_eq!(
        desktop.systemctl_calls()[0],
        "--user status mimux",
        "Start server asks whether the service runs first"
    );

    desktop.mimux.restart()?;
    let retry = desktop.strip_key(dashboard, &strip, CLAY_KEY_PIXEL)?;
    desktop.click_in(dashboard, retry)?;
    wait_for("the strip goes once the server answers", || {
        Ok(desktop
            .lost_server_strip(dashboard)?
            .is_none()
            .then_some(()))
    })?;
    poll_until(RECONNECT_TIMEOUT, || {
        Ok((!is_unplugged(&desktop)?).then_some(()))
    })?
    .context("Clawd drops the cord once his link reaches the server again")?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb, xdotool, and dbus-daemon; run `just pet desktop`"]
fn a_lost_server_heads_the_answer_panel_with_the_strip_until_it_answers() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    ask(&desktop, "alpha")?;
    let dashboard = desktop.open_dashboard()?;
    let answer = wait_for("the dashboard offers to answer", || {
        let width = usize::from(desktop.conn.get_geometry(dashboard)?.reply()?.width);
        let cache_column_end = width - DASHBOARD_MARGIN_PX - OPEN_KEY_WIDTH_PX;
        desktop.middle_of(dashboard, CLAY_KEY_PIXEL, |x, y| {
            x > width / 2 && x < cache_column_end && y > DASHBOARD_BODY_TOP_PX
        })
    })?;
    desktop.click_in(dashboard, answer)?;
    let panel = wait_for("the answer panel opens", || {
        desktop.window(b"Question from alpha")
    })?;
    assert_eq!(desktop.lost_server_strip(panel)?, None);

    desktop.mimux.stop()?;
    poll_until(RECONNECT_TIMEOUT, || desktop.lost_server_strip(panel))?
        .context("the strip heads the answer panel")?;

    desktop.mimux.restart()?;
    poll_until(RECONNECT_TIMEOUT, || {
        Ok(match desktop.window(b"Question from alpha")? {
            Some(panel) => desktop.lost_server_strip(panel)?.is_none().then_some(()),
            None => Some(()),
        })
    })?
    .context("the strip goes once the server answers, or the panel with the question it forgot")?;
    desktop.quit_through_the_menu(pet)
}
