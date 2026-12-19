#![cfg(target_os = "linux")]

//! Exercises the picker in a PTY against a deliberately delayed desktop on a private bus.

use std::{
    fs::File,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    process::{Child, Command, Stdio},
    time::Duration,
};

use anyhow::Context as _;
use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance},
};
use mimux_wire::ghostty::{
    Action, Catalog, SessionEntry, State,
    desktop_bus::{PATH, name},
};
use nix::{
    fcntl::{FcntlArg, OFlag, fcntl},
    pty::{Winsize, openpty},
};
use tokio::{
    io::unix::AsyncFd,
    sync::{mpsc, oneshot},
    time::timeout,
};

const DEADLINE: Duration = Duration::from_secs(5);
const PORT: u16 = 4848;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Call {
    action: Action,
    reply: oneshot::Sender<State>,
}

struct Desktop {
    calls: mpsc::UnboundedSender<Call>,
}

#[zbus::interface(name = "io.github.mimux.Desktop1")]
impl Desktop {
    #[zbus(name = "Execute")]
    async fn apply_action(&self, input: &str) -> zbus::fdo::Result<String> {
        let action = serde_json::from_str(input)
            .map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        let (reply, receive) = oneshot::channel();
        self.calls
            .send(Call { action, reply })
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        let state = receive
            .await
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        serde_json::to_string(&state).map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }
}

struct Picker {
    process: Process,
    terminal: AsyncFd<File>,
    slave: File,
    directory: tempfile::TempDir,
}

impl Picker {
    fn start(address: &str, arguments: &[&str]) -> anyhow::Result<Self> {
        let directory = tempfile::tempdir()?;
        let pty = openpty(
            Some(&Winsize {
                ws_row: 24,
                ws_col: 100,
                ws_xpixel: 0,
                ws_ypixel: 0,
            }),
            None,
        )?;
        let slave = File::from(pty.slave);
        let process = Command::new(env!("CARGO_BIN_EXE_mimux-cli"))
            .args(["gui", "settings"])
            .args(arguments)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", directory.path())
            .env("XDG_RUNTIME_DIR", directory.path())
            .env("XDG_STATE_HOME", directory.path())
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("MIMUX_PORT", PORT.to_string())
            .env("MIMUX_CONFIG", directory.path().join("config.toml"))
            .env("XDG_CONFIG_HOME", directory.path())
            .env("XDG_DATA_HOME", directory.path())
            .env("TERM", "xterm-256color")
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave.try_clone()?)
            .spawn()?;
        let master = File::from(pty.master);
        fcntl(&master, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
        Ok(Self {
            process: Process(process),
            // SAFETY: The File owns the master and is never replaced while registered.
            terminal: unsafe { AsyncFd::register(master) }?,
            slave,
            directory,
        })
    }

    fn type_keys(&self, keys: &[u8]) -> anyhow::Result<()> {
        self.terminal.get_ref().write_all(keys)?;
        Ok(())
    }

    async fn see(&self, expected: &str) -> anyhow::Result<()> {
        let mut output = Vec::new();
        timeout(DEADLINE, self.read_until(expected, &mut output))
            .await
            .with_context(|| {
                format!(
                    "picker did not render {expected:?}: {}",
                    String::from_utf8_lossy(&output)
                )
            })?
    }

    async fn read_until(&self, expected: &str, output: &mut Vec<u8>) -> anyhow::Result<()> {
        loop {
            let mut ready = self.terminal.readable().await?;
            let mut bytes = [0; 8192];
            match ready.try_io(|terminal| terminal.get_ref().read(&mut bytes)) {
                Ok(Ok(0)) => anyhow::bail!("picker closed before rendering {expected:?}"),
                Ok(Ok(count)) => output.extend_from_slice(&bytes[..count]),
                Ok(Err(error)) => return Err(error.into()),
                Err(_) => continue,
            }
            if String::from_utf8_lossy(output).contains(expected) {
                return Ok(());
            }
        }
    }

