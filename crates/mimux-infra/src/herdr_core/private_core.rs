//! A herdr-core of its own, in a disposable home, which tests drive without reaching the user's.
#![allow(clippy::unwrap_used, reason = "test setup")]

use std::{
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use mimux_application::ports::{
    TerminalClient as _, TerminalInput, TerminalSession, TerminalTarget,
};
use mimux_models::{
    ProjectPath, SessionName,
    terminal::{TerminalView, TerminalVisibility, dimensions::TerminalDimensions},
};

use super::HerdrCore;
use crate::multiplexer::{MultiplexerAdapter, tests::fixture_executable};

/// Names the `hc` the tests run, as the server's own override does; tests otherwise search
/// `PATH`.
const HC_BINARY_ENVIRONMENT: &str = "MIMUX_HC_BINARY";
/// The Wayland display the stand-in user manager reports.
const DESKTOP_WAYLAND_DISPLAY: &str = "wayland-private";

/// A core whose home, state, configuration, and socket live in a temporary directory, stopped
/// with its terminals when dropped.
struct PrivateHerdrCore {
    root: tempfile::TempDir,
    hc: PathBuf,
}

impl PrivateHerdrCore {
    /// Prepares a core, which its first command starts; `None` when hc is not installed.
    fn new() -> Option<Self> {
        let hc = std::env::var_os(HC_BINARY_ENVIRONMENT)
            .map(PathBuf::from)
            .or_else(|| {
                std::env::split_paths(&std::env::var_os("PATH")?)
                    .map(|directory| directory.join("hc"))
                    .find(|candidate| candidate.is_file())
            })?;
        let root = tempfile::tempdir().unwrap();
        for directory in ["home", "state", "config", "runtime", "project"] {
            std::fs::create_dir(root.path().join(directory)).unwrap();
        }
        // As on a machine whose `shell` setting places each shell in Mimux's slice, the core runs
        // a configured shell whatever `SHELL` names.
        // Tests wait for the `$ ` prompt set here rather than the box's default for `sh`.
        std::fs::create_dir(root.path().join("config/herdr-core")).unwrap();
        std::fs::write(
            root.path().join("config/herdr-core/config.toml"),
            "shell = [\"/usr/bin/env\", \"PS1=$ \", \"/bin/sh\"]\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(
                root.path().join("runtime"),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            // Stands in for the user manager, whose desktop variables each new terminal takes.
            let busctl = root.path().join("busctl");
            std::fs::write(
                &busctl,
                format!(
                    "#!/bin/sh\nprintf '%s' '{{\"type\":\"as\",\"data\":[\"WAYLAND_DISPLAY={DESKTOP_WAYLAND_DISPLAY}\",\"HOME=/elsewhere\"]}}'\n"
                ),
            )
            .unwrap();
            std::fs::set_permissions(&busctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Some(Self { root, hc })
    }

    /// Drives this core through `executable`, reading the desktop variables from the stand-in.
    fn driver(&self, executable: &'static str) -> HerdrCore {
        HerdrCore::at(executable)
            .with_busctl(self.root.path().join("busctl").to_str().unwrap().to_owned())
    }

    /// The environment every `hc` of this core runs in; a runtime directory other than the
    /// user's keeps hc from starting its core as a service of the user's systemd manager.
    fn environment(&self) -> String {
        let root = self.root.path().display();
        format!(
            "export HOME='{root}/home' XDG_STATE_HOME='{root}/state' \
             XDG_CONFIG_HOME='{root}/config' XDG_RUNTIME_DIR='{root}/runtime'\nunset HC_SOCKET HC_SESSION HC_TERMINAL_ID HC_TERMINAL_SOCKET\n"
        )
    }

    /// An `hc` that drives this core, kept alive by the directory.
    fn executable(&self) -> (tempfile::TempDir, &'static str) {
        fixture_executable(
            "hc",
            &format!("{}exec '{}' \"$@\"", self.environment(), self.hc.display()),
        )
    }

    /// The adapter driving this core, through an executable kept alive by the directory.
    fn client(&self) -> (tempfile::TempDir, MultiplexerAdapter<HerdrCore>) {
        let (fixture, executable) = self.executable();
        (fixture, MultiplexerAdapter::direct(self.driver(executable)))
    }

    fn project(&self) -> ProjectPath {
        ProjectPath::try_new(self.root.path().join("project")).unwrap()
    }

    /// The socket the core listens on once a command starts it.
    fn socket(&self) -> PathBuf {
        self.root.path().join("runtime/herdr-core/default.sock")
    }
}

impl Drop for PrivateHerdrCore {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "{}exec '{}' server stop",
                self.environment(),
                self.hc.display()
            ))
            .output();
    }
}

