//! `mimux uninstall` with stand-ins for `systemctl` and `tailscale`, in an environment that holds
//! only the fixture's folders and programs, so no step reaches this machine's service, tailnet, or
//! Claude Code and Codex homes.

use std::{
    fs::File,
    io::{Read as _, Write as _},
    net::TcpListener,
    process::{ExitStatus, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::*;

/// A `tailscale` whose node status and Serve configuration are the files
/// `MIMUX_TEST_TAILSCALE_STATUS` and `MIMUX_TEST_SERVE_CONFIG` name; turning the root handler off
/// leaves the configuration of `<that file>.after-off`.
const TAILSCALE_STAND_IN: &str = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MIMUX_TEST_TAILSCALE_LOG"
case "$*" in
  version) printf '1.102.2\n' ;;
  'status --json') cat "$MIMUX_TEST_TAILSCALE_STATUS" ;;
  'serve status --json') cat "$MIMUX_TEST_SERVE_CONFIG" ;;
  'serve --https=443 --set-path=/ off') cp "$MIMUX_TEST_SERVE_CONFIG.after-off" "$MIMUX_TEST_SERVE_CONFIG" ;;
  *) printf 'unexpected tailscale arguments: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

/// A connected node whose name the Serve configurations below use.
const RUNNING_NODE: &str = r#"{"BackendState":"Running","Self":{"Online":true,"DNSName":"box.example.ts.net.","TailscaleIPs":["100.64.0.5"],"CapMap":{"https":null}},"CurrentTailnet":{"MagicDNSEnabled":true},"CertDomains":["box.example.ts.net"]}"#;

/// A node that Tailscale stopped, as `tailscale down` leaves it.
const STOPPED_NODE: &str =
    r#"{"BackendState":"Stopped","Self":{"Online":false,"DNSName":"box.example.ts.net."}}"#;

/// A `systemctl` that keeps a failed unit loaded after its file is gone, until `reset-failed`.
const SYSTEMCTL_KEEPING_A_FAILED_UNIT: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
case "$*" in
  '--user status mimux') [ "$(cat "$MIMUX_TEST_SERVICE_STATE")" = failed ] && exit 3; exit 4 ;;
  '--user daemon-reload') ;;
  '--user reset-failed mimux.service') printf 'forgotten\n' > "$MIMUX_TEST_SERVICE_STATE" ;;
  *) printf 'unexpected systemctl arguments: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

/// A `systemctl` whose running service fails to stop.
const SYSTEMCTL_FAILING_STOP: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
case "$*" in
  '--user status mimux') exit 0 ;;
  '--user stop mimux') printf 'Job for mimux.service failed.\n' >&2; exit 1 ;;
  *) exit 64 ;;
esac
"#;

/// A `systemctl` that cannot reach the user's manager, as in a shell outside the user's login
/// session, with the wording of current systemd.
const SYSTEMCTL_WITHOUT_A_USER_BUS: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
printf 'Failed to connect to user scope bus via local transport: $DBUS_SESSION_BUS_ADDRESS and $XDG_RUNTIME_DIR not defined\n' >&2
exit 1
"#;

/// A Serve handler of another program's, on another port, which uninstalling keeps.
fn other_serve() -> Value {
    json!({
        "TCP": {"8443": {"HTTPS": true}},
        "Web": {"box.example.ts.net:8443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:9000"}}}}
    })
}

/// [`other_serve`] with Mimux on `port` at the root of HTTPS.
fn mimux_beside_other_serve(port: u16) -> Value {
    let mut serve = other_serve();
    serve["TCP"]["443"] = json!({"HTTPS": true});
    serve["Web"]["box.example.ts.net:443"] =
        json!({"Handlers": {"/": {"Proxy": format!("http://127.0.0.1:{port}")}}});
    serve
}

impl Fixture {
    fn home(&self) -> PathBuf {
        self.directory.path().join("home")
    }

    fn state_home(&self) -> PathBuf {
        self.directory.path().join("state")
    }

    fn serve_config(&self) -> PathBuf {
        self.directory.path().join("serve.json")
    }

    fn tailscale_log(&self) -> PathBuf {
        self.directory.path().join("tailscale.log")
    }

    fn tailscale_status(&self) -> PathBuf {
        self.directory.path().join("tailscale-status.json")
    }

    fn database(&self) -> PathBuf {
        self.data_home.join("mimux/mimux.db")
    }

