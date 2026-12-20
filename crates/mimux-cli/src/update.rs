//! Embed the installer at build time to share its checksum and replacement logic.

use std::{fs, path::PathBuf, time::Duration};

use mimux_models::connections::ConfiguredServerPort;

use crate::{
    app::resolved_port,
    error::Error,
    output::{ExitCode, Outcome},
    process::CommandRunner,
};

#[derive(Debug, clap::Args)]
pub struct Arguments {
    /// Release number (X.Y.Z). Defaults to the latest GitHub release.
    version: Option<ReleaseVersion>,
    /// Trusted directory or URL containing the release archives and SHA256SUMS.
    #[arg(long, value_parser = parse_source)]
    from: Option<String>,
}

#[derive(Clone, Debug)]
struct ReleaseVersion(String);

impl std::str::FromStr for ReleaseVersion {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.strip_prefix('v').unwrap_or(value);
        let mut parts = value.split('.');
        if (0..3).all(|_| {
            parts.next().is_some_and(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
            })
        }) && parts.next().is_none()
        {
            Ok(Self(value.to_owned()))
        } else {
            Err("expected a release number X.Y.Z")
        }
    }
}

// PowerShell accepts several Unicode dashes as parameter prefixes with -File.
fn parse_source(source: &str) -> Result<String, &'static str> {
    if source.is_empty() || source.starts_with(['-', '–', '—', '―']) {
        return Err("expected a release directory or URL");
    }
    Ok(source.to_owned())
}

#[cfg(target_os = "linux")]
const INSTALLER: &str = include_str!("../../../install.sh");
#[cfg(windows)]
const INSTALLER: &str = include_str!("../../../install.ps1");

fn installation() -> Result<PathBuf, Error> {
    #[cfg(target_os = "linux")]
    let directory = std::env::home_dir().map(|home| home.join(".local/bin"));
    #[cfg(windows)]
    let directory =
        std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Programs/mimux"));
    let directory = directory
        .ok_or_else(|| Error::Unavailable("cannot locate release installation".to_owned()))?;
    let installed = directory.join(if cfg!(windows) { "mimux.exe" } else { "mimux" });
    let current = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| Error::Unexpected(format!("locating mimux failed: {error}")))?;
    if installed.is_symlink() || !installed.canonicalize().is_ok_and(|path| path == current) {
        return Err(Error::Conflict(format!(
            "run `{} update` from a release installation",
            installed.display()
        )));
    }
    Ok(directory)
}

fn prepare_installer(arguments: &Arguments, script: String) -> (&'static str, Vec<String>) {
    #[cfg(windows)]
    let (shell, mut options, version, from) = (
        "powershell.exe",
        vec![
            "-NoProfile".to_owned(),
            "-NonInteractive".to_owned(),
            "-ExecutionPolicy".to_owned(),
            "Bypass".to_owned(),
            "-File".to_owned(),
            script,
            "-Update".to_owned(),
        ],
        "-Version",
        "-From",
    );
    #[cfg(target_os = "linux")]
    let (shell, mut options, version, from) = (
        "bash",
        vec![script, "--update".to_owned()],
        "--version",
        "--from",
    );
    if let Some(number) = &arguments.version {
        options.extend([version.to_owned(), number.0.clone()]);
    }
    if let Some(source) = &arguments.from {
        options.extend([from.to_owned(), source.clone()]);
    }
    (shell, options)
}

