//! `mimux tmux`: the bindings it prints load into tmux, and `open-link` opens a click through the
//! configured command or the platform's opener, which stand-ins on an isolated `PATH` replace.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    process::{Command, Output},
};

use crate::support::TestResult;

/// A disposable home, configuration, and `PATH` holding only stand-ins, so no real opener runs.
struct OpenLinkFixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
}

impl OpenLinkFixture {
    fn new() -> TestResult<Self> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let bin = root.join("bin");
        fs::create_dir(&bin)?;
        fs::create_dir(root.join("home"))?;
        Ok(Self {
            _directory: directory,
            root,
            bin,
        })
    }

    /// A stand-in named `name` that records its arguments, one per line, in `name.log`, and
    /// writes to its error output.
    fn stand_in(&self, name: &str) -> TestResult<PathBuf> {
        let program = self.bin.join(name);
        fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\necho '{name} ran' >&2\n",
                self.root.join(format!("{name}.log")).display()
            ),
        )?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755))?;
        Ok(program)
    }

    fn recorded(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.root.join(format!("{name}.log"))).ok()
    }

    fn configure(&self, contents: &str) -> TestResult {
        Ok(fs::write(self.root.join("config.toml"), contents)?)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-cli"));
        command
            .env_clear()
            .env("PATH", &self.bin)
            .env("HOME", self.root.join("home"))
            .env("MIMUX_CONFIG", self.root.join("config.toml"));
        command
    }

    fn open_link(&self, arguments: &[&str]) -> TestResult<Output> {
        Ok(self
            .command()
            .args(["tmux", "open-link"])
            .args(arguments)
            .output()?)
    }
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_platforms_opener_opens_existing_paths_resolved_against_the_panes_folder() -> TestResult {
    let fixture = OpenLinkFixture::new()?;
    fixture.stand_in("xdg-open")?;
    let folder = fixture.root.join("work");
    fs::create_dir_all(folder.join("docs"))?;
    fs::write(folder.join("docs/a b.md"), "")?;
    fs::write(fixture.root.join("home/notes.md"), "")?;
    let directory = format!("--directory={}", folder.display());

    let output = fixture.open_link(&["--line=--see docs/a", "--column=7", &directory])?;
    assert_success(&output);
    assert_eq!(fixture.recorded("xdg-open"), None, "docs/a does not exist");

    let output = fixture.open_link(&[
        "--line=see ../work/docs (and more)",
        "--column=6",
        &directory,
    ])?;
    assert_success(&output);
    assert_eq!(
        fixture.recorded("xdg-open").as_deref(),
        Some(format!("{}\n", folder.join("docs").display()).as_str())
    );

    let output = fixture.open_link(&["--line=read ~/notes.md.", "--column=7", &directory])?;
    assert_success(&output);
    assert_eq!(
        fixture.recorded("xdg-open").as_deref(),
        Some(format!("{}\n", fixture.root.join("home/notes.md").display()).as_str())
    );
    Ok(())
}

#[test]
fn an_empty_directory_leaves_the_folder_unknown_and_a_relative_one_is_refused() -> TestResult {
    let fixture = OpenLinkFixture::new()?;
    fixture.stand_in("xdg-open")?;
    fs::write(fixture.root.join("notes.md"), "")?;

    let unknown = fixture
        .command()
        .current_dir(&fixture.root)
        .args(["tmux", "open-link", "--line=notes.md", "--column=1"])
        .arg("--directory=")
        .output()?;
    assert_success(&unknown);
    assert_eq!(
        fixture.recorded("xdg-open").as_deref(),
        Some(format!("{}\n", fixture.root.join("notes.md").display()).as_str())
    );

    let relative = fixture.open_link(&["--line=notes.md", "--column=1", "--directory=work"])?;
    assert!(!relative.status.success());
    assert!(
        String::from_utf8_lossy(&relative.stderr).contains("--directory"),
        "{}",
        String::from_utf8_lossy(&relative.stderr)
    );
    Ok(())
}

