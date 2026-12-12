use std::{
    collections::HashMap,
    error::Error,
    fs, io,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

pub type TestResult<T = ()> = Result<T, Box<dyn Error>>;

pub struct CliFixture {
    directory: tempfile::TempDir,
    bin_directory: PathBuf,
    runtime_directory: PathBuf,
    configuration: PathBuf,
    log: PathBuf,
    serve_config: PathBuf,
    enable_result: PathBuf,
    disable_result: PathBuf,
    tailscale_status: PathBuf,
    systemctl_log: PathBuf,
    systemctl_environment: PathBuf,
}

impl CliFixture {
    pub fn new() -> TestResult<Self> {
        let directory = tempfile::tempdir()?;
        let bin_directory = directory.path().join("bin");
        fs::create_dir(&bin_directory)?;

        let fixture = Self {
            configuration: directory.path().join("config.toml"),
            log: directory.path().join("commands.log"),
            serve_config: directory.path().join("serve.json"),
            enable_result: directory.path().join("serve-enabled.json"),
            disable_result: directory.path().join("serve-disabled.json"),
            tailscale_status: directory.path().join("tailscale-status.json"),
            runtime_directory: directory.path().join("runtime"),
            systemctl_log: directory.path().join("systemctl.log"),
            systemctl_environment: directory.path().join("systemctl.environment"),
            bin_directory,
            directory,
        };
        fixture.write_executable("tailscale", TAILSCALE_FIXTURE)?;
        fixture.write_executable("systemctl", SYSTEMCTL_FIXTURE)?;
        fs::create_dir(fixture.home())?;
        fs::create_dir(fixture.xdg_runtime_directory())?;
        fs::set_permissions(
            fixture.xdg_runtime_directory(),
            fs::Permissions::from_mode(0o700),
        )?;
        fixture.write_tailscale_status()?;
        fixture.write_serve_config("{}")?;
        fixture.write_enable_result(&enabled_config(7681, None))?;
        fixture.write_disable_result("{}")?;
        Ok(fixture)
    }

    pub fn command(&self) -> TestResult<Command> {
        self.command_of(Path::new(env!("CARGO_BIN_EXE_mimux-cli")))
    }

    /// Runs `program`, a copy of the CLI such as [`CliBesideServer`] holds, in this fixture, with
    /// an environment of the fixture's own: its home and `XDG_*` folders, no session bus, and a
    /// `PATH` of the stand-ins and the tools they run, so no command reaches the user's service
    /// manager, configuration, or data.
    pub fn command_of(&self, program: &Path) -> TestResult<Command> {
        let mut command = Command::new(program);
        let folder = |name: &str| self.directory.path().join(name);
        command
            .env_clear()
            .env(
                "PATH",
                std::env::join_paths([self.bin_directory.clone(), self.tools()?])?,
            )
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", folder("xdg-config"))
            .env("XDG_DATA_HOME", folder("xdg-data"))
            .env("XDG_STATE_HOME", folder("xdg-state"))
            .env("XDG_CACHE_HOME", folder("xdg-cache"))
            .env("XDG_RUNTIME_DIR", self.xdg_runtime_directory())
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", folder("no-system-bus").display()),
            )
            .env("MIMUX_CONFIG", &self.configuration)
            .env("MIMUX_RUNTIME_DIR", &self.runtime_directory)
            .env("MIMUX_TEST_LOG", &self.log)
            .env("MIMUX_TEST_SERVE_CONFIG", &self.serve_config)
            .env("MIMUX_TEST_ENABLE_RESULT", &self.enable_result)
            .env("MIMUX_TEST_DISABLE_RESULT", &self.disable_result)
            .env("MIMUX_TEST_TAILSCALE_STATUS", &self.tailscale_status)
            .env("MIMUX_TEST_SYSTEMCTL_LOG", &self.systemctl_log)
            .env(
                "MIMUX_TEST_SYSTEMCTL_ENVIRONMENT",
                &self.systemctl_environment,
            );
        Ok(command)
    }

    /// A folder of links to this machine's tools the stand-ins run.
    fn tools(&self) -> TestResult<PathBuf> {
        let tools = self.directory.path().join("tools");
        if tools.exists() {
            return Ok(tools);
        }
        fs::create_dir(&tools)?;
        for tool in STAND_IN_TOOLS {
            let path = ["/usr/bin", "/bin"]
                .into_iter()
                .map(|directory| Path::new(directory).join(tool))
                .find(|path| path.exists())
                .ok_or_else(|| format!("this machine has no {tool}"))?;
            symlink(path, tools.join(tool))?;
        }
        Ok(tools)
    }

    pub fn run(&self, args: &[&str]) -> TestResult<Output> {
        Ok(self.command()?.args(args).output()?)
    }

    pub fn command_log(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// The home directory the fixture's commands run with.
    pub fn home(&self) -> PathBuf {
        self.directory.path().join("home")
    }

    /// The `XDG_RUNTIME_DIR` the fixture's commands run with, where a real `systemctl --user`
    /// would look for the user's manager and find none.
    pub fn xdg_runtime_directory(&self) -> PathBuf {
        self.directory.path().join("xdg-runtime")
    }

    /// The arguments of each `systemctl` call, one line each.
    pub fn systemctl_log(&self) -> String {
        fs::read_to_string(&self.systemctl_log).unwrap_or_default()
    }

    /// The environment the latest `systemctl` call ran in.
    pub fn systemctl_environment(&self) -> TestResult<HashMap<String, String>> {
        Ok(fs::read_to_string(&self.systemctl_environment)?
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect())
    }

    pub fn current_serve_config(&self) -> TestResult<serde_json::Value> {
        Ok(serde_json::from_str(&fs::read_to_string(
            &self.serve_config,
        )?)?)
    }

    pub fn write_serve_config(&self, body: &str) -> std::io::Result<()> {
        fs::write(&self.serve_config, body)
    }

    pub fn write_enable_result(&self, body: &str) -> std::io::Result<()> {
        fs::write(&self.enable_result, body)
    }

    pub fn write_disable_result(&self, body: &str) -> std::io::Result<()> {
        fs::write(&self.disable_result, body)
    }

    fn write_tailscale_status(&self) -> std::io::Result<()> {
        fs::write(
            &self.tailscale_status,
            r#"{
  "BackendState": "Running",
  "Self": {
    "Online": true,
    "DNSName": "box.example.ts.net.",
    "TailscaleIPs": ["100.64.0.5", "fd7a:115c:a1e0::5"],
    "CapMap": {"https": null}
  },
  "CurrentTailnet": {"MagicDNSEnabled": true},
  "CertDomains": ["box.example.ts.net"]
}"#,
        )
    }

    pub fn write_node_status(&self, status: &serde_json::Value) -> TestResult<()> {
        fs::write(&self.tailscale_status, serde_json::to_vec(status)?)?;
        Ok(())
    }

    pub fn write_executable(&self, name: &str, body: &str) -> std::io::Result<()> {
        let path = self.bin_directory.join(name);
        fs::write(&path, body)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
    }
}

