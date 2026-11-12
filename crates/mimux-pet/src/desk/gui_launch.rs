//! Opens a session in mimux-gui: `mimux-gui --port <port> open <session> [--host <host>]`, on
//! the port of the server Clawd follows. The launch runs detached, in a process group of its own,
//! writing to the desk log; it may become mimux-gui's window itself, so quitting Clawd leaves it
//! running. Each launch is reaped once it exits, and only a few run at once.

use std::{
    ffi::OsString,
    os::unix::{fs::PermissionsExt as _, process::CommandExt as _},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use anyhow::Context as _;
use mimux_models::{HostSession, connections::ConfiguredServerPort};

use super::startup::{StartupId, StartupLaunch, remove_message};

const GUI_PROGRAM: &str = "mimux-gui";
/// Names the executable to run instead of looking for mimux-gui; the desktop tests point it at a
/// stand-in.
const TEST_GUI_VARIABLE: &str = "MIMUX_TEST_GUI";
/// Launches that have not exited yet, beyond which Clawd opens nothing more.
const LAUNCHES_RUNNING_MAX: usize = 8;

/// Where Clawd looks for mimux-gui. He starts from a desktop launcher whose `PATH` may lack
/// `cargo install`'s directory, so that directory follows `PATH`.
#[derive(Clone, Debug)]
struct GuiSearch {
    test_executable: Option<OsString>,
    path: Option<OsString>,
    cargo_home: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl GuiSearch {
    fn from_environment() -> Self {
        Self {
            test_executable: std::env::var_os(TEST_GUI_VARIABLE),
            path: std::env::var_os("PATH"),
            cargo_home: std::env::var_os("CARGO_HOME").map(PathBuf::from),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }

    /// The first of `PATH`'s absolute directories, then `cargo install`'s, that holds an
    /// executable mimux-gui, unless the test variable names one.
    fn find(&self, is_executable: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        if let Some(executable) = self
            .test_executable
            .as_ref()
            .filter(|name| !name.is_empty())
        {
            return Some(PathBuf::from(executable));
        }
        let path_directories = self
            .path
            .iter()
            .flat_map(std::env::split_paths)
            .filter(|directory| directory.is_absolute());
        let cargo_bin = self
            .cargo_home
            .clone()
            .filter(|home| home.is_absolute())
            .or_else(|| {
                self.home
                    .as_ref()
                    .filter(|home| home.is_absolute())
                    .map(|home| home.join(".cargo"))
            })
            .map(|cargo_home| cargo_home.join("bin"));
        path_directories
            .chain(cargo_bin)
            .map(|directory| directory.join(GUI_PROGRAM))
            .find(|candidate| is_executable(candidate))
    }
}

fn is_executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[derive(Clone, Debug)]
pub(super) enum GuiTarget {
    Main,
    Settings,
    Session(HostSession),
}

impl GuiTarget {
    fn label(&self) -> String {
        match self {
            Self::Main => "mimux-gui".to_owned(),
            Self::Settings => "settings".to_owned(),
            Self::Session(session) => session.key(),
        }
    }
}

fn open_command(
    executable: &Path,
    port: Option<ConfiguredServerPort>,
    target: &GuiTarget,
    startup_id: Option<&StartupId>,
) -> Command {
    let mut command = Command::new(executable);
    if let Some(port) = port {
        command.arg("--port").arg(port.get().to_string());
    }
    match target {
        GuiTarget::Main => {}
        GuiTarget::Settings => {
            command.arg("settings");
        }
        GuiTarget::Session(session) => {
            command.arg("open");
            if let Some(host) = session.host() {
                command.arg("--host").arg(host.as_ref());
            }
            command.arg("--").arg(session.name().as_ref());
        }
    }
    command.env_remove("XDG_ACTIVATION_TOKEN");
    match startup_id {
        Some(startup_id) => command.env("DESKTOP_STARTUP_ID", startup_id.as_str()),
        None => command.env_remove("DESKTOP_STARTUP_ID"),
    };
    command.stdin(Stdio::null()).process_group(0);
    command
}

pub(super) fn open_from_cli(target: &GuiTarget) -> anyhow::Result<()> {
    let executable = GuiSearch::from_environment()
        .find(is_executable_file)
        .context("could not find mimux-gui on PATH or in ~/.cargo/bin")?;
    let status = open_command(&executable, None, target, None)
        .status()
        .context("could not start mimux-gui")?;
    anyhow::ensure!(status.success(), "mimux-gui failed: {status}");
    Ok(())
}

fn open_log(log_path: &Path) -> anyhow::Result<(std::fs::File, std::fs::File)> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(log_path)
        .with_context(|| format!("could not open {}", log_path.display()))?;
    let error_log = log.try_clone().context("could not share the desk log")?;
    Ok((log, error_log))
}

/// What the desk tells the X server about a launch: the startup notification messages.
pub(super) trait StartupAnnouncer {
    fn announce(&self, message: &str) -> anyhow::Result<()>;
    /// The X screen the launched window opens on.
    fn screen(&self) -> usize;
}

struct GuiLaunch {
    child: Child,
    /// The session's key, as the log names it.
    session: String,
    startup_id: Option<StartupId>,
}

/// The mimux-gui launches this pet started that have not exited yet.
pub(super) struct GuiLaunches {
    log_path: PathBuf,
    running: Vec<GuiLaunch>,
    startup_count: u32,
}

impl GuiLaunches {
    pub(super) fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            running: Vec::new(),
            startup_count: 0,
        }
    }

    /// Opens `session` in mimux-gui for the server on `port`, announcing the launch for a click at
    /// `time_ms`, and reports whether the launch began. Failures are logged.
    pub(super) fn open(
        &mut self,
        target: &GuiTarget,
        port: Option<ConfiguredServerPort>,
        time_ms: Option<u32>,
        announcer: &impl StartupAnnouncer,
    ) -> bool {
        if self.running.len() >= LAUNCHES_RUNNING_MAX {
            eprintln!(
                "not opening session {} in mimux-gui: {} launches are still running",
                target.label(),
                self.running.len()
            );
            return false;
        }
        let Some(executable) = GuiSearch::from_environment().find(is_executable_file) else {
            eprintln!(
                "could not open session {} in mimux-gui: no mimux-gui on PATH or in ~/.cargo/bin",
                target.label()
            );
            return false;
        };
        let startup_id = time_ms.map(|time_ms| self.announce(time_ms, announcer));
        match self.spawn(&executable, port, target, startup_id.as_ref()) {
            Ok(child) => {
                eprintln!(
                    "opened session {} in mimux-gui (process {})",
                    target.label(),
                    child.id()
                );
                self.running.push(GuiLaunch {
                    child,
                    session: target.label(),
                    startup_id,
                });
                true
            }
            Err(error) => {
                eprintln!(
                    "could not open session {} in mimux-gui: {error:#}",
                    target.label()
                );
                if let Some(startup_id) = &startup_id {
                    withdraw(startup_id, announcer);
                }
                false
            }
        }
    }

    fn announce(&mut self, time_ms: u32, announcer: &impl StartupAnnouncer) -> StartupId {
        self.startup_count = self.startup_count.wrapping_add(1);
        let startup_id = StartupId::new(std::process::id(), self.startup_count, time_ms);
        let launch = StartupLaunch {
            id: &startup_id,
            program: GUI_PROGRAM,
            screen: announcer.screen(),
            time_ms,
        };
        if let Err(error) = announcer.announce(&launch.new_message()) {
            eprintln!("could not announce the mimux-gui launch to the window manager: {error:#}");
        }
        startup_id
    }

    fn spawn(
        &self,
        executable: &Path,
        port: Option<ConfiguredServerPort>,
        target: &GuiTarget,
        startup_id: Option<&StartupId>,
    ) -> anyhow::Result<Child> {
        let (log, error_log) = open_log(&self.log_path)?;
        open_command(executable, port, target, startup_id)
            .stdout(log)
            .stderr(error_log)
            .spawn()
            .with_context(|| format!("could not run {}", executable.display()))
    }

    /// Reaps the launches that exited, withdrawing the startup notification of each that failed.
    pub(super) fn reap(&mut self, announcer: &impl StartupAnnouncer) {
        self.running.retain_mut(|launch| match launch.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) if status.success() => false,
            Ok(Some(status)) => {
                eprintln!(
                    "mimux-gui could not open session {}: {status}",
                    launch.session
                );
                if let Some(startup_id) = &launch.startup_id {
                    withdraw(startup_id, announcer);
                }
                false
            }
            Err(error) => {
                eprintln!(
                    "stopped following the mimux-gui launch for session {} (process {}): {error}",
                    launch.session,
                    launch.child.id()
                );
                false
            }
        });
    }
}