#[test]
fn a_configured_command_receives_the_click_unless_it_asks_for_the_platforms_opener() -> TestResult {
    let fixture = OpenLinkFixture::new()?;
    fixture.stand_in("xdg-open")?;
    fixture.stand_in("my-opener")?;
    fixture.configure("[gui]\nopen_link = ['my-opener', 'links']\n")?;
    let arguments = [
        "--hyperlink=https://example.com/a",
        "--line=-x",
        "--column=3",
        "--directory=/w",
    ];
    let received =
        "links\n--hyperlink=https://example.com/a\n--line=-x\n--column=3\n--directory=/w\n";

    let output = fixture.open_link(&arguments)?;
    assert_success(&output);
    assert_eq!(fixture.recorded("my-opener").as_deref(), Some(received));
    assert_eq!(fixture.recorded("xdg-open"), None);
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "",
        "tmux would show the opener's error output in the pane"
    );

    fs::remove_file(fixture.root.join("my-opener.log"))?;
    let inherited_depth = fixture
        .command()
        .env("MIMUX_OPEN_LINK_DEPTH", "1")
        .args(["tmux", "open-link"])
        .args(arguments)
        .output()?;
    assert_success(&inherited_depth);
    assert_eq!(fixture.recorded("my-opener").as_deref(), Some(received));
    assert_eq!(fixture.recorded("xdg-open"), None);

    let handed_back = fixture.open_link(&[&arguments[..], &["--platform-opener"][..]].concat())?;
    assert_success(&handed_back);
    assert_eq!(
        fixture.recorded("xdg-open").as_deref(),
        Some("https://example.com/a\n")
    );

    fixture.configure("[gui]\nopen_link = []\n")?;
    let invalid = fixture.open_link(&arguments)?;
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("gui.open_link"),
        "{}",
        String::from_utf8_lossy(&invalid.stderr)
    );
    Ok(())
}

#[test]
fn a_configured_command_that_opens_through_the_setting_again_stops_at_the_depth_bound() -> TestResult
{
    let fixture = OpenLinkFixture::new()?;
    fixture.stand_in("xdg-open")?;
    let depths = fixture.root.join("looping.log");
    let looping = fixture.bin.join("looping");
    // Stops by itself after ten runs, so a broken bound fails the test rather than looping on.
    fs::write(
        &looping,
        format!(
            "#!/bin/sh\necho \"$MIMUX_OPEN_LINK_DEPTH\" >> '{depths}'\nruns=0\n\
             while read -r _; do runs=$((runs + 1)); done < '{depths}'\n\
             [ \"$runs\" -gt 10 ] && exit 0\nexec '{mimux}' tmux open-link \"$@\"\n",
            depths = depths.display(),
            mimux = env!("CARGO_BIN_EXE_mimux-cli"),
        ),
    )?;
    fs::set_permissions(&looping, fs::Permissions::from_mode(0o755))?;
    fixture.configure("[gui]\nopen_link = 'looping'\n")?;

    let output = fixture.open_link(&["--line=https://example.com", "--column=2"])?;
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(&depths)?, "1\n2\n3\n4\n");
    assert_eq!(fixture.recorded("xdg-open"), None);
    Ok(())
}

/// A tmux server of its own on a socket in a temporary folder, without the user's configuration.
struct PrivateTmux {
    home: tempfile::TempDir,
    socket: PathBuf,
}

impl PrivateTmux {
    fn new() -> TestResult<Self> {
        let home = tempfile::tempdir()?;
        let socket = home.path().join("socket");
        Ok(Self { home, socket })
    }

