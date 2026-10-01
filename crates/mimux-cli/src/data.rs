use std::{ffi::OsStr, fs, io, path::Path, process::Command};

use mimux_native_service::{MimuxService, ServiceStatus};

use crate::{
    cli::DataCommand,
    config::UserConfig,
    error::Error,
    output::{ExitCode, Outcome},
};

const SNAPSHOT_CONFIG_FILE_NAME: &str = "config.toml";

pub fn dispatch(command: DataCommand) -> Result<Outcome, Error> {
    match command {
        DataCommand::Export { to } => export(&to),
        DataCommand::Import { from } => import(&from),
    }
}

fn export(to: &Path) -> Result<Outcome, Error> {
    run_server_data([OsStr::new("export"), OsStr::new("--to"), to.as_os_str()])?;
    if let Err(error) = copy_portable_config(to) {
        let _ = fs::remove_dir_all(to);
        return Err(error);
    }
    Ok(success(String::new()))
}

fn import(from: &Path) -> Result<Outcome, Error> {
    run_server_data([
        OsStr::new("stage-import"),
        OsStr::new("--from"),
        from.as_os_str(),
    ])?;

    let server_was_active = matches!(
        MimuxService::status().map_err(|error| crate::lifecycle::native_service_error(&error))?,
        ServiceStatus::Running
    );
    if server_was_active {
        crate::lifecycle::down()?;
    }
    run_server_data([OsStr::new("finish-import")])?;
    restore_portable_config(from)?;
    if server_was_active {
        crate::lifecycle::up().map_err(|error| {
            Error::Unexpected(format!(
                "Mimux data was imported, but the server did not start: {error}"
            ))
        })?;
    }
    Ok(success(format!(
        "imported Mimux data from {}\n",
        from.display()
    )))
}

fn run_server_data<'argument>(
    arguments: impl IntoIterator<Item = &'argument OsStr>,
) -> Result<(), Error> {
    let server = crate::lifecycle::installed_server()?;
    let status = Command::new(&server)
        .arg("data")
        .args(arguments)
        .status()
        .map_err(|error| {
            Error::Unexpected(format!("running `{}` failed: {error}", server.display()))
        })?;
    if !status.success() {
        return Err(Error::Unexpected(format!(
            "`mimux-server data` failed with {status}"
        )));
    }
    Ok(())
}

fn success(stderr: String) -> Outcome {
    Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr,
    }
}

fn copy_portable_config(to: &Path) -> Result<(), Error> {
    let source = UserConfig::resolved_path()?;
    match fs::copy(&source, to.join(SNAPSHOT_CONFIG_FILE_NAME)) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::Unexpected(format!(
            "copying the Mimux configuration at `{}` failed: {error}",
            source.display()
        ))),
    }
}

fn restore_portable_config(from: &Path) -> Result<(), Error> {
    let source = from.join(SNAPSHOT_CONFIG_FILE_NAME);
    if !source.is_file() {
        return Ok(());
    }
    let destination = UserConfig::resolved_path()?;
    if let Some(parent) = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| {
            Error::Unexpected(format!(
                "creating the Mimux configuration directory `{}` failed: {error}",
                parent.display()
            ))
        })?;
    }
    fs::copy(&source, &destination)
        .map(|_| ())
        .map_err(|error| {
            Error::Unexpected(format!(
                "restoring the Mimux configuration to `{}` failed: {error}",
                destination.display()
            ))
        })
}
