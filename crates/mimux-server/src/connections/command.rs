use std::{
    io::{IsTerminal as _, Read as _},
    path::PathBuf,
    time::Duration,
};

use anyhow::Context as _;
use clap::{Args, Subcommand, ValueEnum};
use mimux_models::connections::{
    ConnectionOrigin, PairingGrant, TailscaleAccess, device_lock::DevicePasscode,
};
use mimux_wire::pb::{self, connection_service_client::ConnectionServiceClient};
use tonic::{Request, transport::Endpoint};

#[derive(Debug, Args)]
pub struct ConnectionArgs {
    #[arg(long)]
    port: u16,
    #[arg(long)]
    data_directory: PathBuf,
    #[arg(long, hide = true)]
    color: bool,
    #[command(subcommand)]
    command: ConnectionCommand,
}

#[derive(Debug, Subcommand)]
enum ConnectionCommand {
    Open {
        #[arg(long)]
        no_open: bool,
    },
    Pair {
        #[arg(long, value_enum)]
        via: Option<PairRoute>,
        #[arg(long)]
        origin: Option<String>,
        #[arg(long)]
        json: bool,
        /// Binds the code to the passcode `mimux pair --passcode-stdin` writes to standard input.
        #[arg(long)]
        passcode_stdin: bool,
    },
    Devices {
        #[command(subcommand)]
        command: DeviceCommand,
    },
}

#[derive(Debug, Subcommand)]
enum DeviceCommand {
    List {
        #[arg(long)]
        json: bool,
    },
    Revoke {
        device_id: String,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PairRoute {
    Local,
    Tailscale,
}

#[derive(Clone)]
struct HostAuthorization(tonic::metadata::MetadataValue<tonic::metadata::Ascii>);

impl tonic::service::Interceptor for HostAuthorization {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, tonic::Status> {
        request
            .metadata_mut()
            .insert("authorization", self.0.clone());
        Ok(request)
    }
}

type ConnectionClient = ConnectionServiceClient<
    tonic::service::interceptor::InterceptedService<tonic::transport::Channel, HostAuthorization>,
>;

pub(crate) async fn run(arguments: ConnectionArgs) -> anyhow::Result<()> {
    let credential = mimux_infra::connections::read_host_credential(&arguments.data_directory)?;
    let channel = Endpoint::from_shared(format!("http://127.0.0.1:{}", arguments.port))?
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(35))
        .connect()
        .await
        .map_err(unreachable)?;
    let authorization =
        format!("Bearer {}", credential.expose()).parse::<tonic::metadata::MetadataValue<_>>()?;
    let mut client =
        ConnectionServiceClient::with_interceptor(channel, HostAuthorization(authorization))
            .max_decoding_message_size(64 * 1024)
            .max_encoding_message_size(4096);
    let color = (arguments.color || std::io::stdout().is_terminal())
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").is_ok_and(|term| term != "dumb");
    match arguments.command {
        ConnectionCommand::Open { no_open } => {
            let status = client
                .get_connection_status(pb::GetConnectionStatusRequest {})
                .await?
                .into_inner();
            let local_origin = ConnectionOrigin::parse(&status.local_origin)
                .context("the server reported an invalid local origin")?;
            let origin = match tailscale_access(&mut client).await? {
                TailscaleAccess::Enabled(origin) => Some(origin.into_origin()),
                _ => None,
            };
            let grant = issue_phone_pairing(&mut client, origin, color).await?;
            let setup = issue_pairing(&mut client, &local_origin, None).await?;
            let mut fragment = url::form_urlencoded::Serializer::new(String::new());
            fragment.append_pair(
                mimux_models::connections::SETUP_URL_FRAGMENT_PARAMETER,
                setup.credential.expose(),
            );
            if let Some(grant) = grant {
                fragment.append_pair("grant_url", &grant.url());
                fragment.append_pair("grant_expires", &grant.expires_at_unix_seconds.to_string());
            }
            let url = format!(
                "{}/settings/connections#{}",
                setup.origin.as_str(),
                fragment.finish()
            );
            if no_open {
                println!("\nManage on this computer:\n{url}");
            } else {
                open::that_detached(&url).context(
                    "opening Connections; use `mimux connect --no-open` to print its address",
                )?;
                println!("\nConnections opened on this computer.");
            }
        }
        ConnectionCommand::Pair {
            via,
            origin,
            json,
            passcode_stdin,
        } => {
            let passcode = passcode_stdin.then(read_passcode).transpose()?;
            run_pair(&mut client, via, origin, passcode, json, color).await?;
        }
        ConnectionCommand::Devices { command } => run_devices(&mut client, command).await?,
    }
    Ok(())
}

fn unreachable(error: tonic::transport::Error) -> anyhow::Error {
    let error = anyhow::Error::new(error);
    let refused = error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|cause| cause.kind() == std::io::ErrorKind::ConnectionRefused)
    });
    if refused {
        anyhow::anyhow!("Mimux isn't running. Start it with `mimux up`.")
    } else {
        error.context("connecting to Mimux")
    }
}

async fn tailscale_access(client: &mut ConnectionClient) -> anyhow::Result<TailscaleAccess> {
    let access = client
        .get_tailscale_access(pb::GetTailscaleAccessRequest {})
        .await?
        .into_inner()
        .access
        .context("missing Tailscale access")?;
    Ok(TailscaleAccess::try_from(access)?)
}

