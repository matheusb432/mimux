use std::{io::IsTerminal as _, path::PathBuf, time::Duration};

use anyhow::Context as _;
use clap::{Args, Subcommand, ValueEnum};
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
    Lan {
        #[command(subcommand)]
        command: LanCommand,
    },
    Pair {
        #[arg(long, value_enum, default_value = "lan")]
        via: PairRoute,
        #[arg(long)]
        origin: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Devices {
        #[command(subcommand)]
        command: DeviceCommand,
    },
}

#[derive(Debug, Subcommand)]
enum LanCommand {
    Enable {
        #[arg(long)]
        listen_port: Option<u16>,
    },
    Status {
        #[arg(long)]
        json: bool,
    },
    Disable,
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
    Lan,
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
        .context("connecting to Mimux; run `mimux connect` to prepare and start the service")?;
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
            let access = client
                .get_tailscale_access(pb::GetTailscaleAccessRequest {})
                .await?
                .into_inner();
            let origin = match access.state {
                Some(pb::get_tailscale_access_response::State::HttpsOrigin(origin)) => Some(origin),
                _ => status
                    .lan
                    .filter(|lan| lan.enabled)
                    .and_then(|lan| lan.ip_origins.into_iter().next()),
            };
            let grant = issue_phone_pairing(&mut client, origin, color).await?;
            let setup = client
                .issue_pairing_credential(pb::IssuePairingCredentialRequest {
                    origin: status.local_origin,
                })
                .await?
                .into_inner();
            let mut fragment = url::form_urlencoded::Serializer::new(String::new());
            fragment.append_pair(
                "setup",
                setup
                    .url
                    .split_once("#pair=")
                    .context("missing setup credential")?
                    .1,
            );
            if let Some(grant) = grant {
                fragment.append_pair("grant_url", &grant.url);
                fragment.append_pair("grant_expires", &grant.expires_at_unix_seconds.to_string());
            }
            let url = format!(
                "{}/settings/connections#{}",
                setup
                    .url
                    .split_once("/#pair=")
                    .context("missing setup address")?
                    .0,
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
        ConnectionCommand::Lan { command } => run_lan(&mut client, command).await?,
        ConnectionCommand::Pair { via, origin, json } => {
            run_pair(&mut client, via, origin, json, color).await?;
        }
        ConnectionCommand::Devices { command } => run_devices(&mut client, command).await?,
    }
    Ok(())
}

async fn issue_phone_pairing(
    client: &mut ConnectionClient,
    origin: Option<String>,
    color: bool,
) -> anyhow::Result<Option<pb::IssuePairingCredentialResponse>> {
    let Some(origin) = origin else {
        println!("Enable network access in Connections to create a phone pairing code.");
        return Ok(None);
    };
    let grant = client
        .issue_pairing_credential(pb::IssuePairingCredentialRequest { origin })
        .await?
        .into_inner();
    print_pairing(&grant, color)?;
    Ok(Some(grant))
}

async fn run_lan(client: &mut ConnectionClient, command: LanCommand) -> anyhow::Result<()> {
    match command {
        LanCommand::Enable { listen_port } => {
            client
                .enable_lan_access(pb::EnableLanAccessRequest {
                    port: listen_port.map(u32::from),
                })
                .await?;
            println!("LAN access enabled (unencrypted HTTP). Run `mimux pair` to connect a phone.");
        }
        LanCommand::Disable => {
            client
                .disable_lan_access(pb::DisableLanAccessRequest {})
                .await?;
            println!(
                "LAN access disabled. Named shells remain available through other connections."
            );
        }
        LanCommand::Status { json } => {
            let lan = client
                .get_connection_status(pb::GetConnectionStatusRequest {})
                .await?
                .into_inner()
                .lan
                .context("missing LAN status")?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"enabled":lan.enabled,"configured_enabled":lan.configured_enabled,"port":lan.port,"ip_origins":lan.ip_origins,"error":lan.error})
                );
            } else {
                println!(
                    "LAN access: {}\nPort: {}",
                    if lan.enabled { "enabled" } else { "disabled" },
                    lan.port
                );
                for origin in lan.ip_origins {
                    println!("URL: {origin}");
                }
                if let Some(error) = lan.error {
                    println!("Problem: {error}");
                }
            }
        }
    }
    Ok(())
}

async fn run_pair(
    client: &mut ConnectionClient,
    via: PairRoute,
    origin: Option<String>,
    json: bool,
    color: bool,
) -> anyhow::Result<()> {
    let selected = match via {
        PairRoute::Lan => {
            let lan = client
                .get_connection_status(pb::GetConnectionStatusRequest {})
                .await?
                .into_inner()
                .lan
                .context("missing LAN status")?;
            anyhow::ensure!(
                lan.enabled,
                "LAN access is disabled; run `mimux lan enable` first"
            );
            if let Some(origin) = &origin {
                anyhow::ensure!(
                    lan.ip_origins.contains(origin),
                    "the selected origin is not a reported LAN address"
                );
            }
            origin
                .or_else(|| lan.ip_origins.into_iter().next())
                .context(
                    "No local network address is available. Join Wi-Fi or Ethernet and retry.",
                )?
        }
        PairRoute::Tailscale => {
            let access = client
                .get_tailscale_access(pb::GetTailscaleAccessRequest {})
                .await?
                .into_inner();
            let Some(pb::get_tailscale_access_response::State::HttpsOrigin(https_origin)) =
                access.state
            else {
                anyhow::bail!(
                    "Tailscale HTTPS is unavailable; run `mimux tailscale status` for setup details"
                );
            };
            if let Some(origin) = origin {
                anyhow::ensure!(
                    origin == https_origin,
                    "the selected origin is not the configured Tailscale address"
                );
            }
            https_origin
        }
    };
    let grant = client
        .issue_pairing_credential(pb::IssuePairingCredentialRequest { origin: selected })
        .await?
        .into_inner();
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"url":grant.url,"expires_at_unix_seconds":grant.expires_at_unix_seconds})
        );
    } else {
        print_pairing(&grant, color)?;
    }

    Ok(())
}

fn print_pairing(grant: &pb::IssuePairingCredentialResponse, color: bool) -> anyhow::Result<()> {
    let (_, code) = grant
        .url
        .split_once("/#pair=")
        .context("missing pairing code")?;
    let qr = qrcode::QrCode::new(grant.url.as_bytes())?
        .render::<qrcode::render::unicode::Dense1x2>()
        .dark_color(qrcode::render::unicode::Dense1x2::Light)
        .light_color(qrcode::render::unicode::Dense1x2::Dark)
        .build();
    let title = if color {
        "\x1b[1;38;5;208mPair a device\x1b[0m"
    } else {
        "Pair a device"
    };
    let code = if color {
        format!("\x1b[1;36m{code}\x1b[0m")
    } else {
        code.to_owned()
    };
    println!(
        "\n{title}\n\n  Code  {code}\n\nOpen on your phone:\n{}\n\nExpires in 15 minutes\n\n{qr}",
        grant.url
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
                let devices = devices.into_iter().map(|device| serde_json::json!({"device_id":device.device_id,"label":device.label,"origin":device.origin,"created_at_unix_seconds":device.created_at_unix_seconds})).collect::<Vec<_>>();
                println!(
                    "{}",
                    serde_json::json!({"schema_version":1,"devices":devices})
                );
            } else if devices.is_empty() {
                println!("No browsers are paired.");
            } else {
                for device in devices {
                    println!("{}  {}  {}", device.device_id, device.label, device.origin);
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
