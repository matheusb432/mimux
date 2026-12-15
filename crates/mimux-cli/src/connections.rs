use std::{
    io::IsTerminal as _,
    time::{Duration, Instant},
};

use clap::Args;
use mimux_models::{
    MachineName,
    connections::{ConfiguredServerPort, ConnectionLabel, ConnectionOrigin, PairingCredential},
};
use mimux_wire::pb;

use crate::{
    app::{configured_port, resolved_port},
    cli::{DeviceCommand, DevicePasscodeCommand, LanCommand, PairArgs, PairRoute},
    config::UserConfig,
    error::Error,
    json::{DecodeJson, Json},
    machine_name::MachineNameChoice,
    output::{ExitCode, Outcome},
    process::CommandRunner,
};

mod passcode;

/// How long `connect` waits for a server it started, which creates and migrates its database on
/// a first start.
const SERVER_READY_WAIT_MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Args)]
#[command(after_long_help = r#"Example:
  mimux pair --via local --json
  mimux devices pair '{"credential":"123456","label":"CLI"}'

The pairing grant must match this loopback server. --origin selects the device origin
on the same site. The returned cookie authenticates later native API requests."#)]
pub(crate) struct PairDeviceArguments {
    #[arg(value_name = "JSON_PAYLOAD")]
    payload: Json<PairDevicePayload>,
    #[arg(long, value_parser = parse_origin)]
    origin: Option<ConnectionOrigin>,
}

fn parse_origin(value: &str) -> Result<ConnectionOrigin, String> {
    ConnectionOrigin::parse(value).map_err(|error| error.to_string())
}

#[derive(Clone, Debug)]
struct PairDevicePayload {
    credential: PairingCredential,
    label: ConnectionLabel,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PairDeviceJson {
    credential: String,
    label: String,
}

impl DecodeJson for PairDevicePayload {
    type Input = PairDeviceJson;
    fn decode(input: PairDeviceJson) -> Result<Self, String> {
        Ok(Self {
            credential: PairingCredential::parse(input.credential)
                .map_err(|error| error.to_string())?,
            label: ConnectionLabel::parse(input.label).map_err(|error| error.to_string())?,
        })
    }
}

/// Prepares and starts Mimux unless it runs, naming this machine first, since the server does not
/// start without a name; a running server keeps the name it started with. When Mimux neither runs
/// nor starts, including when its configuration cannot be read, it reports what `mimux doctor`
/// finds.
pub async fn connect(
    port_flag: Option<ConfiguredServerPort>,
    no_open: bool,
    requested_name: Option<MachineName>,
) -> Result<Outcome, Error> {
    let loaded = UserConfig::load().and_then(|configuration| {
        let port = configured_port(port_flag, &configuration)?;
        Ok((configuration, port))
    });
    let (mut configuration, port) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            return Ok(
                crate::doctor::after_failed_start(port_flag, Outcome::from_error(&error)).await,
            );
        }
    };
    let machine_name = match ensure_running(port, &mut configuration, requested_name).await {
        Ok(machine_name) => machine_name,
        Err(NotRunning::Renamed(error)) => return Err(error),
        Err(NotRunning::Failed(failure)) => {
            return Ok(crate::doctor::after_failed_start(Some(port), failure).await);
        }
    };
    let mut arguments = vec!["open".to_owned()];
    if no_open {
        arguments.push("--no-open".to_owned());
    }
    let mut outcome = delegate(port, arguments)?;
    if let Some(machine_name) = machine_name {
        outcome.stdout.insert_str(0, &format!("{machine_name}\n"));
    }
    Ok(outcome)
}

enum NotRunning {
    /// Mimux runs under another name than the one requested.
    Renamed(Error),
    /// Mimux neither runs nor starts; what failed, as `connect` reports it.
    Failed(Outcome),
}

impl From<Error> for NotRunning {
    fn from(error: Error) -> Self {
        Self::Failed(Outcome::from_error(&error))
    }
}

/// Starts Mimux unless it runs, and returns the name it gave this machine when it started it.
async fn ensure_running(
    port: ConfiguredServerPort,
    configuration: &mut UserConfig,
    requested_name: Option<MachineName>,
) -> Result<Option<MachineNameChoice>, NotRunning> {
    crate::lifecycle::installed_server()?;
    let health = crate::server::status(port, false)?;
    if health.code == ExitCode::Success {
        if let Some(requested) = requested_name
            && !crate::machine_name::is_configured(configuration, &requested)
        {
            return Err(NotRunning::Renamed(Error::Conflict(format!(
                "Mimux is already running; rename this machine with `mimux setup --name {requested}`, then `mimux up`"
            ))));
        }
        return Ok(None);
    }
    if health.code != ExitCode::Inactive {
        return Err(NotRunning::Failed(health));
    }
    Ok(Some(start(port, configuration, requested_name).await?))
}

