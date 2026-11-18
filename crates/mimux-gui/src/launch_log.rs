use std::{
    fs, io,
    path::{Path, PathBuf},
};

use mimux_models::connections::ConfiguredServerPort;

use crate::window_role::WindowKind;

/// Selects what the window logs, in `tracing`'s filter syntax, such as `mimux_gui=info`.
const FILTER_ENVIRONMENT_VARIABLE: &str = "MIMUX_LOG";

/// Log of one role on one port, under `gui/<port>/` beside the Mimux configuration.
pub(crate) fn path(
    configuration: &Path,
    port: ConfiguredServerPort,
    kind: impl Into<WindowKind>,
) -> PathBuf {
    mimux_gui::port_directory::path(configuration, port)
        .join(format!("{}.log", kind.into().log_name()))
}

/// Starts an empty log, keeping the previous launch's as `<name>.1` so the output of a window
/// that crashed survives the relaunch that follows.
pub(crate) fn rotate(path: &Path) -> io::Result<fs::File> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let mut previous = path.as_os_str().to_owned();
    previous.push(".1");
    match fs::rename(path, previous) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    fs::File::create(path)
}

/// Sends standard output and error, including GTK's own diagnostics, to `log`.
pub(crate) fn redirect_output(log: &fs::File) -> rustix::io::Result<()> {
    rustix::stdio::dup2_stdout(log)?;
    rustix::stdio::dup2_stderr(log)
}

/// Writes the warnings and errors that the window and its libraries trace to standard error,
/// which [`redirect_output`] sends to the log, or what [`FILTER_ENVIRONMENT_VARIABLE`] selects,
/// as the server reads it.
pub(crate) fn trace_warnings() {
    let filter = tracing_subscriber::EnvFilter::try_from_env(FILTER_ENVIRONMENT_VARIABLE)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(filter)
        .finish();
    if let Err(error) = tracing::subscriber::set_global_default(subscriber) {
        eprintln!("writing traced warnings to the log failed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;
    use crate::window_role::WindowRole;

    #[test]
    fn rotation_keeps_only_the_previous_launch() {
        let directory = tempfile::tempdir().unwrap();
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let log = path(
            &directory.path().join("config.toml"),
            port,
            WindowRole::Main,
        );
        assert_eq!(log, directory.path().join("gui/7681/main.log"));

        writeln!(rotate(&log).unwrap(), "first launch").unwrap();
        writeln!(rotate(&log).unwrap(), "second launch").unwrap();
        rotate(&log).unwrap();

        assert_eq!(fs::read_to_string(&log).unwrap(), "");
        assert_eq!(
            fs::read_to_string(directory.path().join("gui/7681/main.log.1")).unwrap(),
            "second launch\n"
        );
    }
}
