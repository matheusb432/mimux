//! The project `work`, whose sessions run on a private herdr-core, with stand-ins for pwf and
//! git-tools first on its `PATH`. Each stand-in records its arguments, runs under its tool's name,
//! the process name herdr-core reports for a terminal's foreground program, and exits on the first
//! key it reads.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context as _, Result};

use crate::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    fixtures::MultiplexerFixture,
    tmux_project::{
        PROJECT_ID, PROJECT_NAME, STAND_IN_ARGUMENT_SEPARATOR, STAND_IN_TOOLS, find_executable,
        path_text, shell_quote, write_executable,
    },
};

/// Names the `hc` the check runs; without it the check searches `PATH`.
const HC_BINARY_ENVIRONMENT: &str = "MIMUX_HC_BINARY";

/// The disposable home, runtime, and herdr-core a check's server uses. Dropping it stops that
/// core, whose terminals end with it.
pub struct HerdrProjectFixture {
    hc: PathBuf,
    runtime: PathBuf,
    project: PathBuf,
    stand_in_records: PathBuf,
    _root: tempfile::TempDir,
}

impl HerdrProjectFixture {
    /// Returns the options that start a server on herdr-core with the project, with its home,
    /// runtime, and cache directories inside a fixture folder named after `prefix`. The server
    /// starts the core in the fixture's runtime directory on its first session.
    ///
    /// # Errors
    ///
    /// Returns an error when hc is missing, or the folders or stand-ins cannot be made.
    pub fn create(prefix: &str) -> Result<(Self, ServerOptions)> {
        let hc = std::env::var_os(HC_BINARY_ENVIRONMENT)
            .map_or_else(|| find_executable("hc"), |path| Ok(PathBuf::from(path)))?;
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
        let executables = tempfile::tempdir().context("creating the stand-ins' folder")?;
        let bash = find_executable("bash")?;
        let stand_in_records = directory("stand-in-arguments")?;
        for tool in STAND_IN_TOOLS {
            let record = shell_quote(&stand_in_records.join(tool))?;
            write_executable(
                &executables.path().join(tool),
                &format!(
                    "#!{}\n(IFS=$'\\x1f'; printf '%s\\n' \"$*\") >> {record}\nprintf '{tool} stand-in: %s\\n' \"$*\"\nstty -icanon -echo min 1\nhead -c 1 >/dev/null\n",
                    path_text(&bash)?
                ),
            )?;
        }
        // The server starts the core in a user scope; this one runs it in the check's own.
        write_executable(
            &executables.path().join("systemd-run"),
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        )?;
        // Stands in for the user's systemd manager, whose desktop variables new terminals take.
        write_executable(
            &executables.path().join("busctl"),
            "#!/bin/sh\nprintf '%s' '{\"type\":\"as\",\"data\":[]}'\n",
        )?;
        options.multiplexer = Some(MultiplexerFixture {
            kind: "herdr-core",
            directory: executables,
        });
        let home = root.path().join("home");
        // The server restarts the core with the account's login shell; zsh would otherwise greet
        // the fixture's empty home with its first-run wizard, which eats typed commands.
        fs::write(home.join(".zshrc"), "").context("writing the fixture's .zshrc")?;
        options.home = Some(home);
        options.environment = vec![
            ("SHELL".to_owned(), OsString::from("/bin/sh")),
            ("LANG".to_owned(), OsString::from("C.UTF-8")),
            (
                "XDG_RUNTIME_DIR".to_owned(),
                runtime.clone().into_os_string(),
            ),
            (
                "XDG_CACHE_HOME".to_owned(),
                directory("cache")?.into_os_string(),
            ),
            (
                HC_BINARY_ENVIRONMENT.to_owned(),
                hc.clone().into_os_string(),
            ),
        ];
        Ok((
            Self {
                hc,
                runtime,
                project,
                stand_in_records,
                _root: root,
            },
            options,
        ))
    }

    /// The project's folder, where its sessions start.
    #[must_use]
    pub fn project_directory(&self) -> &Path {
        &self.project
    }

    /// The arguments of each run of `tool`'s stand-in so far, oldest first.
    ///
    /// # Errors
    ///
    /// Returns an error for a record that cannot be read.
    pub fn stand_in_invocations(&self, tool: &str) -> Result<Vec<Vec<String>>> {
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

impl Drop for HerdrProjectFixture {
    fn drop(&mut self) {
        let _ = Command::new(&self.hc)
            .args(["server", "stop"])
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