    /// Drops the `tailscale` stand-in, so `PATH` reaches none.
    fn without_tailscale(&self) -> TestResult {
        fs::remove_file(self.bin_directory.join("tailscale"))?;
        Ok(())
    }

    /// `mimux` with only the fixture's environment: its folders, the stand-ins, and the tools they
    /// run, and the configuration in its default place beneath `XDG_CONFIG_HOME`.
    fn isolated_mimux(&self, arguments: &[&str]) -> TestResult<Command> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mimux"));
        command
            .env_clear()
            .env(
                "PATH",
                std::env::join_paths([self.bin_directory.clone(), self.tools()?])?,
            )
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", &self.xdg_config_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env("XDG_STATE_HOME", self.state_home())
            .env("XDG_CACHE_HOME", self.directory.path().join("cache"))
            .env("XDG_RUNTIME_DIR", self.directory.path().join("xdg-runtime"))
            .env(
                "MIMUX_RUNTIME_DIR",
                self.directory.path().join("mimux-runtime"),
            )
            .env("MIMUX_TEST_SERVICE_STATE", &self.service_state)
            .env("MIMUX_TEST_SYSTEMCTL_LOG", &self.systemctl_log)
            .env("MIMUX_TEST_SERVE_CONFIG", self.serve_config())
            .env("MIMUX_TEST_TAILSCALE_LOG", self.tailscale_log())
            .env("MIMUX_TEST_TAILSCALE_STATUS", self.tailscale_status())
            .args(arguments);
        Ok(command)
    }

    /// Sets Mimux up on `port`, which no server of this machine's listens on.
    fn set_up(&self, port: u16) -> TestResult {
        succeeded(&mut self.isolated_mimux(&[
            "--port",
            &port.to_string(),
            "setup",
            "--name",
            "desk",
        ])?)?;
        Ok(())
    }

    /// Serves Mimux on `port` at the root of HTTPS beside [`other_serve`] on a connected node.
    fn serve_mimux_beside_another_handler(&self, port: u16) -> TestResult {
        self.use_tailscale(RUNNING_NODE, &mimux_beside_other_serve(port))
    }

    /// Has the `tailscale` stand-in report `node` and `serve`, which turning the root handler
    /// off leaves as [`other_serve`].
    fn use_tailscale(&self, node: &str, serve: &Value) -> TestResult {
        self.write_executable("tailscale", TAILSCALE_STAND_IN)?;
        fs::write(self.tailscale_status(), node)?;
        fs::write(self.serve_config(), serve.to_string())?;
        fs::write(
            self.directory.path().join("serve.json.after-off"),
            other_serve().to_string(),
        )?;
        Ok(())
    }

    /// Claude Code and Codex homes with a setting of the user's own and what `mimux agents
    /// install` registers.
    fn install_agent_hooks(&self) -> TestResult {
        let home = self.home();
        fs::create_dir_all(home.join(".claude"))?;
        fs::create_dir_all(home.join(".codex"))?;
        fs::write(home.join(".claude/settings.json"), r#"{"theme": "dark"}"#)?;
        succeeded(&mut self.isolated_mimux(&["agents", "install"])?)?;
        assert!(
            self.agent_files_mention_mimux()?,
            "agents install wrote no hooks"
        );
        Ok(())
    }

    /// Whether any of the agent files `mimux agents install` writes still names mimux or pwf.
    fn agent_files_mention_mimux(&self) -> TestResult<bool> {
        let home = self.home();
        for file in [
            home.join(".claude/settings.json"),
            home.join(".claude.json"),
            home.join(".codex/hooks.json"),
            home.join(".codex/config.toml"),
        ] {
            let contents = fs::read_to_string(&file)?;
            if contents.contains("mimux") || contents.contains("pwf-mcp") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Runs `mimux uninstall --purge` with a terminal as its input, answering its question with
    /// `answer`, and returns how it ended and what it wrote to stderr.
    fn purge_answering(&self, answer: &str) -> TestResult<(ExitStatus, String)> {
        let pty = nix::pty::openpty(None, None)?;
        let mut controller = File::from(pty.master);
        let mut child = self
            .isolated_mimux(&["uninstall", "--purge"])?
            .stdin(File::from(pty.slave))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        controller.write_all(answer.as_bytes())?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill()?;
                child.wait()?;
                return Err("mimux uninstall did not end within 30 seconds".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut prompt = String::new();
        child
            .stderr
            .take()
            .ok_or("mimux has no error pipe")?
            .read_to_string(&mut prompt)?;
        Ok((status, prompt))
    }
}

/// Runs `command` and returns its output, failing unless it succeeds.
fn succeeded_output(command: &mut Command) -> TestResult<Output> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("{command:?} failed: {}", stderr(&output)).into());
    }
    Ok(output)
}