/// How an attachment's output stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OutputStop {
    /// It ended, as the stream bridge tells the viewer.
    Ended,
    /// It failed, after which the viewer attaches again.
    Failed,
}

/// One attachment's output, read on a thread of its own until the terminal closes.
struct Attachment {
    session: Box<dyn TerminalSession>,
    input: TerminalInput,
    output: Arc<Mutex<Vec<u8>>>,
    stop: Arc<Mutex<Option<OutputStop>>>,
}

impl Attachment {
    fn open(client: &MultiplexerAdapter<HerdrCore>, name: &SessionName) -> Self {
        Self::open_sized(
            client,
            name,
            TerminalDimensions::try_new(80, 24).unwrap(),
            TerminalVisibility::Shown,
        )
    }

    fn open_sized(
        client: &MultiplexerAdapter<HerdrCore>,
        name: &SessionName,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Self {
        let mut session = client
            .open(
                &TerminalTarget::MultiplexerSession {
                    session_name: name.clone(),
                },
                dimensions,
                mimux_models::terminal::TerminalViewer {
                    visibility,
                    phone: false,
                },
            )
            .unwrap();
        let (mut reader, input) = session.take_io().unwrap().into_parts();
        let output = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(Mutex::new(None));
        let collected = Arc::clone(&output);
        let stopped = Arc::clone(&stop);
        std::thread::spawn(move || {
            let stop = collect_output(&mut reader, &collected);
            *stopped.lock().unwrap() = Some(stop);
        });
        Self {
            session,
            input,
            output,
            stop,
        }
    }

    fn shown(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    /// Waits until the attachment's output stops, failing after a bounded wait.
    fn wait_for_stop(&self) -> OutputStop {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(stop) = *self.stop.lock().unwrap() {
                return stop;
            }
            assert!(
                Instant::now() < deadline,
                "the attachment's output did not stop; it showed {:?}",
                self.shown()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn type_text(&self, text: &str) {
        self.input
            .blocking_send(mimux_application::ports::TerminalInputFrame::Typed(
                text.as_bytes().to_vec(),
            ))
            .unwrap();
    }

    /// Waits until the attachment has shown `expected`, failing after a bounded wait.
    fn wait_for(&self, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let shown = String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned();
            if shown.contains(expected) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the attachment did not show {expected:?}; it showed {shown:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn close(self) {
        drop(self.input);
        self.session.shutdown();
    }
}

fn collect_output(reader: &mut (dyn Read + Send), collected: &Mutex<Vec<u8>>) -> OutputStop {
    let mut buffer = [0; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return OutputStop::Ended,
            Ok(read) => collected.lock().unwrap().extend_from_slice(&buffer[..read]),
            Err(_) => return OutputStop::Failed,
        }
    }
}

fn eventually(check: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "{what} did not happen in time");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn name(raw: &str) -> SessionName {
    SessionName::try_new(raw.to_owned()).unwrap()
}

#[test]
fn a_session_streams_resizes_and_keeps_running_for_the_next_adapter() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core sessions: hc is not installed");
        return;
    };
    let (_executable, client) = core.client();
    let work = name("work");

    client.create(&work, &core.project()).unwrap();
    assert_eq!(client.session_names().unwrap(), std::slice::from_ref(&work));
    assert!(
        client
            .target_exists(&TerminalTarget::MultiplexerSession {
                session_name: work.clone()
            })
            .unwrap()
    );
    let attachment = Attachment::open(&client, &work);
    attachment.type_text("pwd; echo shown-$((6 * 7)) desktop-$WAYLAND_DISPLAY home-$HOME\r");
    attachment.wait_for("shown-42");
    attachment.wait_for(&core.project().to_string());
    // The terminal takes the user manager's desktop variables and nothing else of its.
    attachment.wait_for(&format!("desktop-{DESKTOP_WAYLAND_DISPLAY}"));
    attachment.wait_for(&format!("home-{}", core.root.path().join("home").display()));
    attachment
        .session
        .resize(TerminalDimensions::try_new(100, 30).unwrap())
        .unwrap();
    // The resize reaches the program before the keys typed after it.
    attachment.type_text("stty size\r");
    attachment.wait_for("30 100");
    let elsewhere = core.root.path().join("home");
    attachment.type_text(&format!("cd '{}'\r", elsewhere.display()));
    eventually(
        || {
            client
                .cell_working_directory(
                    &work,
                    mimux_models::terminal::TerminalCell { column: 0, row: 0 },
                )
                .unwrap()
                .is_some_and(|directory| directory.as_path() == elsewhere)
        },
        "the working directory change",
    );
    attachment.close();

    // A server restart ends its attachments and starts another adapter on the same core.
    let (_next_executable, next_client) = core.client();
    assert_eq!(
        next_client.session_names().unwrap(),
        std::slice::from_ref(&work)
    );
    let reattached = Attachment::open(&next_client, &work);
    reattached.wait_for("shown-42");
    reattached.close();

    assert!(next_client.delete(&work).unwrap());
    eventually(
        || next_client.session_names().unwrap().is_empty(),
        "the deletion",
    );
    assert!(!next_client.delete(&work).unwrap());
}

#[test]
fn late_viewer_receives_virtual_image_before_its_placeholder_cells() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping virtual images: hc is not installed");
        return;
    };
    let (_executable, client) = core.client();
    let work = name("gallery");
    client.create(&work, &core.project()).unwrap();
    let first = Attachment::open(&client, &work);
    let pixels: Vec<_> = (0..24u8)
        .flat_map(|row| (0..48u8).flat_map(move |column| [row * 10, column * 5, 100]))
        .collect();
    let encoded = STANDARD.encode(pixels);
    let (head, tail) = encoded.split_at(4096);
    let marker = "\u{10eeee}\u{305}\u{305}";
    let upload = format!(
        "\x1b_Ga=T,U=1,q=2,i=7,f=24,s=48,v=24,c=2,r=1,m=1;{head}\x1b\\\x1b_Gm=0;{tail}\x1b\\"
    );
    let cells = format!("\x1b[38;2;0;0;7m{marker}\u{10eeee}\u{305}\u{30d}\x1b[39m");
    std::fs::write(
        core.project().as_path().join("image"),
        format!("{upload}{cells}"),
    )
    .unwrap();
    first.type_text("cat image\r");
    first.wait_for(marker);

    let late = Attachment::open(&client, &work);
    late.wait_for(marker);
    let shown = late.shown();
    let (before_marker, _) = shown.split_once(marker).unwrap();
    let (_, after_upload) = before_marker.split_once(head).unwrap();
    assert!(after_upload.contains(tail));
    assert!(!after_upload.contains("\x1bc"));
    assert!(!after_upload.contains("\x1b_Ga=d"));
    late.close();
    first.close();
}

#[test]
fn a_session_that_ends_leaves_no_terminal_behind() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core sessions: hc is not installed");
        return;
    };
    let (_executable, client) = core.client();
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    assert!(matches!(
        client.create(&work, &core.project()),
        Err(mimux_application::ports::TerminalClientError::AlreadyExists { .. })
    ));

    let attachment = Attachment::open(&client, &work);
    attachment.wait_for("$ ");
    attachment.type_text("exit\r");
    assert_eq!(attachment.wait_for_stop(), OutputStop::Ended);
    attachment.close();

    eventually(
        || client.session_names().unwrap().is_empty(),
        "the session's end",
    );
    client.create(&work, &core.project()).unwrap();
    assert_eq!(client.session_names().unwrap(), [work]);
}

