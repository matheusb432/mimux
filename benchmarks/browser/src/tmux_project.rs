//! The project `work`, whose sessions run in a private tmux server, with stand-ins for pwf and
//! git-tools first on its `PATH`. Each stand-in records its arguments, runs under its tool's name,
//! the process name mimux recognizes, and exits on the first key it reads.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};

use crate::app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed};

pub const PROJECT_ID: &str = "WRK";
pub const PROJECT_NAME: &str = "work";
/// The stand-ins the fixture puts first on the sessions' `PATH`.
pub(crate) const STAND_IN_TOOLS: [&str; 2] = ["pwf", "git-tools"];
/// Separates the arguments of one invocation in a stand-in's record, which holds one per line.
pub(crate) const STAND_IN_ARGUMENT_SEPARATOR: char = '\u{1f}';
/// The project's sessions the fixture starts: its main session and a second one.
const SESSIONS: [&str; 2] = ["work", "work-1"];
const TMUX_COMMAND_MAX: Duration = Duration::from_secs(10);

/// The disposable home, runtime, and tmux server a check's server uses.
pub struct TmuxProjectFixture {
    tmux: Tmux,
    project: PathBuf,
    stand_in_records: PathBuf,
    root: tempfile::TempDir,
}

impl TmuxProjectFixture {
    /// Starts the project's sessions and returns the options that start a server on them, with
    /// its home, runtime, and cache directories inside a fixture folder named after `prefix`.
    ///
    /// # Errors
    ///
    /// Returns an error when the folders, the stand-ins, or the tmux server cannot be made.
    pub fn create(prefix: &str) -> Result<(Self, ServerOptions)> {
        let root = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .context("creating the fixture folder")?;
        let directory = |name: &str| -> Result<PathBuf> {
            let path = root.path().join(name);
            fs::create_dir_all(&path)?;
            Ok(path)
        };
        let project = directory("home/work")?;
        let runtime = directory("runtime")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700))?;
        }
        let mut options = ServerOptions::tracked_profile(
            "Check",
            vec![TrackedProjectSeed::new(
                &project,
                PROJECT_ID,
                PROJECT_NAME,
                PROJECT_NAME,
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let executables = options
            .multiplexer
            .as_ref()
            .context("tracked projects come with a multiplexer fixture")?
            .directory
            .path()
            .to_path_buf();
        let bash = find_executable("bash")?;
        let stand_in_records = directory("stand-in-arguments")?;
        for tool in STAND_IN_TOOLS {
            let record = shell_quote(&stand_in_records.join(tool))?;
            write_executable(
                &executables.join(tool),
                &format!(
                    "#!{}\n(IFS=$'\\x1f'; printf '%s\\n' \"$*\") >> {record}\nprintf '{tool} stand-in: %s\\n' \"$*\"\nstty -icanon -echo min 1\nexec -a {tool} head -c 1 >/dev/null\n",
                    path_text(&bash)?
                ),
            )?;
        }
        let home = root.path().join("home");
        let mut environment = vec![
            ("HOME".to_owned(), home.into_os_string()),
            ("SHELL".to_owned(), OsString::from("/bin/sh")),
            ("LANG".to_owned(), OsString::from("C.UTF-8")),
            ("XDG_RUNTIME_DIR".to_owned(), runtime.into_os_string()),
        ];
        for (variable, name) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            environment.push((variable.to_owned(), directory(name)?.into_os_string()));
        }
        let tmux = Tmux::start(
            &root.path().join("tmux.sock"),
            &executables,
            &environment,
            &project,
        )?;
        write_executable(
            &executables.join("tmux"),
            &format!(
                "#!/bin/sh\nexec {} -S {} -f /dev/null \"$@\"\n",
                shell_quote(&tmux.executable)?,
                shell_quote(&tmux.socket)?
            ),
        )?;
        // The server's own data and configuration stay where the harness puts them.
        options.environment = environment
            .into_iter()
            .filter(|(name, _)| {
                ["SHELL", "XDG_RUNTIME_DIR", "XDG_CACHE_HOME"].contains(&name.as_str())
            })
            .collect();
        Ok((
            Self {
                tmux,
                project,
                stand_in_records,
                root,
            },
            options,
        ))
    }

    /// The project's folder, where its sessions start.
    #[must_use]
    pub fn project_directory(&self) -> &Path {
        &self.project
    }

    /// An empty folder inside the fixture, made on first use, such as for a project's pwf tasks.
    ///
    /// # Errors
    ///
    /// Returns an error when the folder cannot be made.
    pub fn scratch_directory(&self, name: &str) -> Result<PathBuf> {
        let path = self.root.path().join("scratch").join(name);
        fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
        Ok(path)
    }

    /// The arguments of each run of `tool`'s stand-in so far, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error for a tool without a stand-in and a record that cannot be read.
    pub fn stand_in_invocations(&self, tool: &str) -> Result<Vec<Vec<String>>> {
        ensure!(
            STAND_IN_TOOLS.contains(&tool),
            "the fixture has no stand-in for {tool}"
        );
        let record = self.stand_in_records.join(tool);
        if !record.exists() {
            return Ok(Vec::new());
        }
        let text =
            fs::read_to_string(&record).with_context(|| format!("reading {}", record.display()))?;
        Ok(text
            .lines()
            .map(|line| {
                line.split(STAND_IN_ARGUMENT_SEPARATOR)
                    .map(str::to_owned)
                    .collect()
            })
            .collect())
    }
}