/// Runs `command` and returns its stdout, failing unless it succeeds.
fn succeeded(command: &mut Command) -> TestResult<String> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("{command:?} failed: {}", stderr(&output)).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn write_file(path: &Path, contents: &str) -> TestResult {
    fs::create_dir_all(path.parent().ok_or("the path has no parent")?)?;
    fs::write(path, contents)?;
    Ok(())
}

fn read_json(path: &Path) -> TestResult<Value> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

#[test]
fn uninstalling_removes_the_service_the_serve_mapping_and_agent_hooks_and_keeps_the_data()
-> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.serve_mimux_beside_another_handler(port)?;
    fixture.install_agent_hooks()?;
    let kept = [
        fixture.xdg_config_home.join("mimux/config.toml"),
        fixture.data_home.join("mimux/mimux.db"),
        fixture.state_home().join("mimux/logs/mimux-server.jsonl"),
    ];
    write_file(&kept[1], "database")?;
    write_file(&kept[2], "log")?;
    fs::write(&fixture.service_state, "running\n")?;
    fs::write(&fixture.systemctl_log, "")?;

    let uninstalled = succeeded(&mut fixture.isolated_mimux(&["uninstall"])?)?;

    assert_eq!(
        fs::read_to_string(&fixture.systemctl_log)?,
        format!(
            "--user status mimux\n--user stop mimux\n--user disable {}\n--user daemon-reload\n\
             --user status mimux\n",
            fixture.unit_path().display()
        )
    );
    assert!(!fixture.unit_path().exists());
    assert_eq!(read_json(&fixture.serve_config())?, other_serve());
    assert!(!fixture.agent_files_mention_mimux()?);
    assert_eq!(
        read_json(&fixture.home().join(".claude/settings.json"))?["theme"],
        "dark"
    );
    for path in &kept {
        assert!(path.exists(), "{} was deleted", path.display());
    }
    assert!(
        uninstalled.contains("mimux uninstall --purge"),
        "{uninstalled}"
    );

    let again = succeeded(&mut fixture.isolated_mimux(&["uninstall"])?)?;
    assert!(again.contains("not registered"), "{again}");
    assert_eq!(
        fs::read_to_string(&fixture.systemctl_log)?
            .matches("--user disable")
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(fixture.tailscale_log())?
            .matches(" off")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn purging_deletes_only_mimux_folders_and_needs_yes_without_a_terminal() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    let cache = fixture.directory.path().join("cache/mimux");
    let mimux_folders = [
        fixture.xdg_config_home.join("mimux"),
        fixture.data_home.join("mimux"),
        fixture.state_home().join("mimux"),
        cache.join("gui"),
    ];
    write_file(&mimux_folders[0].join("gui/7681/window.log"), "window")?;
    write_file(&mimux_folders[1].join("mimux.db"), "database")?;
    write_file(&mimux_folders[1].join("backups/workspace.tar"), "backup")?;
    write_file(&mimux_folders[2].join("logs/mimux-server.jsonl"), "log")?;
    write_file(&mimux_folders[2].join("monitors/m1.json"), "recording")?;
    write_file(&mimux_folders[3].join("remote-files/x"), "copy")?;
    let uploads = fixture.data_home.join("uploads");
    let staged = uploads.join(format!("{}.part", "0123456789abcdef".repeat(2)));
    write_file(&staged, "partial")?;
    let others = [
        fixture.xdg_config_home.join("other-app/config.toml"),
        fixture.data_home.join("git-tools/config.toml"),
        fixture.data_home.join("pwf/pwf.sqlite3"),
        fixture.state_home().join("other-app/log"),
        uploads.join("someone-elses-notes.txt"),
        uploads.join("other-app/file"),
        uploads.join("notes.part"),
    ];
    for path in &others {
        write_file(path, "not mimux's")?;
    }
    let systemctl_calls = fs::read_to_string(&fixture.systemctl_log)?;

    let unconfirmed = fixture
        .isolated_mimux(&["uninstall", "--purge"])?
        .stdin(Stdio::null())
        .output()?;

    assert_eq!(
        unconfirmed.status.code(),
        Some(2),
        "{}",
        stderr(&unconfirmed)
    );
    let refusal = stderr(&unconfirmed);
    assert!(refusal.contains("--yes"), "{refusal}");
    assert!(
        refusal.contains(&mimux_folders[1].display().to_string()),
        "{refusal}"
    );
    assert!(
        refusal.contains(&format!(
            "the unfinished upload Mimux staged in {} (*.part)",
            uploads.display()
        )),
        "{refusal}"
    );
    assert!(
        !refusal.contains(&format!("{} and everything in it", uploads.display())),
        "{refusal}"
    );
    assert!(
        refusal.contains(&format!(
            "{} and everything in it (logs and resource monitor recordings)",
            mimux_folders[2].display()
        )),
        "{refusal}"
    );
    assert!(
        refusal.contains(
            "the database, with the git module's review comments and settings and the tasks \
             module's projects and task history"
        ),
        "{refusal}"
    );
    assert_eq!(fs::read_to_string(&fixture.systemctl_log)?, systemctl_calls);
    assert!(fixture.unit_path().exists());
    assert!(mimux_folders.iter().all(|folder| folder.exists()));

    let purged =
        succeeded_output(&mut fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;

    for folder in &mimux_folders {
        assert!(!folder.exists(), "{} was kept", folder.display());
    }
    assert!(!cache.exists());
    assert!(!staged.exists());
    for path in &others {
        assert!(path.exists(), "{} was deleted", path.display());
    }
    assert!(!fixture.unit_path().exists());
    let warning = stderr(&purged);
    assert!(
        warning.contains("found no `tailscale` command"),
        "{warning}"
    );
    assert!(
        warning.contains(&format!("mimux --port {port} tailscale disable")),
        "{warning}"
    );
    Ok(())
}

#[test]
fn purging_deletes_mimux_guis_cache_and_keeps_the_build_caches_beside_it() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    let cache = fixture.directory.path().join("cache/mimux");
    let gui_caches = [cache.join("gui"), cache.join("shader-pictures")];
    write_file(&gui_caches[0].join("remote-files/x"), "copy")?;
    write_file(&gui_caches[1].join("p.png"), "picture")?;
    let build_caches = [
        cache.join("zig-cc/1657906c4d8f8bae/zig-cc"),
        cache.join("ghostty-vt/abc123/zig-pkg/p"),
    ];
    for path in &build_caches {
        write_file(path, "build cache")?;
    }

    let unconfirmed = fixture
        .isolated_mimux(&["uninstall", "--purge"])?
        .stdin(Stdio::null())
        .output()?;

    let listing = stderr(&unconfirmed);
    assert!(
        listing.contains(&format!(
            "{} and everything in it (mimux-gui's cache)",
            gui_caches[0].display()
        )),
        "{listing}"
    );
    assert!(
        !listing.contains(&format!("{} and everything in it", cache.display())),
        "{listing}"
    );

    let purged = succeeded(&mut fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;

    assert!(gui_caches.iter().all(|folder| !folder.exists()));
    for path in &build_caches {
        assert!(path.exists(), "{} was deleted", path.display());
    }
    assert!(
        purged.contains(&format!(
            "Kept {}, which holds files that are not mimux-gui's.",
            cache.display()
        )),
        "{purged}"
    );
    Ok(())
}

#[test]
fn purging_keeps_the_folders_while_the_database_is_open_or_the_port_is_unknown() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    let database = fixture.database();
    write_file(&database, "database")?;
    let configuration = fixture.xdg_config_home.join("mimux/config.toml");
    let configured = fs::read_to_string(&configuration)?;
    let holder = File::open(&database)?;

    for (case, contents, environment_port) in [
        ("not TOML", "this is [not toml\n", None),
        ("an invalid port", "[server]\nport = 0\n", None),
        (
            "an invalid MIMUX_PORT",
            configured.as_str(),
            Some("notaport"),
        ),
    ] {
        fs::write(&configuration, contents)?;
        let mut command = fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?;
        if let Some(value) = environment_port {
            command.env("MIMUX_PORT", value);
        }

        let unknown = command.output()?;

        assert_eq!(
            unknown.status.code(),
            Some(2),
            "{case}: {}",
            stderr(&unknown)
        );
        assert!(
            stderr(&unknown).contains("--port"),
            "{case}: {}",
            stderr(&unknown)
        );
        assert!(database.exists(), "{case}: the database was deleted");
        assert!(
            fixture.unit_path().exists(),
            "{case}: the service was removed"
        );
    }
    fs::write(&configuration, &configured)?;

    let held = fixture
        .isolated_mimux(&["uninstall", "--purge", "--yes"])?
        .output()?;

    assert_eq!(held.status.code(), Some(4), "{}", stderr(&held));
    assert!(
        stderr(&held).contains("is still open in pid"),
        "{}",
        stderr(&held)
    );
    assert!(database.exists());

    drop(holder);
    succeeded(&mut fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;

    assert!(!database.exists());
    Ok(())
}

#[test]
fn purging_removes_a_linked_folder_and_keeps_what_it_points_to() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    let moved = fixture.directory.path().join("elsewhere/mimux-data");
    write_file(&moved.join("mimux.db"), "database")?;
    write_file(&moved.join("backups/workspace.tar"), "backup")?;
    let data = fixture.data_home.join("mimux");
    if data.exists() {
        fs::remove_dir_all(&data)?;
    }
    fs::create_dir_all(&fixture.data_home)?;
    std::os::unix::fs::symlink(&moved, &data)?;

    let unconfirmed = fixture
        .isolated_mimux(&["uninstall", "--purge"])?
        .stdin(Stdio::null())
        .output()?;

    let listing = stderr(&unconfirmed);
    assert!(
        listing.contains(&format!(
            "the link {} (data), keeping {}",
            data.display(),
            moved.display()
        )),
        "{listing}"
    );

    let purged = succeeded(&mut fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;

    assert!(
        purged.contains(&format!("Removed the link {}", data.display())),
        "{purged}"
    );
    assert!(data.symlink_metadata().is_err());
    assert!(moved.join("mimux.db").exists());
    assert!(moved.join("backups/workspace.tar").exists());
    Ok(())
}

#[test]
fn purging_deletes_a_named_configuration_inside_its_folders_and_keeps_one_outside() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    let port = unused_port()?;
    for (named, kept) in [
        (fixture.xdg_config_home.join("mimux/alt.toml"), false),
        (fixture.directory.path().join("elsewhere/alt.toml"), true),
    ] {
        write_file(&named, &format!("[server]\nport = {port}\n"))?;
        write_file(&fixture.database(), "database")?;
        let unconfirmed = fixture
            .isolated_mimux(&["uninstall", "--purge"])?
            .env("MIMUX_CONFIG", &named)
            .stdin(Stdio::null())
            .output()?;

        let purged = succeeded(
            fixture
                .isolated_mimux(&["uninstall", "--purge", "--yes"])?
                .env("MIMUX_CONFIG", &named),
        )?;

        let listing = stderr(&unconfirmed);
        assert_eq!(
            listing.contains(&format!(
                "{}, the configuration MIMUX_CONFIG names, with its folder",
                named.display()
            )),
            !kept,
            "{listing}"
        );
        assert_eq!(named.exists(), kept, "{}", named.display());
        assert_eq!(
            purged.contains(&format!("Kept {}", named.display())),
            kept,
            "{purged}"
        );
    }
    Ok(())
}