#[tokio::test]
async fn resource_readings_find_the_core_its_holders_and_each_sessions_program() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core resource readings: hc is not installed");
        return;
    };
    let resources = super::HerdrCoreResources::at(core.socket());
    assert_eq!(resources.read_layout().await.unwrap(), None);
    assert!(!core.socket().exists(), "a reading started a core");

    let (_executable, client) = core.client();
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let reading = resources.read_layout().await.unwrap().unwrap();

    let sessions = reading
        .terminals
        .iter()
        .map(|terminal| terminal.session.clone())
        .collect::<Vec<_>>();
    assert_eq!(sessions, [work]);
    assert!(!reading.holder_pids.contains(&reading.core_pid));
    #[cfg(target_os = "linux")]
    {
        // A holder runs each terminal's program.
        let stat =
            std::fs::read_to_string(format!("/proc/{}/stat", reading.terminals[0].pid)).unwrap();
        let parent = stat
            .rsplit_once(") ")
            .and_then(|(_, fields)| fields.split(' ').nth(1))
            .and_then(|parent| parent.parse().ok())
            .map(mimux_models::resource_monitors::ProcessId::new)
            .unwrap();
        assert_eq!(reading.holder_pids, [parent]);
    }
}

/// The text of `terminal`'s screen and history.
fn terminal_text(executable: &str, terminal: &str) -> String {
    let output = std::process::Command::new(executable)
        .args(["read", terminal, "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let read: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    read["text"].as_str().unwrap().to_owned()
}

#[test]
fn alt_w_flips_an_attachment_to_a_scratch_in_the_sessions_folder_that_keeps_running() {
    use mimux_models::terminal::AttachedTerminal;

    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core scratch: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let attachment = Attachment::open(&client, &work);
    let attached_terminal = attachment.session.attached_terminal().unwrap();
    let working_directory = attachment.session.working_directory();
    let shows = |expected: AttachedTerminal| *attached_terminal.borrow() == expected;
    attachment.wait_for("$ ");
    let folder = core.root.path().join("home");
    attachment.type_text(&format!("cd '{}'\r", folder.display()));
    eventually(
        || {
            working_directory
                .current_directory()
                .is_ok_and(|directory| directory.as_path() == folder)
        },
        "the session's folder change",
    );

    attachment.type_text("\x1bw");
    eventually(
        || shows(AttachedTerminal::SCRATCH),
        "the flip to the scratch",
    );
    let mut sessions = client.session_names().unwrap();
    sessions.sort_by(|left, right| left.as_ref().cmp(right.as_ref()));
    assert_eq!(sessions, [name("scratch-work"), work.clone()]);
    assert_eq!(
        working_directory.current_directory().unwrap().as_path(),
        folder,
        "the scratch starts in the session's folder"
    );
    attachment.type_text("sleep 1; echo woke-$((6 * 7))\r");

    attachment.type_text("\x1b[119;3u");
    eventually(|| shows(AttachedTerminal::Session), "the flip back");
    attachment.type_text("\x1b[119;3:3u");
    attachment.type_text("echo back-$((6 * 7))\r");
    eventually(
        || terminal_text(executable, "work").contains("back-42"),
        "typing into the session",
    );
    eventually(
        || terminal_text(executable, "scratch-work").contains("woke-42"),
        "the hidden scratch's program finishing",
    );

    attachment.type_text("\x1b[27;3;119~");
    eventually(|| shows(AttachedTerminal::SCRATCH), "the second flip");
    attachment.wait_for("woke-42");
    attachment.type_text("exit\r");
    eventually(
        || shows(AttachedTerminal::Session),
        "the flip back once the scratch ended",
    );
    eventually(
        || client.session_names().unwrap() == std::slice::from_ref(&work),
        "the scratch's end",
    );
    // The session's repaint follows the flip's erase.
    let after_last_flip = || {
        let output = attachment.shown();
        output
            .rsplit_once("\x1b[2J\x1b[3J")
            .map_or_else(String::new, |(_, after)| after.to_owned())
    };
    eventually(
        || after_last_flip().contains("back-42"),
        "the session's repaint",
    );
    assert!(
        !after_last_flip().contains("woke-42"),
        "the scratch's output reached the viewer after the flip back: {:?}",
        attachment.shown()
    );
    assert!(!terminal_text(executable, "work").contains("woke-42"));
    attachment.close();
}

#[test]
fn a_core_restart_fails_the_stream_and_the_terminal_keeps_running() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core sessions: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let attachment = Attachment::open(&client, &work);
    attachment.type_text("echo before-$((6 * 7))\r");
    attachment.wait_for("before-42");

    let restart = std::process::Command::new(executable)
        .args(["server", "restart"])
        .output()
        .unwrap();
    assert!(restart.status.success(), "{restart:?}");

    assert_eq!(attachment.wait_for_stop(), OutputStop::Failed);
    attachment.close();
    let reattached = Attachment::open(&client, &work);
    reattached.wait_for("before-42");
    reattached.type_text("echo after-$((6 * 7))\r");
    reattached.wait_for("after-42");
    reattached.close();
}

#[test]
fn a_core_restart_while_the_scratch_shows_fails_the_stream() {
    use mimux_models::terminal::AttachedTerminal;

    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core scratch: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let attachment = Attachment::open(&client, &work);
    let attached_terminal = attachment.session.attached_terminal().unwrap();
    attachment.wait_for("$ ");
    attachment.type_text("\x1bw");
    eventually(
        || *attached_terminal.borrow() == AttachedTerminal::SCRATCH,
        "the flip to the scratch",
    );
    attachment.type_text("echo scratch-$((6 * 7))\r");
    attachment.wait_for("scratch-42");

    let restart = std::process::Command::new(executable)
        .args(["server", "restart"])
        .output()
        .unwrap();
    assert!(restart.status.success(), "{restart:?}");

    assert_eq!(attachment.wait_for_stop(), OutputStop::Failed);
    attachment.close();
    let mut sessions = client.session_names().unwrap();
    sessions.sort_by(|left, right| left.as_ref().cmp(right.as_ref()));
    assert_eq!(sessions, [name("scratch-work"), work]);
}

/// The size herdr-core gives `terminal`, as columns and rows.
fn terminal_size(executable: &str, terminal: &str) -> (u64, u64) {
    let output = std::process::Command::new(executable)
        .args(["get", terminal, "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    (
        record["cols"].as_u64().unwrap(),
        record["rows"].as_u64().unwrap(),
    )
}

#[test]
fn a_hidden_attachment_takes_the_size_from_no_one_until_shown() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core sessions: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let dimensions = |columns, rows| TerminalDimensions::try_new(columns, rows).unwrap();
    let shown = Attachment::open(&client, &work);
    shown.wait_for("$ ");
    eventually(
        || terminal_size(executable, "work") == (80, 24),
        "the shown size",
    );

    let hidden = Attachment::open_sized(
        &client,
        &work,
        dimensions(100, 30),
        TerminalVisibility::Hidden,
    );
    hidden.wait_for("$ ");
    hidden.session.resize(dimensions(110, 35)).unwrap();
    // Input a hidden viewer's terminal sends, such as a reply to a query, claims no size either.
    hidden.type_text(" ");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(terminal_size(executable, "work"), (80, 24));

    let visibility = hidden.session.visibility_control();
    visibility.set_view(TerminalView::Shown).unwrap();
    eventually(
        || terminal_size(executable, "work") == (110, 35),
        "the size of the attachment once shown",
    );
    visibility.set_view(TerminalView::Hidden).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        terminal_size(executable, "work"),
        (110, 35),
        "hiding every attachment keeps the size of the one shown last"
    );
    hidden.close();
    shown.close();
}