/// Names this machine, sets Mimux up when its service is not registered, starts it, and waits until
/// it answers on its local socket.
async fn start(
    port: ConfiguredServerPort,
    configuration: &mut UserConfig,
    requested_name: Option<MachineName>,
) -> Result<MachineNameChoice, Error> {
    let choice = crate::machine_name::choose_for(configuration, requested_name)?;
    crate::machine_name::save(configuration, &choice)?;
    let service = mimux_native_service::MimuxService::status()
        .map_err(|error| Error::Unavailable(error.to_string()))?;
    if service == mimux_native_service::ServiceStatus::NotInstalled {
        crate::lifecycle::setup(port, configuration, None, true).await?;
    }
    crate::lifecycle::up()?;
    let deadline = Instant::now() + SERVER_READY_WAIT_MAX;
    loop {
        // The listener binds before the server writes the host credential that the delegated
        // command reads; the local socket opens once it has.
        if crate::server::status(port, false)?.code == ExitCode::Success
            && crate::rpc::connect(port).await.is_ok()
        {
            return Ok(choice);
        }
        if Instant::now() >= deadline {
            return Err(Error::Unavailable(format!(
                "Mimux did not become ready within {} seconds",
                SERVER_READY_WAIT_MAX.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub fn lan(port: ConfiguredServerPort, command: LanCommand) -> Result<Outcome, Error> {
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

pub async fn pair(
    port: Option<ConfiguredServerPort>,
    arguments: PairArgs,
) -> Result<Outcome, Error> {
    let origin = arguments
        .origin
        .as_deref()
        .map(ConnectionOrigin::parse)
        .transpose()
        .map_err(|_| Error::InvalidInvocation("The selected origin is invalid.".to_owned()))?;
    let passcode = if arguments.passcode_stdin {
        Some(passcode::read().await?)
    } else {
        None
    };
    let port = resolved_port(port)?;
    let mut delegated = vec![
        "pair".to_owned(),
        "--via".to_owned(),
        match arguments.via {
            PairRoute::Local => "local",
            PairRoute::Lan => "lan",
            PairRoute::Tailscale => "tailscale",
        }
        .to_owned(),
    ];
    if let Some(origin) = origin {
        delegated.extend(["--origin".to_owned(), origin.as_str().to_owned()]);
    }
    if arguments.json {
        delegated.push("--json".to_owned());
    }
    match passcode {
        Some(passcode) => {
            delegated.push("--passcode-stdin".to_owned());
            delegate_with_input(port, delegated, Some(passcode.expose().as_bytes()))
        }
        None => delegate(port, delegated),
    }
}

pub async fn devices(
    port: Option<ConfiguredServerPort>,
    command: DeviceCommand,
) -> Result<Outcome, Error> {
    let mut arguments = vec!["devices".to_owned()];
    match command {
        DeviceCommand::Passcode { command } => return device_passcode(port, command).await,
        DeviceCommand::Pair(arguments) => {
            let port = resolved_port(port)?;
            // Pairing acts for a browser origin, which only the loopback listener reads.
            let client = mimux_client::local_server::connect_loopback(port).await?;
            let origin = arguments.origin.map_or_else(
                || format!("http://127.0.0.1:{port}"),
                |origin| origin.as_str().to_owned(),
            );
            let mut value = mimux_client::request(mimux_wire::pb::PairDeviceRequest {
                credential: arguments.payload.0.credential.expose().to_owned(),
                label: arguments.payload.0.label.as_str().to_owned(),
                credential_in_response: false,
            });
            value.metadata_mut().insert(
                "origin",
                origin
                    .parse()
                    .map_err(|_| Error::InvalidInvocation("invalid device origin".into()))?,
            );
            let response = client
                .connections()
                .pair_device(value)
                .await
                .map_err(|status| crate::rpc::error(&status))?;
            let cookie = response
                .metadata()
                .get("set-cookie")
                .and_then(|cookie| cookie.to_str().ok())
                .ok_or_else(|| Error::Unexpected("Mimux omitted the paired device cookie".into()))?
                .to_owned();
            return Outcome::json(
                ExitCode::Success,
                &serde_json::json!({"id": response.into_inner().device_id, "cookie": cookie}),
            );
        }
        DeviceCommand::List(status) => {
            arguments.push("list".to_owned());
            if status.json {
                arguments.push("--json".to_owned());
            }
        }
        DeviceCommand::Revoke { device_id } => arguments.extend(["revoke".to_owned(), device_id]),
    }
    delegate(resolved_port(port)?, arguments)
}

async fn device_passcode(
    port: Option<ConfiguredServerPort>,
    command: DevicePasscodeCommand,
) -> Result<Outcome, Error> {
    match command {
        DevicePasscodeCommand::Set { device_id } => {
            let passcode = passcode::read().await?;
            mimux_client::local_server::connect(resolved_port(port)?)
                .await?
                .connections()
                .set_paired_device_passcode(mimux_client::request(
                    pb::SetPairedDevicePasscodeRequest {
                        device_id: device_id.as_str().to_owned(),
                        passcode: passcode.expose().to_owned(),
                    },
                ))
                .await
                .map_err(|status| crate::rpc::error(&status))?;
            Ok(Outcome::success(
                "Passcode set. The device's sessions ended; it asks for the passcode next.",
            ))
        }
        DevicePasscodeCommand::Clear { device_id } => {
            mimux_client::local_server::connect(resolved_port(port)?)
                .await?
                .connections()
                .clear_paired_device_passcode(mimux_client::request(
                    pb::ClearPairedDevicePasscodeRequest {
                        device_id: device_id.as_str().to_owned(),
                    },
                ))
                .await
                .map_err(|status| crate::rpc::error(&status))?;
            Ok(Outcome::success(
                "Passcode cleared. The device's sessions ended; it opens without a passcode next.",
            ))
        }
    }
}

fn delegate(port: ConfiguredServerPort, arguments: Vec<String>) -> Result<Outcome, Error> {
    delegate_with_input(port, arguments, None)
}

/// Runs the server's connection command, writing `input`, when given, to its standard input.
fn delegate_with_input(
    port: ConfiguredServerPort,
    arguments: Vec<String>,
    input: Option<&[u8]>,
) -> Result<Outcome, Error> {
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
        .run_with_input(&server, &delegated, &[], input)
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
