//! `mimux demo`: runs the installed server's disposable demo in this terminal.

use mimux_models::connections::ConfiguredServerPort;

use crate::{error::Error, output::Outcome};

/// Runs `mimux-server demo` on `port`, or on the demo's own port when the user names none; the
/// port `MIMUX_PORT` and the configuration choose belongs to the installed server.
pub fn run(port: Option<ConfiguredServerPort>) -> Result<Outcome, Error> {
    let server = crate::lifecycle::installed_server()?;
    let mut command = std::process::Command::new(&server);
    command.arg("demo");
    if let Some(port) = port {
        command.args(["--port", &port.to_string()]);
    }
    replace_process(command, &server)
}

/// Becomes the demo, so Ctrl-C and a termination request reach it alone and it stops in order.
#[cfg(unix)]
fn replace_process(
    mut command: std::process::Command,
    server: &std::path::Path,
) -> Result<Outcome, Error> {
    use std::os::unix::process::CommandExt as _;

    let error = command.exec();
    Err(Error::Unavailable(format!(
        "starting `{}` failed: {error}",
        server.display()
    )))
}

#[cfg(not(unix))]
fn replace_process(
    mut command: std::process::Command,
    server: &std::path::Path,
) -> Result<Outcome, Error> {
    let status = command.status().map_err(|error| {
        Error::Unavailable(format!("starting `{}` failed: {error}", server.display()))
    })?;
    // The demo reports its own failure.
    Ok(Outcome {
        code: if status.success() {
            crate::output::ExitCode::Success
        } else {
            crate::output::ExitCode::Unexpected
        },
        stdout: String::new(),
        stderr: String::new(),
    })
}