#[test]
fn a_program_that_asks_for_size_reports_takes_the_terminals_size_whichever_viewer_set_it() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core size reports: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let dimensions = |columns, rows| TerminalDimensions::try_new(columns, rows).unwrap();
    let last_line = || {
        let text = terminal_text(executable, "work");
        text.trim_end()
            .lines()
            .last()
            .unwrap_or_default()
            .to_owned()
    };
    let takes = |size: &str| {
        let report = format!("^[48;{size};0;0");
        eventually(|| last_line() == report, &format!("the report of {size}"));
    };
    let attachment = Attachment::open(&client, &work);
    attachment.wait_for("$ ");

    // Prints each report on a line of its own.
    attachment.type_text("stty -icanon -echo; printf '\\033[?2048h'; tr 't\\033' '\\n^'\r");
    takes("24;80");
    attachment.session.resize(dimensions(62, 19)).unwrap();
    takes("19;62");
    let other = Attachment::open_sized(
        &client,
        &work,
        dimensions(100, 30),
        TerminalVisibility::Shown,
    );
    takes("30;100");
    other.close();
    takes("19;62");

    // A viewer's terminal that sends reports too names its own size, which may not be the
    // terminal's.
    attachment.type_text("\x1b[48;5;6;0;0tviewert");
    eventually(
        || last_line() == "viewer",
        "typing past the viewer's report",
    );

    let attached_terminal = attachment.session.attached_terminal().unwrap();
    attachment.type_text("\x1bw");
    eventually(
        || *attached_terminal.borrow() == mimux_models::terminal::AttachedTerminal::SCRATCH,
        "the flip to the scratch",
    );
    attachment.session.resize(dimensions(70, 20)).unwrap();
    attachment.type_text("\x1bw");
    takes("20;70");
    assert!(!terminal_text(executable, "scratch-work").contains("48;20;70"));
    attachment.close();
}