#[test]
fn purging_again_finds_everything_gone_without_checking_the_port() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    write_file(&fixture.database(), "database")?;
    let cache = fixture.directory.path().join("cache/mimux");
    write_file(&cache.join("gui/remote-files/x"), "copy")?;
    let build_cache = cache.join("zig-cc/1657906c4d8f8bae/zig-cc");
    write_file(&build_cache, "compiler wrapper")?;
    succeeded(&mut fixture.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;

    let again = succeeded(
        fixture
            .isolated_mimux(&["uninstall", "--purge", "--yes"])?
            .env("MIMUX_PORT", listener.local_addr()?.port().to_string()),
    )?;

    assert!(
        again.contains("Mimux's configuration, data, logs, and caches are already gone."),
        "{again}"
    );
    assert!(build_cache.exists());
    Ok(())
}

#[test]
fn uninstalling_forgets_a_unit_systemd_keeps_after_its_file_is_gone() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.write_executable("systemctl", SYSTEMCTL_KEEPING_A_FAILED_UNIT)?;
    fs::write(&fixture.service_state, "failed\n")?;

    let uninstalled = succeeded(&mut fixture.isolated_mimux(&["uninstall"])?)?;

    assert!(
        uninstalled.contains("Removed the systemd user unit"),
        "{uninstalled}"
    );
    assert_eq!(
        fs::read_to_string(&fixture.systemctl_log)?,
        "--user status mimux\n--user daemon-reload\n--user status mimux\n\
         --user reset-failed mimux.service\n"
    );
    let again = succeeded(&mut fixture.isolated_mimux(&["uninstall"])?)?;
    assert!(again.contains("not registered"), "{again}");
    Ok(())
}