pub(super) fn run(
    port: Option<ConfiguredServerPort>,
    arguments: &Arguments,
) -> Result<Outcome, Error> {
    let directory = installation()?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(".mimux-update.lock"))
        .map_err(|error| Error::Unavailable(format!("opening update lock failed: {error}")))?;
    lock.try_lock().map_err(|error| {
        Error::Conflict(format!("cannot lock this installation for update: {error}"))
    })?;

    let temporary = tempfile::tempdir().map_err(|error| {
        Error::Unexpected(format!("creating installer directory failed: {error}"))
    })?;
    let script = temporary.path().join(if cfg!(windows) {
        "install.ps1"
    } else {
        "install.sh"
    });
    fs::write(&script, INSTALLER)
        .map_err(|error| Error::Unexpected(format!("writing installer failed: {error}")))?;
    let script = script
        .into_os_string()
        .into_string()
        .map_err(|_| Error::Unavailable("the installer path is not UTF-8".to_owned()))?;
    let (shell, options) = prepare_installer(arguments, script);
    #[cfg(target_os = "linux")]
    let mut options = options;
    #[cfg(target_os = "linux")]
    let desktop = directory.join("mimux-gui").is_file();
    #[cfg(target_os = "linux")]
    if desktop {
        options.push("--desktop".to_owned());
    }
    let port = resolved_port(port)?;
    let output = CommandRunner::new(Duration::from_secs(3600))
        .run(shell, &options, &[("MIMUX_PORT", port.to_string())])
        .map_err(|error| Error::Unexpected(error.to_string()))?;
    if !output.status.success() {
        return Err(Error::Unexpected(format!(
            "update failed: {}",
            output.diagnostic()
        )));
    }
    let outcome = Outcome {
        code: ExitCode::Success,
        stdout: output.stdout,
        stderr: output.stderr,
    };
    #[cfg(target_os = "linux")]
    if desktop {
        let mut outcome = outcome;
        restart_desktop(&directory, port, &mut outcome);
        return Ok(outcome);
    }
    Ok(outcome)
}

#[cfg(target_os = "linux")]
fn restart_desktop(directory: &std::path::Path, port: ConfiguredServerPort, outcome: &mut Outcome) {
    use std::{
        fmt::Write as _,
        os::unix::process::CommandExt as _,
        process::{Command, Stdio},
    };

    let gui = directory.join("mimux-gui");
    let environment = [
        ("MIMUX_PORT", port.to_string()),
        ("GITHUB_TOKEN", String::new()),
    ];
    let runner = CommandRunner::new(Duration::from_secs(60));
    let run_desktop_command =
        |program: &std::path::Path, args: &[String]| -> Result<String, String> {
            let output = runner
                .run(program, args, &environment)
                .map_err(|error| error.to_string())?;
            if output.status.success() {
                Ok(output.stdout)
            } else {
                Err(output.diagnostic())
            }
        };
    // An SSH shell can see a running window through the bus but lack a display to reopen it.
    let restart = |window: &str| -> Result<(), String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
            return Ok(());
        }
        let running = || {
            run_desktop_command(&gui, &[window.to_owned(), "status".to_owned()])
                .map(|status| status.contains(" (pid "))
        };
        if !running()? {
            return Ok(());
        }
        run_desktop_command(&gui, &[window.to_owned(), "stop".to_owned()])?;
        let mut child = Command::new(&gui)
            .args([window, "--background"])
            .env("MIMUX_PORT", port.to_string())
            .env_remove("GITHUB_TOKEN")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if running()? {
                return Ok(());
            }
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())?
                && !status.success()
            {
                return Err(format!("launch failed with {status}"));
            }
        }
        Err("window did not register on the session bus".to_owned())
    };
    for (name, result) in [
        ("quake", restart("quake")),
        ("Ask", restart("ask")),
        (
            "Mimo",
            run_desktop_command(&directory.join("mimux-pet"), &["restart".to_owned()]).map(|_| ()),
        ),
    ] {
        if let Err(error) = result {
            outcome.code = ExitCode::Unexpected;
            let _ = writeln!(
                outcome.stderr,
                "Updated Mimux, but restarting {name} failed: {error}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use crate::cli::Cli;

    #[test]
    fn update_rejects_script_flags_disguised_as_release_inputs() {
        for args in [
            ["--", "-From"],
            ["--from=-Update", "1.2.3"],
            ["--from", "–Version"],
        ] {
            assert!(Cli::try_parse_from(["mimux", "update"].into_iter().chain(args)).is_err());
        }
    }
}
