//! `mimux-server phone-computers` exports this box's wake configuration as a QR code or a file.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use clap::Args;
use mimux_application::ports::LocalNetworkReader as _;
use mimux_infra::{
    local_networks::LocalNetworkSource, remote_host_home_addresses::RemoteHostHomeAddressFile,
    ssh::SshRemoteHosts, tailnet_peers::TailscaleTailnet,
};
use mimux_models::{
    LocalNetwork, MachineName, RemoteHost, RemoteHostWakeTarget,
    connections::HttpsConnectionOrigin,
    phone_computer_list::{ConfiguredPhoneComputer, PhoneComputerList, ProbeAddresses},
};
use mimux_wire::phone_computer_list::{phone_computer_list_from_toml, phone_computer_list_to_toml};

use crate::config_file::ServerConfigPath;

#[derive(Args, Debug)]
pub struct PhoneComputersArgs {
    /// The list the phone holds now, when it holds one, whose computers' kinds the new list keeps.
    #[arg(long, value_name = "FILE")]
    present: Option<PathBuf>,
    /// Where to write the new list.
    #[arg(long, value_name = "FILE", required_unless_present = "qr")]
    output: Option<PathBuf>,
    /// Print the list as a QR code.
    #[arg(long, conflicts_with_all = ["output", "present"])]
    qr: bool,
}

/// What this box knows of where each configured machine is, read once.
struct MachineAddresses {
    this_box: MachineName,
    home_addresses: HashMap<RemoteHost, Ipv4Addr>,
    tailnet: Option<mimux_infra::tailnet_peers::TailnetStatus>,
    local_networks: Vec<LocalNetwork>,
    ssh: SshRemoteHosts,
}

pub(crate) async fn run(
    arguments: PhoneComputersArgs,
    state_directory: &crate::paths::StateDirectory,
) -> anyhow::Result<()> {
    let config_path = ServerConfigPath::from_environment(false)?;
    let this_box = crate::remote_hosts::configured_machine_name(&config_path)?;
    let hosts = mimux_infra::remote_hosts::read(config_path.as_path())?.hosts;
    let wake_targets = mimux_infra::remote_hosts::read_wake_targets(config_path.as_path(), &hosts)?;
    let machines = MachineAddresses::read(this_box.clone(), &hosts, state_directory).await;
    let mut configured = Vec::new();
    for host in std::iter::once(this_box.as_remote_host()).chain(&hosts) {
        let Some(target) = wake_targets.get(host) else {
            println!(
                "{host} stays off the list: this box's configuration gives it no wake target in \
                 `remote.wake`"
            );
            continue;
        };
        let Some(addresses) = machines.addresses(host, target).await else {
            println!("{host} stays off the list: this box knows no address to look for it at");
            continue;
        };
        configured.push(ConfiguredPhoneComputer {
            name: host.into(),
            wake: *target,
            addresses,
        });
    }
    let present = arguments.present.as_deref().and_then(read_present_list);
    let mut list = PhoneComputerList::written_over(configured, present.as_ref())?;
    let proxy = mimux_infra::remote_hosts::read_proxy(config_path.as_path())?;
    let (page_origins, source) = match (proxy, machines.page_origins(&hosts).await) {
        (Some(proxy), tailscale) => {
            let mut origins = vec![proxy.origin];
            for origin in tailscale.into_iter().flatten() {
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
            (
                Some(origins),
                "from the configured proxy and available Tailscale names",
            )
        }
        (None, Some(origins)) => (Some(origins), "from Tailscale's names"),
        (None, None) => (
            present
                .as_ref()
                .and_then(PhoneComputerList::page_origins)
                .map(<[_]>::to_vec),
            "kept from the phone's list, as Tailscale names neither this box nor its hosts",
        ),
    };
    match page_origins {
        Some(origins) => {
            let shown = origins
                .iter()
                .map(HttpsConnectionOrigin::as_str)
                .collect::<Vec<_>>();
            println!(
                "pages the wake relay admits, {source}: {}",
                shown.join(", ")
            );
            list = list.with_page_origins(origins);
        }
        None => println!("the list names no pages, so the wake relay admits no web app sessions"),
    }
    let text = phone_computer_list_to_toml(&list)?;
    if let Some(output) = arguments.output {
        let file = format!("# Written from {this_box}'s Mimux configuration.\n{text}");
        std::fs::write(&output, file).with_context(|| format!("writing {}", output.display()))?;
    }
    let names = list
        .computers()
        .iter()
        .map(|computer| computer.name.as_str())
        .collect::<Vec<_>>();
    if names.is_empty() {
        println!("the list holds no computers");
    } else {
        println!("computers on the list: {}", names.join(", "));
    }
    if arguments.qr {
        anyhow::ensure!(
            !names.is_empty(),
            "No computers to import. Check remote.wake and the addresses for its hosts."
        );
        let code = crate::cli::terminal_qr_code(&text)
            .context("The list does not fit in a QR code. Add computers manually in Mimux.")?;
        println!("Scan with Mimux on Android. Zoom out if the code wraps.\n\n{code}");
    }
    Ok(())
}

/// The phone's present list; one that cannot be read or parsed gives no kinds, which this says.
fn read_present_list(path: &Path) -> Option<PhoneComputerList> {
    let parsed = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))
        .and_then(|text| Ok(phone_computer_list_from_toml(&text)?));
    match parsed {
        Ok(list) => Some(list),
        Err(error) => {
            println!(
                "the phone's list is unusable, so each computer gets the desktop icon: {error:#}"
            );
            None
        }
    }
}