/// Types `line` into the terminal and presses Enter.
fn send_line(executable: &str, terminal: &SessionName, line: &str) {
    let status = std::process::Command::new(executable)
        .args(["send", terminal.as_ref(), line, "--json"])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

/// The text of the next attention the observer reports, past title updates.
async fn next_attention(observer: &mut super::HerdrCoreObserver) -> String {
    use mimux_application::ports::terminal_activity_client::{
        TerminalOutputEvent, TerminalOutputObserver as _,
    };
    loop {
        let event = observer.next_event().await.unwrap();
        if let TerminalOutputEvent::ProgramAttention(notice) = event {
            return notice.to_string();
        }
        assert_eq!(event, TerminalOutputEvent::TitleSet);
    }
}

#[tokio::test]
async fn status_reports_raise_attention_and_an_ended_terminal_ends_its_observer() {
    use mimux_application::ports::terminal_activity_client::{
        TerminalActivityClient as _, TerminalOutputEvent, TerminalOutputObserver as _,
    };

    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core activity: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let activity = super::HerdrCoreActivity::new(core.driver(executable));

    let panes = activity.inspect_panes().await.unwrap();
    assert_eq!(
        panes
            .iter()
            .map(|pane| &pane.session_name)
            .collect::<Vec<_>>(),
        [&work]
    );
    let mut observer = activity.observe_output(&work).unwrap();
    assert_eq!(
        observer.next_event().await.unwrap(),
        TerminalOutputEvent::Ready
    );
    send_line(
        executable,
        &work,
        r"printf '\033]7501;state=working:app=codex\033\\'; sleep 0.2; printf '\033]7501;state=done:app=codex\033\\'",
    );
    let notice = tokio::time::timeout(Duration::from_secs(10), next_attention(&mut observer))
        .await
        .unwrap();
    assert_eq!(notice, "Codex finished");

    send_line(executable, &work, "exit");
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while observer.next_event().await.is_ok() {}
    })
    .await;
    assert!(ended.is_ok(), "the observer outlived its terminal");
    assert_eq!(activity.inspect_panes().await.unwrap(), []);
    assert!(activity.observe_output(&work).is_err());
}