/// The CLI in a directory of its own beside a `mimux-server` stand-in, which answers the CLI's
/// version check and otherwise appends its arguments to `MIMUX_TEST_LOG` and exits.
pub struct CliBesideServer {
    directory: tempfile::TempDir,
}

impl CliBesideServer {
    pub fn new() -> TestResult<Self> {
        let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
        let cli = directory.path().join("mimux");
        // The CLI finds its server beside the file it runs from, so a symbolic link, which the
        // system resolves to the build's own file, would find the build's server.
        if fs::hard_link(env!("CARGO_BIN_EXE_mimux-cli"), &cli).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_mimux-cli"), &cli)?;
        }
        let server = directory.path().join("mimux-server");
        fs::write(
            &server,
            format!(
                r#"#!/bin/sh
if [ "$*" = --version ]; then echo 'mimux-server {}'; exit 0; fi
printf '%s\n' "$*" >> "$MIMUX_TEST_LOG"
"#,
                env!("CARGO_PKG_VERSION")
            ),
        )?;
        fs::set_permissions(&server, fs::Permissions::from_mode(0o755))?;
        Ok(Self { directory })
    }

    pub fn cli(&self) -> PathBuf {
        self.directory.path().join("mimux")
    }
}

pub struct MimuxServerFixture {
    child: Child,
    port: u16,
    _directory: tempfile::TempDir,
}