#[test]
fn a_stopped_tailscale_stops_uninstalling_only_while_serve_maps_mimux() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.use_tailscale(STOPPED_NODE, &other_serve())?;

    let unmapped = succeeded(&mut fixture.isolated_mimux(&["uninstall"])?)?;

    assert!(
        unmapped.contains("Tailscale Serve maps nothing to Mimux."),
        "{unmapped}"
    );

    fixture.use_tailscale(STOPPED_NODE, &mimux_beside_other_serve(port))?;
    let mapped = fixture.isolated_mimux(&["uninstall"])?.output()?;

    assert_eq!(mapped.status.code(), Some(5), "{}", stderr(&mapped));
    let failure = stderr(&mapped);
    assert!(
        failure.contains("Tailscale Serve still maps https://box.example.ts.net to Mimux"),
        "{failure}"
    );
    assert!(failure.contains("tailscale up"), "{failure}");
    assert!(
        failure.contains(&format!("mimux --port {port} tailscale disable")),
        "{failure}"
    );
    assert_eq!(
        read_json(&fixture.serve_config())?,
        mimux_beside_other_serve(port)
    );
    Ok(())
}

#[test]
fn a_dry_run_says_what_each_step_would_change_and_changes_nothing() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.serve_mimux_beside_another_handler(port)?;
    fixture.install_agent_hooks()?;
    write_file(&fixture.database(), "database")?;
    fs::write(&fixture.service_state, "running\n")?;
    fs::write(&fixture.systemctl_log, "")?;

    let preview = succeeded(
        fixture
            .isolated_mimux(&["uninstall", "--purge", "--dry-run"])?
            .stdin(Stdio::null()),
    )?;

    for expected in [
        "Would stop Mimux and remove the systemd user unit".to_owned(),
        "Would remove Tailscale Serve's mapping of https://box.example.ts.net to Mimux".to_owned(),
        "Would remove mimux's".to_owned(),
        format!(
            "{} and everything in it",
            fixture.data_home.join("mimux").display()
        ),
    ] {
        assert!(preview.contains(&expected), "{expected}: {preview}");
    }
    assert_eq!(
        fs::read_to_string(&fixture.systemctl_log)?,
        "--user status mimux\n"
    );
    assert!(fixture.unit_path().exists());
    assert_eq!(
        read_json(&fixture.serve_config())?,
        mimux_beside_other_serve(port)
    );
    assert!(fixture.agent_files_mention_mimux()?);
    assert!(fixture.database().exists());
    Ok(())
}