fn withdraw(startup_id: &StartupId, announcer: &impl StartupAnnouncer) {
    if let Err(error) = announcer.announce(&remove_message(startup_id)) {
        eprintln!("could not withdraw the mimux-gui launch: {error:#}");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{cell::RefCell, ffi::OsStr, time::Duration};

    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    fn session(host: Option<&str>, name: &str) -> HostSession {
        let name = SessionName::try_new(name.to_owned()).unwrap();
        match host {
            Some(host) => HostSession::remote(RemoteHost::try_new(host.to_owned()).unwrap(), name),
            None => HostSession::local(name),
        }
    }

    fn port() -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(7690).unwrap()
    }

    fn arguments(command: &Command) -> Vec<&OsStr> {
        command.get_args().collect()
    }

    /// The variables `command` sets, as names and values, and removes, as names without them.
    fn variables(command: &Command) -> Vec<(&OsStr, Option<&OsStr>)> {
        command.get_envs().collect()
    }

    #[test]
    fn the_command_opens_the_session_on_the_links_port_and_names_another_host() {
        let local = open_command(
            Path::new("/bin/mimux-gui"),
            Some(port()),
            &GuiTarget::Session(session(None, "orchard")),
            None,
        );
        let remote = open_command(
            Path::new("/bin/mimux-gui"),
            Some(port()),
            &GuiTarget::Session(session(Some("gus"), "orchard-2")),
            None,
        );

        assert_eq!(
            arguments(&local),
            ["--port", "7690", "open", "--", "orchard"]
        );
        assert_eq!(
            arguments(&remote),
            ["--port", "7690", "open", "--host", "gus", "--", "orchard-2"]
        );
    }

    #[test]
    fn the_command_hands_over_only_the_clicks_startup_id() {
        let startup_id = StartupId::new(9, 2, 31_337);

        let launched = open_command(
            Path::new("/bin/mimux-gui"),
            Some(port()),
            &GuiTarget::Session(session(None, "orchard")),
            Some(&startup_id),
        );
        let untimed = open_command(
            Path::new("/bin/mimux-gui"),
            Some(port()),
            &GuiTarget::Session(session(None, "orchard")),
            None,
        );

        let removed = |name: &'static str| (OsStr::new(name), None);
        assert_eq!(
            variables(&launched),
            [
                (
                    OsStr::new("DESKTOP_STARTUP_ID"),
                    Some(OsStr::new("mimux-pet-9-2_TIME31337"))
                ),
                removed("XDG_ACTIVATION_TOKEN"),
            ],
            "it opens on Wayland with only the click's token"
        );
        assert_eq!(
            variables(&untimed),
            [
                removed("DESKTOP_STARTUP_ID"),
                removed("XDG_ACTIVATION_TOKEN")
            ]
        );
    }

    #[test]
    fn mimux_gui_is_found_on_path_then_where_cargo_installs_it() {
        let installed = |paths: &[&str]| {
            let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            move |candidate: &Path| paths.iter().any(|path| path == candidate)
        };
        let search = GuiSearch {
            test_executable: None,
            path: Some(OsString::from("relative/bin:/usr/bin:/opt/mimux/bin")),
            cargo_home: None,
            home: Some(PathBuf::from("/home/ana")),
        };

        assert_eq!(
            search.find(installed(&[
                "/opt/mimux/bin/mimux-gui",
                "/home/ana/.cargo/bin/mimux-gui"
            ])),
            Some(PathBuf::from("/opt/mimux/bin/mimux-gui"))
        );
        assert_eq!(
            search.find(installed(&["/home/ana/.cargo/bin/mimux-gui"])),
            Some(PathBuf::from("/home/ana/.cargo/bin/mimux-gui"))
        );
        assert_eq!(
            search.find(installed(&["relative/bin/mimux-gui"])),
            None,
            "a relative PATH entry is never searched"
        );
        let cargo_home = GuiSearch {
            cargo_home: Some(PathBuf::from("/srv/cargo")),
            ..search.clone()
        };
        assert_eq!(
            cargo_home.find(installed(&["/srv/cargo/bin/mimux-gui"])),
            Some(PathBuf::from("/srv/cargo/bin/mimux-gui"))
        );
        let stand_in = GuiSearch {
            test_executable: Some(OsString::from("/tmp/stand-in")),
            ..search
        };
        assert_eq!(
            stand_in.find(installed(&["/opt/mimux/bin/mimux-gui"])),
            Some(PathBuf::from("/tmp/stand-in"))
        );
    }

    struct RecordedAnnouncer(RefCell<Vec<String>>);

    impl StartupAnnouncer for RecordedAnnouncer {
        fn announce(&self, message: &str) -> anyhow::Result<()> {
            self.0.borrow_mut().push(message.to_owned());
            Ok(())
        }

        fn screen(&self) -> usize {
            0
        }
    }

    #[test]
    fn a_failed_launch_withdraws_its_startup_id_once_reaped() {
        let directory = tempfile::tempdir().unwrap();
        let mut launches = GuiLaunches::new(directory.path().join("desk.log"));
        let announcer = RecordedAnnouncer(RefCell::new(Vec::new()));
        let startup_id = launches.announce(5, &announcer);
        launches.running.push(GuiLaunch {
            child: Command::new("false").spawn().unwrap(),
            session: "orchard".to_owned(),
            startup_id: Some(startup_id.clone()),
        });
        launches.running.push(GuiLaunch {
            child: Command::new("true").spawn().unwrap(),
            session: "shed".to_owned(),
            startup_id: None,
        });

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !launches.running.is_empty() && std::time::Instant::now() < deadline {
            launches.reap(&announcer);
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(launches.running.is_empty());
        assert_eq!(
            *announcer.0.borrow(),
            [
                StartupLaunch {
                    id: &startup_id,
                    program: GUI_PROGRAM,
                    screen: 0,
                    time_ms: 5,
                }
                .new_message(),
                remove_message(&startup_id),
            ]
        );
    }
}
