use std::{
    io::IsTerminal as _,
    time::{Duration, Instant},
};

use crate::{
    cli::{DeviceCommand, LanCommand, PairArgs, PairRoute},
    config::UserConfig,
    error::Error,
    output::{ExitCode, Outcome},
    process::CommandRunner,
};

pub async fn open(
    port: u16,
    configuration: &mut UserConfig,
    no_open: bool,
) -> Result<Outcome, Error> {
    crate::lifecycle::installed_server()?;
    let health = crate::server::status(port, false)?;
    if health.code != ExitCode::Success {
        if health.code != ExitCode::Inactive {
            return Ok(health);
        }
        let service = mimux_native_service::MimuxService::status()
            .map_err(|error| Error::Unavailable(error.to_string()))?;
        if service == mimux_native_service::ServiceStatus::NotInstalled {
            crate::lifecycle::setup(port, configuration).await?;
        }
        crate::lifecycle::up()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if crate::server::status(port, false)?.code == ExitCode::Success {
                break;
            }
            if Instant::now() >= deadline {
                return Err(Error::Unavailable("Mimux did not become healthy within 10 seconds. Run `mimux status` and inspect the service logs.".to_owned()));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let mut arguments = vec!["open".to_owned()];
    if no_open {
        arguments.push("--no-open".to_owned());
    }
    delegate(port, arguments)
}

pub fn lan(port: u16, command: LanCommand) -> Result<Outcome, Error> {
    let mut arguments = vec!["lan".to_owned()];
    match command {
        LanCommand::Enable { listen_port } => {
            arguments.push("enable".to_owned());
            if let Some(port) = listen_port {
                arguments.extend(["--listen-port".to_owned(), port.to_string()]);
            }
        }
        LanCommand::Disable => arguments.push("disable".to_owned()),
        LanCommand::Status(status) => {
            arguments.push("status".to_owned());
            if status.json {
                arguments.push("--json".to_owned());
            }
        }
    }
    delegate(port, arguments)
}

pub fn pair(port: u16, arguments: PairArgs) -> Result<Outcome, Error> {
    let mut delegated = vec![
        "pair".to_owned(),
        "--via".to_owned(),
        match arguments.via {
            PairRoute::Lan => "lan",
            PairRoute::Tailscale => "tailscale",
        }
        .to_owned(),
    ];
    if let Some(origin) = arguments.origin {
        delegated.extend(["--origin".to_owned(), origin]);
    }
    if arguments.json {
        delegated.push("--json".to_owned());
    }
    delegate(port, delegated)
}

pub fn devices(port: u16, command: DeviceCommand) -> Result<Outcome, Error> {
    let mut arguments = vec!["devices".to_owned()];
    match command {
        DeviceCommand::List(status) => {
            arguments.push("list".to_owned());
            if status.json {
                arguments.push("--json".to_owned());
            }
        }
        DeviceCommand::Revoke { device_id } => arguments.extend(["revoke".to_owned(), device_id]),
    }
    delegate(port, arguments)
}

fn delegate(port: u16, arguments: Vec<String>) -> Result<Outcome, Error> {
    let server = crate::lifecycle::installed_server()?;
    let database = crate::config::database_path()?;
    let directory = database.parent().ok_or_else(|| {
        Error::InvalidInvocation("The Mimux database has no parent directory.".to_owned())
    })?;
    let mut delegated = vec![
        "connections".to_owned(),
        "--port".to_owned(),
        port.to_string(),
        "--data-directory".to_owned(),
        directory.to_string_lossy().into_owned(),
    ];
    if std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        delegated.push("--color".to_owned());
    }
    delegated.extend(arguments);
    let output = CommandRunner::new(Duration::from_secs(40))
        .run(&server.to_string_lossy(), &delegated, &[])
        .map_err(|error| Error::Unavailable(error.to_string()))?;
    if !output.status.success() {
        return Err(Error::Unavailable(output.diagnostic()));
    }
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}