#[test]
fn purging_from_a_terminal_deletes_only_once_answered_yes() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    let data = fixture.data_home.join("mimux");
    write_file(&data.join("mimux.db"), "database")?;
    let cache = fixture.directory.path().join("cache/mimux");
    write_file(&cache.join("shader-pictures/p.png"), "picture")?;

    let (declined, prompt) = fixture.purge_answering("n\n")?;

    assert_eq!(declined.code(), Some(2), "{prompt}");
    assert!(prompt.contains(&data.display().to_string()), "{prompt}");
    assert!(prompt.contains("[y/N]"), "{prompt}");
    assert!(data.exists());
    assert!(fixture.unit_path().exists());

    let (confirmed, prompt) = fixture.purge_answering("y\n")?;

    assert!(confirmed.success(), "{prompt}");
    assert!(!data.exists());
    assert!(!cache.exists());
    assert!(!fixture.unit_path().exists());
    Ok(())
}

#[test]
fn a_step_after_the_service_that_fails_is_reported_while_the_rest_runs() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.install_agent_hooks()?;

    let output = fixture.isolated_mimux(&["uninstall"])?.output()?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(&format!("mimux --port {port} tailscale disable")),
        "{}",
        stderr(&output)
    );
    assert!(!fixture.unit_path().exists());
    assert!(!fixture.agent_files_mention_mimux()?);
    Ok(())
}