/// The environment the program of `terminal` started with, failing after a bounded wait for
/// the core's child to become that program.
///
/// Until the child has executed its program, `/proc` shows the core's own environment, and
/// while an exec is loading the new image it shows none.
#[cfg(target_os = "linux")]
fn terminal_environment(
    core: &PrivateHerdrCore,
    executable: &str,
    terminal: &str,
) -> std::collections::BTreeMap<String, String> {
    let output = std::process::Command::new(executable)
        .args(["get", terminal, "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let record: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let pid = record["pid"].as_u64().unwrap();
    let core_image = std::fs::canonicalize(&core.hc).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let environment = loop {
        // While the terminal's launcher execs its program, the kernel can refuse these reads, as
        // it does for a process that is briefly not dumpable, the core's image or an empty
        // environment can show, and an environment read across the exec ends early; one image on
        // both sides of the read shows no exec cut it short.
        let reading = std::fs::read_link(format!("/proc/{pid}/exe")).and_then(|image| {
            let environment = std::fs::read(format!("/proc/{pid}/environ"))?;
            let image_after = std::fs::read_link(format!("/proc/{pid}/exe"))?;
            Ok((image, environment, image_after))
        });
        let last_reading = match reading {
            Ok((image, environment, image_after))
                if image == image_after && image != core_image && !environment.is_empty() =>
            {
                break environment;
            }
            Ok((image, environment, image_after)) => format!(
                "{} bytes of environment between {} and {}",
                environment.len(),
                image.display(),
                image_after.display()
            ),
            Err(error) => {
                assert!(
                    matches!(
                        error.kind(),
                        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
                    ),
                    "reading {terminal}'s process {pid}: {error}"
                );
                error.to_string()
            }
        };
        assert!(
            Instant::now() < deadline,
            "{terminal}'s process {pid} never showed its program's environment; last read: \
             {last_reading}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    environment
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let (name, value) = std::str::from_utf8(entry).ok()?.split_once('=')?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn a_new_session_starts_from_a_clean_login_whoever_started_the_core() {
    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core sessions: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let starting = std::process::Command::new(executable)
        .env("TMUX", "/tmp/tmux-test/default,1,2")
        .env("TMUX_PANE", "%2")
        .env("CLAUDE_CODE_SESSION_ID", "starter")
        .env("SHELL", "/starter/shell")
        .args([
            "run", "--bg", "--name", "starter", "--json", "--", "sleep", "600",
        ])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(starting.success());
    let starter = terminal_environment(&core, executable, "starter");
    assert_eq!(starter.get("TMUX_PANE").map(String::as_str), Some("%2"));
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");

    client.create(&work, &core.project()).unwrap();

    let created = terminal_environment(&core, executable, "work");
    for caller in ["TMUX", "TMUX_PANE", "CLAUDE_CODE_SESSION_ID"] {
        assert!(
            !created.contains_key(caller),
            "{caller} reached the session"
        );
    }
    let login_shell = super::login_environment::login_shell()
        .or_else(|| std::env::var_os("SHELL"))
        .map(|shell| shell.to_string_lossy().into_owned());
    assert_eq!(created.get("SHELL"), login_shell.as_ref());
    assert_eq!(
        terminal_environment(&core, executable, "starter"),
        starter,
        "the starter's program kept running through the restart"
    );
    assert_eq!(
        core.driver(executable).ensure_login_environment(),
        Ok(super::CoreEnvironment::Kept)
    );
}

/// Waits until `pane`'s screen holds a line equal to `expected`, failing after a bounded wait.
async fn screen_line(
    core: &HerdrCore,
    pane: mimux_models::terminal_activity::TerminalPaneId,
    expected: &str,
) -> String {
    use mimux_application::ports::TerminalPaneClient as _;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let screen = core.capture_pane(pane, None).await.unwrap();
        if screen.lines().any(|line| line.trim_end() == expected) {
            return screen;
        }
        assert!(
            Instant::now() < deadline,
            "the screen showed no line {expected:?}; it showed {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn panes_list_read_and_type_into_each_sessions_terminal() {
    use mimux_application::ports::{AgentInputClient as _, TerminalPaneClient as _};
    use mimux_models::{
        agents::{AgentFreeAnswer, AgentInput, AgentKeystroke},
        terminal::{TerminalCaptureLineCount, TerminalInputText, TerminalPaneInput},
    };

    let Some(core) = PrivateHerdrCore::new() else {
        eprintln!("skipping herdr-core panes: hc is not installed");
        return;
    };
    let (_fixture, executable) = core.executable();
    let client = MultiplexerAdapter::direct(core.driver(executable));
    let work = name("work");
    client.create(&work, &core.project()).unwrap();
    let hc = core.driver(executable);

    let sessions = hc.list_panes().await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session_name, work);
    assert_eq!(sessions[0].panes.len(), 1, "a session has one pane");
    let pane = &sessions[0].panes[0];
    assert!(pane.active);
    assert_eq!(
        pane.current_directory
            .as_ref()
            .map(mimux_models::files::AbsolutePath::as_path),
        Some(core.project().as_ref())
    );
    let pane = pane.id;
    screen_line(&hc, pane, "$").await;
    let listed = hc.list_panes().await.unwrap();
    assert!(listed[0].panes[0].runs_shell(), "{listed:?}");

    let text = |text: &str| Some(TerminalInputText::try_new(text.to_owned()).unwrap());
    hc.send_input(
        pane,
        &TerminalPaneInput::try_new(text("echo typed-$((6 * 7))"), Vec::new(), false).unwrap(),
    )
    .await
    .unwrap();
    screen_line(&hc, pane, "$ echo typed-$((6 * 7))").await;
    hc.send_input(
        pane,
        &TerminalPaneInput::try_new(text("x"), vec!["BSpace".parse().unwrap()], true).unwrap(),
    )
    .await
    .unwrap();
    let screen = screen_line(&hc, pane, "typed-42").await;
    assert!(!screen.contains("typed-42x"), "{screen:?}");

    hc.send_agent_input(pane, AgentInput::Line("echo answered"))
        .await
        .unwrap();
    screen_line(&hc, pane, "answered").await;
    let free = AgentFreeAnswer::try_new("echo free".to_owned()).unwrap();
    hc.send_agent_input(
        pane,
        AgentInput::Keystrokes(vec![AgentKeystroke::Text(free), AgentKeystroke::Enter]),
    )
    .await
    .unwrap();
    screen_line(&hc, pane, "free").await;

    let lines = TerminalCaptureLineCount::try_new(3).unwrap();
    assert!(
        hc.capture_pane(pane, Some(lines))
            .await
            .unwrap()
            .contains("typed-42")
    );
    assert!(
        hc.capture_pane(
            mimux_models::terminal_activity::TerminalPaneId::new(99),
            None
        )
        .await
        .is_err()
    );
}