    fn resize(&self) -> anyhow::Result<()> {
        let output = Command::new("stty")
            .args(["rows", "12", "cols", "50"])
            .stdin(self.slave.try_clone()?)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "resizing PTY: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(i32::try_from(self.process.0.id())?),
            nix::sys::signal::Signal::SIGWINCH,
        )?;
        Ok(())
    }

    async fn exited(&mut self) -> anyhow::Result<()> {
        let status = timeout(DEADLINE, self.wait_for_exit())
            .await
            .context("picker did not exit")??;
        anyhow::ensure!(status.success(), "picker exited with {status}");
        Ok(())
    }

    async fn wait_for_exit(&mut self) -> std::io::Result<std::process::ExitStatus> {
        loop {
            if let Some(status) = self.process.0.try_wait()? {
                return Ok(status);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

fn state() -> State {
    State {
        schema_version: 1,
        profile: 1,
        catalog: Catalog {
            profiles: Vec::new(),
            sessions: vec![SessionEntry {
                project: "ALP".to_owned(),
                project_name: "Alpha".to_owned(),
                session: "alpha".to_owned(),
                live: true,
                in_profile: true,
                color: "#5fb3a1".to_owned(),
                host: None,
                host_offer: false,
            }],
        },
        tabs: Vec::new(),
        stopped: Vec::new(),
        connected: true,
        message: "Synced".to_owned(),
        appearance: Appearance::default(),
        inherited: InheritedAppearance {
            font: None,
            font_size_points: 14,
            theme: None,
            padding_points: 0,
            opacity_percent: 100,
            shaders: Vec::new(),
            animate: mimux_models::ghostty::config::CustomShaderAnimation::Disabled,
            shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
        },
        previewing: false,
        preview_owner: None,
        tab_title_mode: TerminalTabTitleMode::Name,
        remote_tabs: Vec::new(),
        remote_stopped: Vec::new(),
        offline_hosts: Vec::new(),
    }
}

async fn next(calls: &mut mpsc::UnboundedReceiver<Call>) -> anyhow::Result<Call> {
    timeout(DEADLINE, calls.recv())
        .await
        .context("picker did not send its request")?
        .context("desktop fixture closed")
}

#[tokio::test]
#[ignore = "requires dbus-daemon and stty; run just test -p mimux-cli --test integration settings_picker:: --run-ignored all"]
async fn delayed_desktop_keeps_input_and_resize_live_and_serializes_changes() -> anyhow::Result<()>
{
    let mut daemon = Process(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().context("missing bus output")?)
        .read_line(&mut address)?;
    let (sender, mut calls) = mpsc::unbounded_channel();
    let _bus = zbus::connection::Builder::address(address.trim())?
        .name(name(PORT))?
        .serve_at(PATH, Desktop { calls: sender })?
        .build()
        .await?;

    // Even the very first state request must not delay drawing or quitting.
    let mut startup = Picker::start(address.trim(), &[])?;
    let initial = next(&mut calls).await.context("initial state")?;
    anyhow::ensure!(matches!(initial.action, Action::State));
    startup.see("Desktop").await?;
    startup.type_keys(b"\x03")?;
    startup.exited().await?;
    drop(initial);

    let mut picker = Picker::start(address.trim(), &[])?;
    let initial = next(&mut calls).await.context("initial state")?;
    initial
        .reply
        .send(state())
        .map_err(|_| anyhow::anyhow!("picker lost initial response"))?;
    picker.see("alpha").await?;
    let delayed_read = next(&mut calls).await.context("periodic state refresh")?;
    anyhow::ensure!(matches!(delayed_read.action, Action::State));
    picker.type_keys(b"z")?;
    picker.see("No session").await?;
    picker.resize()?;
    picker.see("\x1b[2J").await?;

    // A command supersedes a background read. Further commands cannot overtake that write.
    picker.type_keys(b"\x1b[15~")?;
    let mutation = next(&mut calls).await.context("explicit refresh command")?;
    anyhow::ensure!(matches!(mutation.action, Action::Refresh));
    picker.type_keys(b"\x1b[15~")?;
    picker.see("Wait for the current request").await?;
    anyhow::ensure!(
        timeout(Duration::from_millis(100), calls.recv())
            .await
            .is_err(),
        "overlapping mutation"
    );
    picker.type_keys(b"\x03")?;
    picker.see("Finishing").await?;
    anyhow::ensure!(
        picker.process.0.try_wait()?.is_none(),
        "quit abandoned a mutation"
    );
    mutation
        .reply
        .send(state())
        .map_err(|_| anyhow::anyhow!("picker abandoned the mutation response"))?;
    picker.exited().await?;
    drop(delayed_read);

    // A desktop's settings tab opens the picker on its Appearance section.
    let mut appearance = Picker::start(address.trim(), &["--section", "appearance"])?;
    let initial = next(&mut calls).await.context("initial state")?;
    initial
        .reply
        .send(state())
        .map_err(|_| anyhow::anyhow!("picker lost initial response"))?;
    appearance.see("Font size").await?;
    appearance.type_keys(b"\x03")?;
    appearance.exited().await?;

    pet_controls_reach_the_running_pet(address.trim(), &mut calls).await
}

async fn pet_controls_reach_the_running_pet(
    address: &str,
    calls: &mut mpsc::UnboundedReceiver<Call>,
) -> anyhow::Result<()> {
    let mut pet = Picker::start(address, &["--section", "pet"])?;
    let runtime = pet.directory.path().join("mimux-pet");
    std::fs::create_dir(&runtime)?;
    let socket = tokio::net::UnixDatagram::bind(runtime.join("desk.sock"))?;
    std::fs::write(
        runtime.join("desk-settings.json"),
        serde_json::to_vec(&serde_json::json!({
            "isPetVisible": true,
            "isUsageVisible": true,
            "scale": 1,
            "usageStyle": "card",
            "usageAttachment": "free",
            "isUsageFiveHourShown": false,
            "usageScale": 100,
            "floor": "screen-bottom",
            "walking": "default-width"
        }))?,
    )?;
    next(calls)
        .await?
        .reply
        .send(state())
        .map_err(|_| anyhow::anyhow!("picker lost initial response"))?;
    pet.see("Pet size").await?;
    pet.type_keys(b"\x1b[B\x1b[C")?;
    let mut request = [0; 1024];
    let count = timeout(DEADLINE, socket.recv(&mut request)).await??;
    anyhow::ensure!(
        serde_json::from_slice::<mimux_wire::pet::DeskRequest>(&request[..count])?
            == mimux_wire::pet::DeskRequest::SetScale {
                scale: mimux_wire::pet::Scale::OneAndHalf,
            },
        "Pet size did not reach the control socket"
    );
    pet.type_keys(b"\x1b[B\x1b[C")?;
    let count = timeout(DEADLINE, socket.recv(&mut request)).await??;
    anyhow::ensure!(
        serde_json::from_slice::<mimux_wire::pet::DeskRequest>(&request[..count])?
            == mimux_wire::pet::DeskRequest::SetLook {
                look: mimux_wire::pet::PetLook::MintSprout,
            },
        "Pet look should advance from the default when the published settings omit the look"
    );
    pet.type_keys(b"\x03")?;
    pet.exited().await?;
    Ok(())
}