#[test]
fn a_service_that_does_not_stop_leaves_everything_else_in_place() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.serve_mimux_beside_another_handler(port)?;
    fixture.install_agent_hooks()?;
    fixture.write_executable("systemctl", SYSTEMCTL_FAILING_STOP)?;

    let output = fixture
        .isolated_mimux(&["uninstall", "--purge", "--yes"])?
        .output()?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    let failure = stderr(&output);
    assert!(
        failure.lines().any(|line| line.starts_with("mimux: ")
            && line.contains("Job for mimux.service failed.")
            && line.contains("nothing else was changed")),
        "{failure}"
    );
    assert!(fixture.unit_path().exists());
    assert!(
        !fs::read_to_string(fixture.tailscale_log())
            .unwrap_or_default()
            .contains(" off")
    );
    assert!(fixture.agent_files_mention_mimux()?);
    assert!(fixture.xdg_config_home.join("mimux/config.toml").exists());
    Ok(())
}

#[test]
fn an_unreachable_user_manager_stops_uninstalling_and_names_the_steps_that_still_work() -> TestResult
{
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    fixture.serve_mimux_beside_another_handler(port)?;
    fixture.install_agent_hooks()?;
    fixture.write_executable("systemctl", SYSTEMCTL_WITHOUT_A_USER_BUS)?;

    for arguments in [&["uninstall", "--dry-run"][..], &["uninstall"]] {
        let output = fixture.isolated_mimux(arguments)?.output()?;

        let failure = stderr(&output);
        assert_eq!(output.status.code(), Some(5), "{arguments:?}: {failure}");
        for expected in [
            "systemd's user manager could not be reached".to_owned(),
            "`mimux agents uninstall`".to_owned(),
            format!("`mimux --port {port} tailscale disable`"),
        ] {
            assert!(
                failure.contains(&expected),
                "{arguments:?}, {expected}: {failure}"
            );
        }
        assert!(
            !String::from_utf8(output.stdout)?.contains("Would remove"),
            "{arguments:?} listed changes the run would not make"
        );
    }
    assert!(fixture.agent_files_mention_mimux()?);
    assert_eq!(
        read_json(&fixture.serve_config())?,
        mimux_beside_other_serve(port)
    );
    Ok(())
}

#[test]
fn without_a_service_manager_uninstalling_removes_the_rest() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    fixture.install_agent_hooks()?;
    fs::remove_file(fixture.bin_directory.join("systemctl"))?;

    let preview = fixture
        .isolated_mimux(&["uninstall", "--purge", "--dry-run"])?
        .output()?;

    assert!(preview.status.success(), "{}", stderr(&preview));
    assert!(
        String::from_utf8(preview.stdout)?.contains("Would remove"),
        "the dry run listed no hooks to remove"
    );

    let output = fixture
        .isolated_mimux(&["uninstall", "--purge", "--yes"])?
        .output()?;

    let warning = stderr(&output);
    assert!(output.status.success(), "{warning}");
    assert!(
        warning.contains("no Mimux service is registered"),
        "{warning}"
    );
    assert!(!fixture.agent_files_mention_mimux()?);
    assert!(!fixture.xdg_config_home.join("mimux").exists());
    Ok(())
}

#[test]
fn purging_deletes_staged_uploads_through_a_linked_folder_and_claims_an_empty_one_only_beside_mimux_data()
-> TestResult {
    let linked = Fixture::new()?;
    linked.without_tailscale()?;
    linked.set_up(unused_port()?)?;
    let shared = linked.directory.path().join("elsewhere/shared-uploads");
    let staged = shared.join(format!("{}.part", "0123456789abcdef".repeat(2)));
    write_file(&staged, "partial")?;
    let uploads = linked.data_home.join("uploads");
    fs::create_dir_all(&linked.data_home)?;
    std::os::unix::fs::symlink(&shared, &uploads)?;

    let purged = succeeded(&mut linked.isolated_mimux(&["uninstall", "--purge", "--yes"])?)?;

    assert!(!staged.exists());
    assert!(
        uploads.symlink_metadata()?.file_type().is_symlink(),
        "{purged}"
    );
    assert!(shared.is_dir());

    let alone = Fixture::new()?;
    alone.without_tailscale()?;
    let port = unused_port()?.to_string();
    let empty_uploads = alone.data_home.join("uploads");
    fs::create_dir_all(&empty_uploads)?;

    let untouched = succeeded(&mut alone.isolated_mimux(&[
        "--port",
        &port,
        "uninstall",
        "--purge",
        "--yes",
    ])?)?;

    assert!(
        untouched.contains("Mimux's configuration, data, logs, and caches are already gone."),
        "{untouched}"
    );
    assert!(empty_uploads.is_dir());

    write_file(&alone.database(), "database")?;

    let beside_data = succeeded(&mut alone.isolated_mimux(&[
        "--port",
        &port,
        "uninstall",
        "--purge",
        "--yes",
    ])?)?;

    assert!(
        beside_data.contains(&format!("Deleted {}.", empty_uploads.display())),
        "{beside_data}"
    );
    assert!(!empty_uploads.exists());
    Ok(())
}

