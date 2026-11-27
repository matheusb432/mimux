//! Desktop tests that run Clawd on a private Xvfb display against a Mimux server and stand-ins.
//! This root holds the shared fixture; its modules in `desktop/` hold more helpers and the tests
//! by area.

#![cfg(target_os = "linux")]

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use tempfile::TempDir;
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{ErrorKind, xproto::Window},
    rust_connection::RustConnection,
};

#[path = "support/server.rs"]
mod server;

// A test target's root declares modules beside itself, where Cargo would build each as its own
// target, so these name their files in `desktop/`.
#[path = "desktop/control_socket.rs"]
mod control_socket;
#[path = "desktop/gui_launches.rs"]
mod gui_launches;
#[path = "desktop/input.rs"]
mod input;
#[path = "desktop/screen.rs"]
mod screen;

#[path = "desktop/dragging.rs"]
mod dragging;
#[path = "desktop/launch_and_show.rs"]
mod launch_and_show;
#[path = "desktop/menu.rs"]
mod menu;
#[path = "desktop/restart.rs"]
mod restart;
#[path = "desktop/server_link.rs"]
mod server_link;
#[path = "desktop/usage_widget.rs"]
mod usage_widget;
#[path = "desktop/waiting_sessions.rs"]
mod waiting_sessions;
#[path = "desktop/walking_area.rs"]
mod walking_area;

use mimux_models::agents::{
    AgentEvent, AgentQuestion, AgentQuestions, AgentStep, AgentText, AgentToolName,
};
use server::MimuxServer;

/// The menu's text color as a depth-32 window stores it, blue first.
const MENU_TEXT_PIXEL: [u8; 3] = [0xe4, 0xeb, 0xf6];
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
/// Requests the settings picker sends Clawd's control socket.
const FLOOR_BOTTOM: &str = r#"{"request":"floor-bottom"}"#;
const CHOOSE_FLOOR: &str = r#"{"request":"choose-floor"}"#;
const WALK_SCREEN: &str = r#"{"request":"walk-screen"}"#;
const CHOOSE_WALK_RANGE: &str = r#"{"request":"choose-walk-range"}"#;
const RESET_PET_POSITION: &str = r#"{"request":"reset-pet-position"}"#;
const RESET_USAGE_POSITION: &str = r#"{"request":"reset-usage-position"}"#;
const ATTACH_USAGE: &str = r#"{"request":"set-usage-attachment","attachment":"pet-feet"}"#;
const WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_PIXELS: [[u8; 4]; 1] = [[0x57, 0x77, 0xd7, 255]];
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
            message: None,
        },
    )
}