impl Drop for TmuxProjectFixture {
    fn drop(&mut self) {
        let _ = self.tmux.run(&["kill-server"]);
    }
}

/// A tmux server on a private socket whose environment holds only the fixture's variables and
/// `PATH`, so its shells read none of the user's startup files.
struct Tmux {
    executable: PathBuf,
    socket: PathBuf,
    environment: Vec<(String, OsString)>,
}

impl Tmux {
    fn start(
        socket: &Path,
        executables: &Path,
        environment: &[(String, OsString)],
        project: &Path,
    ) -> Result<Self> {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(executables.to_path_buf()).chain(std::env::split_paths(&inherited)),
        )?;
        let mut environment = environment.to_vec();
        environment.push(("PATH".to_owned(), path));
        environment.push(("TERM".to_owned(), OsString::from("xterm-256color")));
        let mut tmux = Self {
            executable: find_executable("tmux")?,
            socket: socket.to_path_buf(),
            environment,
        };
        let project = path_text(project)?;
        for session in SESSIONS {
            tmux.run(&[
                "new-session",
                "-d",
                "-s",
                session,
                "-c",
                project,
                "-x",
                "80",
                "-y",
                "24",
            ])?;
        }
        // A version manager's shim may not resolve once the server isolates its configuration.
        let pid = tmux.output(&["display-message", "-p", "#{pid}"])?;
        tmux.executable = fs::read_link(format!("/proc/{}/exe", pid.trim()))
            .context("resolving the tmux server's executable")?;
        Ok(tmux)
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.executable);
        command
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .arg("-S")
            .arg(&self.socket)
            .args(["-f", "/dev/null"])
            .args(arguments)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn run(&self, arguments: &[&str]) -> Result<()> {
        let status = bounded(self.command(arguments).stdout(Stdio::null()))?;
        ensure!(
            status.success(),
            "tmux {} failed: {status}",
            arguments.join(" ")
        );
        Ok(())
    }

    fn output(&self, arguments: &[&str]) -> Result<String> {
        let file = tempfile::NamedTempFile::new()?;
        let status = bounded(self.command(arguments).stdout(file.reopen()?))?;
        ensure!(
            status.success(),
            "tmux {} failed: {status}",
            arguments.join(" ")
        );
        Ok(fs::read_to_string(file.path())?)
    }
}

/// Runs `command` to its end, killing it past [`TMUX_COMMAND_MAX`].
fn bounded(command: &mut Command) -> Result<ExitStatus> {
    let mut child = command.spawn().context("starting tmux")?;
    let deadline = Instant::now() + TMUX_COMMAND_MAX;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("tmux outlasted {TMUX_COMMAND_MAX:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn find_executable(name: &str) -> Result<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join(name))
        .find(|path| path.is_file())
        .with_context(|| format!("the check needs {name} on PATH"))
}

pub(crate) fn write_executable(path: &Path, script: &str) -> Result<()> {
    fs::write(path, script).with_context(|| format!("writing {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

pub(crate) fn shell_quote(path: &Path) -> Result<String> {
    Ok(format!("'{}'", path_text(path)?.replace('\'', "'\\''")))
}

pub(crate) fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .with_context(|| format!("{} is not UTF-8", path.display()))
}