#[test]
fn a_dry_run_lists_what_purging_would_delete_while_the_port_is_unknown() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.without_tailscale()?;
    fixture.set_up(unused_port()?)?;
    fixture.install_agent_hooks()?;
    write_file(&fixture.database(), "database")?;
    fs::write(
        fixture.xdg_config_home.join("mimux/config.toml"),
        "this is [not toml\n",
    )?;

    let preview = fixture
        .isolated_mimux(&["uninstall", "--purge", "--dry-run"])?
        .stdin(Stdio::null())
        .output()?;

    assert_eq!(preview.status.code(), Some(2), "{}", stderr(&preview));
    let listing = String::from_utf8(preview.stdout.clone())?;
    for expected in [
        "Would remove the systemd user unit".to_owned(),
        "Would remove mimux's".to_owned(),
        format!(
            "{} and everything in it",
            fixture.data_home.join("mimux").display()
        ),
    ] {
        assert!(listing.contains(&expected), "{expected}: {listing}");
    }
    assert!(stderr(&preview).contains("--port"), "{}", stderr(&preview));
    assert!(fixture.unit_path().exists());
    assert!(fixture.agent_files_mention_mimux()?);
    assert!(fixture.database().exists());
    Ok(())
}

#[test]
fn a_dry_run_says_a_serve_mapping_the_run_would_keep_stays_and_why() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    fixture.set_up(port)?;
    let mut published = mimux_beside_other_serve(port);
    published["AllowFunnel"] = json!({"box.example.ts.net:443": true});
    fixture.use_tailscale(RUNNING_NODE, &published)?;

    let funnel = fixture
        .isolated_mimux(&["uninstall", "--dry-run"])?
        .output()?;

    assert_eq!(funnel.status.code(), Some(4), "{}", stderr(&funnel));
    assert!(
        !String::from_utf8(funnel.stdout.clone())?
            .contains("Would remove Tailscale Serve's mapping")
    );
    let reason = stderr(&funnel);
    assert!(
        reason.contains("mapping of https://box.example.ts.net to Mimux would stay"),
        "{reason}"
    );
    assert!(reason.contains("Funnel"), "{reason}");

    let mut renamed = other_serve();
    renamed["TCP"]["443"] = json!({"HTTPS": true});
    renamed["Web"]["oldname.example.ts.net:443"] =
        json!({"Handlers": {"/": {"Proxy": format!("http://127.0.0.1:{port}")}}});
    fixture.use_tailscale(RUNNING_NODE, &renamed)?;

    let preview = fixture
        .isolated_mimux(&["uninstall", "--dry-run"])?
        .output()?;

    assert_eq!(preview.status.code(), Some(4), "{}", stderr(&preview));
    let reason = stderr(&preview);
    assert!(
        reason.contains("mapping of https://oldname.example.ts.net to Mimux would stay"),
        "{reason}"
    );
    assert!(reason.contains("tailscale serve reset"), "{reason}");
    assert!(!reason.contains("tailscale disable"), "{reason}");

    let kept = fixture.isolated_mimux(&["uninstall"])?.output()?;

    assert_eq!(kept.status.code(), Some(4), "{}", stderr(&kept));
    let reason = stderr(&kept);
    assert!(
        reason.contains("Tailscale Serve still maps https://oldname.example.ts.net to Mimux"),
        "{reason}"
    );
    assert!(reason.contains("tailscale serve reset"), "{reason}");
    assert!(!reason.contains("tailscale disable"), "{reason}");
    assert_eq!(read_json(&fixture.serve_config())?, renamed);
    Ok(())
}