fn poll_listener(child: &mut Child, ready_file: &Path) -> TestResult<Option<u16>> {
    if let Ok(value) = fs::read_to_string(ready_file)
        && let Ok(port) = value.parse()
    {
        return Ok(Some(port));
    }
    if let Some(status) = child.try_wait()? {
        return Err(io::Error::other(format!(
            "mimux-server fixture exited before listening: {status}"
        ))
        .into());
    }
    Ok(None)
}

fn listener_timeout(child: &mut Child) -> TestResult<u16> {
    let _ = child.kill();
    let _ = child.wait();
    Err(io::Error::other("mimux-server fixture did not listen within five seconds").into())
}

fn wait_for_listener(child: &mut Child, ready_file: &Path) -> TestResult<u16> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match poll_listener(child, ready_file)? {
            Some(port) => return Ok(port),
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            None => return listener_timeout(child),
        }
    }
}

impl MimuxServerFixture {
    pub fn start() -> TestResult<Self> {
        let directory = tempfile::tempdir()?;
        let executable = directory.path().join("mimux-server");
        let ready_file = directory.path().join("listener-ready");
        symlink(std::env::current_exe()?, &executable)?;
        let mut child = Command::new(executable)
            .args(["--ignored", "--exact", "cli::mimux_server_listener_fixture"])
            .env("MIMUX_TEST_LISTENER_READY", &ready_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;

        let port = wait_for_listener(&mut child, &ready_file)?;

        Ok(Self {
            child,
            port,
            _directory: directory,
        })
    }

    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for MimuxServerFixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn enabled_config(port: u16, additional_handler: Option<(&str, &str)>) -> String {
    let mut handlers = serde_json::Map::from_iter([(
        "/".to_owned(),
        serde_json::json!({"Proxy": format!("http://127.0.0.1:{port}")}),
    )]);
    if let Some((path, target)) = additional_handler {
        handlers.insert(path.to_owned(), serde_json::json!({"Proxy": target}));
    }
    serde_json::json!({
        "TCP": {"443": {"HTTPS": true}},
        "Web": {"box.example.ts.net:443": {"Handlers": handlers}}
    })
    .to_string()
}

/// The tools the stand-ins run, which `PATH` reaches beside them.
const STAND_IN_TOOLS: [&str; 3] = ["cat", "cp", "env"];

/// A `systemctl` whose user manager has no Mimux unit, and which records its arguments and
/// environment.
const SYSTEMCTL_FIXTURE: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
env > "$MIMUX_TEST_SYSTEMCTL_ENVIRONMENT"
case "$*" in
  '--user status mimux') printf 'Unit mimux.service could not be found.\n' >&2; exit 4 ;;
  '--user daemon-reload') ;;
  *) printf 'unexpected systemctl arguments: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

const TAILSCALE_FIXTURE: &str = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MIMUX_TEST_LOG"
case "$*" in
  version)
    printf '1.102.2\n'
    ;;
  'status --json')
    cat "$MIMUX_TEST_TAILSCALE_STATUS"
    ;;
  'serve status --json')
    cat "$MIMUX_TEST_SERVE_CONFIG"
    ;;
  'serve --bg --https=443 --set-path=/ http://127.0.0.1:'*)
    cp "$MIMUX_TEST_ENABLE_RESULT" "$MIMUX_TEST_SERVE_CONFIG"
    ;;
  'serve --https=443 --set-path=/ off')
    cp "$MIMUX_TEST_DISABLE_RESULT" "$MIMUX_TEST_SERVE_CONFIG"
    ;;
  *)
    printf 'unexpected tailscale arguments: %s\n' "$*" >&2
    exit 64
    ;;
esac
"#;