/// Far beyond the longest passcode, so a mistaken pipe is not read whole.
const PASSCODE_INPUT_BYTES_MAX: u64 = 64;

/// The passcode `mimux pair --passcode-stdin` read and wrote to this command's standard input.
fn read_passcode() -> anyhow::Result<DevicePasscode> {
    let mut input = String::new();
    std::io::stdin()
        .take(PASSCODE_INPUT_BYTES_MAX)
        .read_to_string(&mut input)
        .context("reading the passcode from standard input")?;
    DevicePasscode::parse(input).context("the passcode on standard input is invalid")
}

async fn issue_pairing(
    client: &mut ConnectionClient,
    origin: &ConnectionOrigin,
    passcode: Option<&DevicePasscode>,
) -> anyhow::Result<PairingGrant> {
    let response = client
        .issue_pairing_credential(pb::IssuePairingCredentialRequest {
            origin: origin.as_str().to_owned(),
            passcode: passcode.map(|passcode| passcode.expose().to_owned()),
        })
        .await?
        .into_inner();
    Ok(PairingGrant::try_from(response)?)
}

async fn issue_phone_pairing(
    client: &mut ConnectionClient,
    origin: Option<ConnectionOrigin>,
    color: bool,
) -> anyhow::Result<Option<PairingGrant>> {
    let Some(origin) = origin else {
        println!("Enable Tailscale HTTPS in Connections to create a phone pairing code.");
        return Ok(None);
    };
    let grant = issue_pairing(client, &origin, None).await?;
    print_pairing(&grant, "Pair a device", color)?;
    Ok(Some(grant))
}

async fn run_pair(
    client: &mut ConnectionClient,
    via: Option<PairRoute>,
    origin: Option<String>,
    passcode: Option<DevicePasscode>,
    json: bool,
    color: bool,
) -> anyhow::Result<()> {
    let requested = origin
        .as_deref()
        .map(ConnectionOrigin::parse)
        .transpose()
        .context("the selected origin is invalid")?;
    let selected = match (via, requested) {
        (None, Some(origin)) => origin,
        (Some(PairRoute::Local), requested) => {
            let local = client
                .get_connection_status(pb::GetConnectionStatusRequest {})
                .await?
                .into_inner()
                .local_origin;
            let local = ConnectionOrigin::parse(&local)
                .context("the server reported an invalid local origin")?;
            if let Some(origin) = requested {
                anyhow::ensure!(
                    origin == local,
                    "the selected origin is not this server's loopback address"
                );
            }
            local
        }
        (Some(PairRoute::Tailscale) | None, requested) => {
            let TailscaleAccess::Enabled(https_origin) = tailscale_access(client).await? else {
                anyhow::bail!(
                    "Phone access is off. Run `mimux tailscale enable`, then `mimux pair`."
                );
            };
            if let Some(origin) = requested {
                anyhow::ensure!(
                    &origin == https_origin.as_origin(),
                    "the selected origin is not the configured Tailscale address"
                );
            }
            https_origin.into_origin()
        }
    };
    let grant = issue_pairing(client, &selected, passcode.as_ref()).await?;
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"url":grant.url(),"expires_at_unix_seconds":grant.expires_at_unix_seconds})
        );
    } else {
        let title = if passcode.is_some() {
            "Pair a device with a passcode"
        } else {
            "Pair a device"
        };
        print_pairing(&grant, title, color)?;
    }

    Ok(())
}

fn print_pairing(grant: &PairingGrant, title: &str, color: bool) -> anyhow::Result<()> {
    let url = grant.url();
    let code = grant.credential.expose();
    let qr = crate::cli::terminal_qr_code(&url)?;
    let title = if color {
        format!("\x1b[1;38;5;208m{title}\x1b[0m")
    } else {
        title.to_owned()
    };
    let code = if color {
        format!("\x1b[1;36m{code}\x1b[0m")
    } else {
        code.to_owned()
    };
    println!(
        "\n{title}\n\n  Code  {code}\n\nOpen on your phone:\n{url}\n\nExpires in 15 minutes\n\n{qr}"
    );
    Ok(())
}

async fn run_devices(client: &mut ConnectionClient, command: DeviceCommand) -> anyhow::Result<()> {
    match command {
        DeviceCommand::List { json } => {
            let devices = client
                .list_paired_devices(pb::ListPairedDevicesRequest {})
                .await?
                .into_inner()
                .devices;
            if json {
                let devices = devices.into_iter().map(|device| serde_json::json!({"device_id":device.device_id,"label":device.label,"origin":device.origin,"created_at_unix_seconds":device.created_at_unix_seconds,"passcode_required":device.passcode_required})).collect::<Vec<_>>();
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"devices":devices})
                );
            } else if devices.is_empty() {
                println!("No browsers are paired.");
            } else {
                for device in devices {
                    let passcode = device.passcode_required.then_some("  passcode");
                    println!(
                        "{}  {}  {}{}",
                        device.device_id,
                        device.label,
                        device.origin,
                        passcode.unwrap_or_default()
                    );
                }
            }
        }
        DeviceCommand::Revoke { device_id } => {
            client
                .revoke_paired_device(pb::RevokePairedDeviceRequest { device_id })
                .await?;
            println!("Browser access revoked.");
        }
    }
    Ok(())
}