    fn start() -> TestResult<Option<Self>> {
        let tmux = Self::new()?;
        match tmux.run(&[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "work",
            "sleep 60",
        ]) {
            Ok(output) if output.status.success() => Ok(Some(tmux)),
            Ok(output) => Err(String::from_utf8_lossy(&output.stderr).into_owned().into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("SHELL", "/bin/sh")
            .env("HOME", self.home.path())
            .env("LC_ALL", "C.UTF-8")
            .env("TMUX_TMPDIR", self.home.path());
        command
    }

    fn run(&self, arguments: &[&str]) -> std::io::Result<Output> {
        self.command("tmux")
            .arg("-S")
            .arg(&self.socket)
            .args(arguments)
            .output()
    }

    fn stdout(&self, arguments: &[&str]) -> TestResult<String> {
        let output = self.run(arguments)?;
        assert_success(&output);
        Ok(String::from_utf8(output.stdout)?)
    }
}

impl Drop for PrivateTmux {
    fn drop(&mut self) {
        let _ = self.run(&["kill-server"]);
    }
}

#[test]
fn the_printed_bindings_load_into_tmux() -> TestResult {
    let Some(tmux) = PrivateTmux::start()? else {
        eprintln!("skipping the tmux bindings check: tmux is not installed");
        return Ok(());
    };
    let fixture = OpenLinkFixture::new()?;
    let printed = fixture.command().args(["tmux", "config"]).output()?;
    assert_success(&printed);
    let bindings = fixture.root.join("mimux.tmux.conf");
    fs::write(&bindings, &printed.stdout)?;

    let loaded = tmux.run(&[
        "source-file",
        bindings.to_str().ok_or("a temporary path is not UTF-8")?,
    ])?;
    assert_success(&loaded);
    let mimux = env!("CARGO_BIN_EXE_mimux-cli");
    for (key, command) in [
        ("C-MouseUp1Pane", format!("{mimux} tmux open-link")),
        ("C-S-MouseUp1Pane", "swap-pane".to_owned()),
        ("C-q", "send-keys C-c C-d C-d".to_owned()),
        ("C-Q", "send-keys C-c C-d C-d".to_owned()),
        ("M-w", "display-popup".to_owned()),
    ] {
        // Let tmux resolve the key because some versions list C-Q under C-q.
        let binding = tmux.stdout(&["list-keys", "-T", "root", key])?;
        assert!(
            binding.contains(&command),
            "{key} runs no {command}: {binding}"
        );
    }
    assert_eq!(
        tmux.stdout(&[
            "display-message",
            "-p",
            "-t",
            "work",
            "#{E:@mimux-scratch-mark}"
        ])?,
        "\n"
    );
    tmux.stdout(&["new-session", "-d", "-s", "scratch-work", "sleep 60"])?;
    assert!(
        tmux.stdout(&[
            "display-message",
            "-p",
            "-t",
            "scratch-work",
            "#{E:status-left}"
        ])?
        .contains("✏ scratch"),
    );
    Ok(())
}

#[test]
fn install_keeps_existing_tmux_bindings_and_sources_the_keys_once() -> TestResult {
    let Some(tmux) = PrivateTmux::start()? else {
        return Ok(());
    };
    let fixture = OpenLinkFixture::new()?;
    let config = fixture.root.join("home/config/tmux/tmux.conf");
    fs::create_dir_all(fixture.root.join("home/config/tmux"))?;
    fs::write(&config, "bind -n M-w display-message mine")?;
    tmux.stdout(&[
        "source-file",
        config.to_str().ok_or("temporary path is not UTF-8")?,
    ])?;

    let install = || -> TestResult<String> {
        let output = fixture
            .command()
            .env("PATH", std::env::var_os("PATH").ok_or("missing PATH")?)
            .env("TMUX", format!("{},0,0", tmux.socket.display()))
            .env("XDG_CONFIG_HOME", fixture.root.join("home/config"))
            .args(["tmux", "install"])
            .output()?;
        assert_success(&output);
        Ok(String::from_utf8(output.stdout)?)
    };
    assert!(install()?.contains("M-w"));
    let installed = fs::read_to_string(&config)?;
    assert!(installed.starts_with("bind -n M-w display-message mine\n"));
    install()?;
    assert_eq!(fs::read_to_string(&config)?, installed);
    assert!(
        tmux.stdout(&["list-keys", "-T", "root", "M-w"])?
            .contains("mine")
    );
    assert!(
        tmux.stdout(&["list-keys", "-T", "root", "C-q"])?
            .contains("send-keys C-c")
    );
    tmux.stdout(&["unbind", "-n", "C-q"])?;
    tmux.stdout(&[
        "source-file",
        config.to_str().ok_or("temporary path is not UTF-8")?,
    ])?;
    assert!(
        tmux.stdout(&["list-keys", "-T", "root", "C-q"])?
            .contains("send-keys C-c")
    );
    Ok(())
}

#[test]
fn installation_before_the_first_tmux_session_loads_the_keys_at_startup() -> TestResult {
    let tmux = PrivateTmux::new()?;
    match tmux.command("tmux").arg("-V").output() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        output => assert_success(&output?),
    }
    let result = tmux
        .command(env!("CARGO_BIN_EXE_mimux-cli"))
        .args(["tmux", "install"])
        .output()?;
    assert_success(&result);
    assert!(
        !tmux
            .command("tmux")
            .arg("list-sessions")
            .output()?
            .status
            .success()
    );
    let startup = tmux.run(&["new-session", "-d", "sleep 30"])?;
    assert_success(&startup);
    assert!(
        tmux.stdout(&["list-keys", "-T", "root", "M-w"])?
            .contains("display-popup")
    );
    assert!(
        tmux.stdout(&["list-keys", "-T", "root", "C-q"])?
            .contains("send-keys C-c")
    );
    Ok(())
}