impl MachineAddresses {
    /// Reads the hosts' kept home addresses, Tailscale's status, and this box's networks; what
    /// cannot be read gives no addresses, which this says.
    async fn read(
        this_box: MachineName,
        hosts: &[RemoteHost],
        state_directory: &crate::paths::StateDirectory,
    ) -> Self {
        let home_addresses =
            RemoteHostHomeAddressFile::new(state_directory.remote_host_home_addresses())
                .read(hosts)
                .unwrap_or_else(|error| {
                    println!(
                        "the hosts' home addresses are unreadable, so the list looks for them \
                         on the tailnet alone: {:#}",
                        anyhow::Error::new(error)
                    );
                    HashMap::new()
                });
        let tailnet = match TailscaleTailnet::default().read().await {
            Ok(status) => Some(status),
            Err(error) => {
                println!(
                    "Tailscale's status is unreadable, so the list looks for the hosts at the \
                     names their ssh configuration connects to: {:#}",
                    anyhow::Error::new(error)
                );
                None
            }
        };
        let local_networks = LocalNetworkSource::System
            .read_local_networks()
            .unwrap_or_default();
        Self {
            this_box,
            home_addresses,
            tailnet,
            local_networks,
            ssh: SshRemoteHosts::default(),
        }
    }

    /// The pages whose sessions the phone's wake relay admits: the Tailscale HTTPS origin, at its
    /// `MagicDNS` name, of this box and of each of `hosts` whose ssh configuration connects to a
    /// machine on the tailnet; `None` when Tailscale names none of them.
    async fn page_origins(&self, hosts: &[RemoteHost]) -> Option<Vec<HttpsConnectionOrigin>> {
        let tailnet = self.tailnet.as_ref()?;
        let mut names = tailnet
            .this_box_dns_name()
            .map(str::to_owned)
            .into_iter()
            .collect::<Vec<_>>();
        for host in hosts {
            let Ok(hostname) = self.ssh.configured_hostname(host).await else {
                continue;
            };
            if let Some(name) = tailnet
                .peer_for(&hostname)
                .and_then(mimux_infra::tailnet_peers::TailnetPeer::dns_name)
            {
                names.push(name.to_owned());
            }
        }
        let mut origins: Vec<HttpsConnectionOrigin> = Vec::with_capacity(names.len());
        for name in names {
            if let Ok(origin) = HttpsConnectionOrigin::try_new(&format!("https://{name}"))
                && !origins.contains(&origin)
            {
                origins.push(origin);
            }
        }
        (!origins.is_empty()).then_some(origins)
    }

    /// Where the phone looks for `host`'s machine: for this box, its address on the network where
    /// `target` wakes it and its own Tailscale address; for another, the home address the server
    /// kept and the Tailscale address of the machine its ssh configuration connects to.
    async fn addresses(
        &self,
        host: &RemoteHost,
        target: &RemoteHostWakeTarget,
    ) -> Option<ProbeAddresses> {
        if host == self.this_box.as_remote_host() {
            return ProbeAddresses::for_configured_host(
                target
                    .route(&self.local_networks)
                    .ok()
                    .map(|route| route.local_address),
                self.tailnet
                    .as_ref()
                    .and_then(mimux_infra::tailnet_peers::TailnetStatus::this_box_address),
                None,
            );
        }
        let ssh_hostname = self.ssh.configured_hostname(host).await.ok();
        let tailnet_address: Option<IpAddr> = ssh_hostname
            .as_deref()
            .and_then(|hostname| self.tailnet.as_ref()?.peer_for(hostname)?.ping_address());
        ProbeAddresses::for_configured_host(
            self.home_addresses.get(host).copied(),
            tailnet_address,
            ssh_hostname.as_deref(),
        )
    }
}
