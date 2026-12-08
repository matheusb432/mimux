//! What this box's Tailscale says about itself and the machines of its tailnet, read from
//! `tailscale status --json`, and whether a machine answers on the tailnet, from `tailscale ping`;
//! neither needs privileges.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    process::Stdio,
    time::Duration,
};

use mimux_models::{RemoteHostTailnetPeer, RemoteHostTime};
use serde::Deserialize;

/// Bounds one status read; tailscaled answers it from memory.
const TAILSCALE_STATUS_DURATION_MAX: Duration = Duration::from_secs(3);
/// Leaves `tailscale ping` time to start and report after its own wait has passed.
const TAILSCALE_PING_EXIT_MARGIN: Duration = Duration::from_secs(2);
/// The state tailscaled reports while this box is logged in and connected.
const BACKEND_STATE_RUNNING: &str = "Running";
/// Starts the line `tailscale ping` prints for each reply.
const PING_REPLY_PREFIX: &str = "pong from ";
/// The line `tailscale ping` ends with when no ping came back.
const PING_NO_REPLY: &str = "no reply";
/// How the warnings in a status's `Health` begin when they tell nothing of whether this box's own
/// link to the tailnet works, of those tailscaled gives that are commonly present while it does:
/// available updates, Tailscale SSH access controls, and host configuration notes. Any other
/// warning may concern that link.
const LINK_UNRELATED_WARNING_PREFIXES: [&str; 5] = [
    "An update from version ",
    "A security update from version ",
    "Tailscale SSH enabled, but access controls don't allow anyone",
    "Stateful filtering is enabled and Docker was detected",
    "UDP GRO forwarding is suboptimally configured",
];

/// Reads the tailnet's state and pings its machines through the `tailscale` executable on `PATH`.
#[derive(Clone, Debug)]
pub struct TailscaleTailnet {
    executable: &'static str,
}

impl Default for TailscaleTailnet {
    fn default() -> Self {
        Self {
            executable: "tailscale",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TailnetStatusError {
    #[error("running tailscale failed")]
    Spawn(#[source] std::io::Error),
    #[error("tailscale status did not finish within {TAILSCALE_STATUS_DURATION_MAX:?}")]
    TimedOut,
    #[error("tailscale status failed ({status}): {stderr}")]
    Failed {
        status: std::process::ExitStatus,
        stderr: String,
    },
    #[error("tailscale status printed what this Mimux cannot read")]
    Undecodable(#[source] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum TailnetPingError {
    #[error("running tailscale failed")]
    Spawn(#[source] std::io::Error),
    #[error("tailscale ping did not finish within {0:?}")]
    TimedOut(Duration),
    /// It neither got a reply nor said none came, as when tailscaled does not run.
    #[error("tailscale ping failed ({status}): {output}")]
    Failed {
        status: std::process::ExitStatus,
        output: String,
    },
}

impl TailscaleTailnet {
    #[cfg(test)]
    const fn at(executable: &'static str) -> Self {
        Self { executable }
    }

    /// Reads whether this box is on the tailnet and what Tailscale knows of each other machine.
    ///
    /// # Errors
    ///
    /// Returns an error when `tailscale` is missing, fails, outlasts its bound, or prints a status
    /// this Mimux cannot read.
    pub async fn read(&self) -> Result<TailnetStatus, TailnetStatusError> {
        let output = tokio::time::timeout(
            TAILSCALE_STATUS_DURATION_MAX,
            tokio::process::Command::new(self.executable)
                .args(["status", "--json"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| TailnetStatusError::TimedOut)?
        .map_err(TailnetStatusError::Spawn)?;
        if !output.status.success() {
            return Err(TailnetStatusError::Failed {
                status: output.status,
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        TailnetStatus::parse(&output.stdout)
    }

    /// Sends one ping over the tailnet to the machine at its Tailscale `address` and waits up to
    /// `wait` for its reply, through the relay or directly.
    ///
    /// # Errors
    ///
    /// Returns an error when `tailscale` is missing, outlasts `wait` by more than a margin, or
    /// fails without saying whether a reply came.
    pub async fn ping(
        &self,
        address: IpAddr,
        wait: Duration,
    ) -> Result<TailnetPingReply, TailnetPingError> {
        let duration_max = wait + TAILSCALE_PING_EXIT_MARGIN;
        let output = tokio::time::timeout(
            duration_max,
            tokio::process::Command::new(self.executable)
                .args([
                    "ping".to_owned(),
                    "--c".to_owned(),
                    "1".to_owned(),
                    "--until-direct=false".to_owned(),
                    "--timeout".to_owned(),
                    format!("{}ms", wait.as_millis()),
                    address.to_string(),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| TailnetPingError::TimedOut(duration_max))?
        .map_err(TailnetPingError::Spawn)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        parse_ping(&stdout, &stderr).ok_or_else(|| TailnetPingError::Failed {
            status: output.status,
            output: format!("{}\n{}", stdout.trim(), stderr.trim())
                .trim()
                .to_owned(),
        })
    }
}

/// Whether a ping got a reply, as `tailscale ping` said.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TailnetPingReply {
    Answered,
    /// Nothing came back within the ping's wait, which may be this box's own network's fault.
    NoReply,
}

/// Reads what `tailscale ping` printed: a reply line, whatever followed it, or its word that none
/// came; `None` when it said neither.
fn parse_ping(stdout: &str, stderr: &str) -> Option<TailnetPingReply> {
    let mut lines = stdout.lines().chain(stderr.lines()).map(str::trim);
    let mut no_reply = false;
    for line in &mut lines {
        if line.starts_with(PING_REPLY_PREFIX) {
            return Some(TailnetPingReply::Answered);
        }
        no_reply |= line == PING_NO_REPLY;
    }
    no_reply.then_some(TailnetPingReply::NoReply)
}

/// Whether this box is on the tailnet and its link there works, and each other machine Tailscale
/// lists.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TailnetStatus {
    this_box_online: bool,
    /// Whether no warning in the status may concern this box's own link to the tailnet.
    this_box_link_unwarned: bool,
    /// This box's own Tailscale address: its first IPv4 one, else its first.
    this_box_address: Option<IpAddr>,
    /// This box's `MagicDNS` name, without its final dot.
    this_box_dns_name: Option<String>,
    peers: Vec<TailnetPeer>,
}

/// One machine of the tailnet as this box's Tailscale knows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TailnetPeer {
    host_name: String,
    dns_name: String,
    addresses: Vec<IpAddr>,
    online: bool,
    last_seen: Option<RemoteHostTime>,
    last_handshake: Option<RemoteHostTime>,
    path: TailnetPeerPath,
}

/// How this box's Tailscale reaches a machine now, as far as it tells which network the machine is
/// on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TailnetPeerPath {
    /// Directly at the machine's address on a private IPv4 network this box reaches it on.
    PrivateIpv4(Ipv4Addr),
    /// Directly at a public IPv4 address, across the internet.
    PublicIpv4,
    /// Through a relay, such as in the seconds before Tailscale lists a machine that went to sleep
    /// offline, or directly at an IPv6 address, which a machine on this box's network may have
    /// too; neither tells which network the machine is on.
    Undetermined,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StatusJson {
    #[serde(default)]
    backend_state: String,
    #[serde(rename = "Self")]
    this_box: Option<PeerJson>,
    #[serde(default)]
    peer: Option<HashMap<String, PeerJson>>,
    #[serde(default)]
    health: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PeerJson {
    #[serde(default)]
    host_name: String,
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Option<Vec<String>>,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    last_seen: Option<String>,
    #[serde(default)]
    last_handshake: Option<String>,
    #[serde(default)]
    cur_addr: Option<String>,
}

impl TailnetStatus {
    fn parse(stdout: &[u8]) -> Result<Self, TailnetStatusError> {
        let status: StatusJson =
            serde_json::from_slice(stdout).map_err(TailnetStatusError::Undecodable)?;
        let this_box_online = status.backend_state == BACKEND_STATE_RUNNING
            && status
                .this_box
                .as_ref()
                .is_some_and(|this_box| this_box.online);
        let this_box = status.this_box.map(TailnetPeer::from_json);
        let this_box_address = this_box.as_ref().and_then(TailnetPeer::ping_address);
        let this_box_dns_name = this_box
            .as_ref()
            .and_then(TailnetPeer::dns_name)
            .map(str::to_owned);
        let this_box_link_unwarned = status
            .health
            .unwrap_or_default()
            .iter()
            .all(|warning| warning_spares_link(warning));
        let peers = status
            .peer
            .unwrap_or_default()
            .into_values()
            .map(TailnetPeer::from_json)
            .collect();
        Ok(Self {
            this_box_online,
            this_box_link_unwarned,
            this_box_address,
            this_box_dns_name,
            peers,
        })
    }

    /// Whether this box is logged in and connected to the tailnet.
    #[must_use]
    pub const fn this_box_online(&self) -> bool {
        self.this_box_online
    }

    /// Whether this box is on the tailnet and Tailscale warns of nothing that may concern its own
    /// link there, such as the network being down or contact lost with the coordination server or
    /// the relays, so a machine that does not answer a ping is the one that is silent.
    #[must_use]
    pub const fn this_box_link_works(&self) -> bool {
        self.this_box_online && self.this_box_link_unwarned
    }

    /// This box's own Tailscale address: its first IPv4 one, else its first.
    #[must_use]
    pub const fn this_box_address(&self) -> Option<IpAddr> {
        self.this_box_address
    }

    /// This box's `MagicDNS` name, such as `desk.example-tailnet.ts.net`.
    #[must_use]
    pub fn this_box_dns_name(&self) -> Option<&str> {
        self.this_box_dns_name.as_deref()
    }

    /// The machine an `ssh` alias reaches when its configuration resolves it to `hostname`: the one
    /// of that host name, `MagicDNS` name, or Tailscale address, in any letter case.
    #[must_use]
    pub fn peer_for(&self, hostname: &str) -> Option<&TailnetPeer> {
        let hostname = hostname.trim_end_matches('.');
        let address = hostname.parse::<IpAddr>().ok();
        self.peers.iter().find(|peer| {
            let dns_name = peer.dns_name.trim_end_matches('.');
            peer.host_name.eq_ignore_ascii_case(hostname)
                || dns_name.eq_ignore_ascii_case(hostname)
                || dns_name
                    .split('.')
                    .next()
                    .is_some_and(|label| !label.is_empty() && label.eq_ignore_ascii_case(hostname))
                || address.is_some_and(|address| peer.addresses.contains(&address))
        })
    }
}

impl TailnetPeer {
    fn from_json(peer: PeerJson) -> Self {
        Self {
            addresses: peer
                .tailscale_ips
                .unwrap_or_default()
                .iter()
                .filter_map(|address| address.parse().ok())
                .collect(),
            last_seen: peer.last_seen.as_deref().and_then(parse_last_seen),
            last_handshake: peer.last_handshake.as_deref().and_then(parse_last_seen),
            path: peer
                .cur_addr
                .as_deref()
                .map_or(TailnetPeerPath::Undetermined, path_through),
            host_name: peer.host_name,
            dns_name: peer.dns_name,
            online: peer.online,
        }
    }

    /// Whether the coordination server holds the machine as connected, and when Tailscale last
    /// saw it: for an offline machine, the coordination server's last sight, and for an online
    /// one, this box's last `WireGuard` handshake with it, since its last sight is left from an
    /// earlier time it went offline.
    #[must_use]
    pub const fn state(&self) -> RemoteHostTailnetPeer {
        if self.online {
            RemoteHostTailnetPeer::Online {
                last_handshake: self.last_handshake,
            }
        } else {
            RemoteHostTailnetPeer::Offline {
                last_seen: self.last_seen,
            }
        }
    }

    #[must_use]
    pub const fn path(&self) -> TailnetPeerPath {
        self.path
    }

    /// The machine's `MagicDNS` name without its final dot, unless Tailscale gives none.
    #[must_use]
    pub fn dns_name(&self) -> Option<&str> {
        let name = self.dns_name.trim_end_matches('.');
        (!name.is_empty()).then_some(name)
    }

    /// The machine's Tailscale address to ping: its first IPv4 one, else its first.
    #[must_use]
    pub fn ping_address(&self) -> Option<IpAddr> {
        self.addresses
            .iter()
            .find(|address| address.is_ipv4())
            .or_else(|| self.addresses.first())
            .copied()
    }
}

/// A time of Tailscale's, which it reports as the zero time for a machine never seen.
fn parse_last_seen(text: &str) -> Option<RemoteHostTime> {
    let timestamp = text.parse::<jiff::Timestamp>().ok()?;
    (timestamp.as_second() > 0)
        .then(|| RemoteHostTime::from_unix_millis(timestamp.as_millisecond()))
}

fn warning_spares_link(warning: &str) -> bool {
    LINK_UNRELATED_WARNING_PREFIXES
        .iter()
        .any(|prefix| warning.starts_with(prefix))
}

/// The path Tailscale's current address for a machine shows, which is empty while it relays.
fn path_through(current_address: &str) -> TailnetPeerPath {
    match current_address.parse::<SocketAddr>() {
        Ok(SocketAddr::V4(address)) if address.ip().is_private() => {
            TailnetPeerPath::PrivateIpv4(*address.ip())
        }
        Ok(SocketAddr::V4(_)) => TailnetPeerPath::PublicIpv4,
        Ok(SocketAddr::V6(_)) | Err(_) => TailnetPeerPath::Undetermined,
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    const STATUS: &str = r#"{
  "Version": "1.0.0",
  "BackendState": "Running",
  "Self": {"HostName": "desk", "DNSName": "desk.example-tailnet.ts.net.", "TailscaleIPs": ["fd7a:115c:a1e0::5", "100.64.0.5"], "Online": true},
  "Peer": {
    "nodekey:aa": {
      "HostName": "Build-Box",
      "DNSName": "build-box.example-tailnet.ts.net.",
      "TailscaleIPs": ["100.64.0.7", "fd7a:115c:a1e0::7"],
      "Online": false,
      "LastSeen": "2026-01-02T03:04:05.5Z",
      "CurAddr": "",
      "Unknown": {"nested": true}
    },
    "nodekey:bb": {
      "HostName": "notebook",
      "DNSName": "laptop.example-tailnet.ts.net.",
      "TailscaleIPs": ["100.64.0.8"],
      "Online": true,
      "LastSeen": "0001-01-01T00:00:00Z",
      "CurAddr": "10.20.30.40:41641"
    },
    "nodekey:cc": {
      "HostName": "phone",
      "DNSName": "phone.example-tailnet.ts.net.",
      "TailscaleIPs": null,
      "Online": true,
      "CurAddr": "203.0.113.9:41641"
    },
    "nodekey:dd": {
      "HostName": "tablet",
      "DNSName": "tablet.example-tailnet.ts.net.",
      "TailscaleIPs": ["100.64.0.9"],
      "Online": true,
      "CurAddr": "[2001:db8::9]:41641"
    }
  }
}"#;

    #[test]
    fn peers_are_found_by_host_name_dns_name_or_address_in_any_case() {
        let status = TailnetStatus::parse(STATUS.as_bytes()).unwrap();
        assert!(status.this_box_online());
        assert_eq!(
            status.this_box_address(),
            Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 5)))
        );
        for hostname in [
            "build-box",
            "BUILD-BOX",
            "build-box.example-tailnet.ts.net",
            "build-box.example-tailnet.ts.net.",
            "100.64.0.7",
            "fd7a:115c:a1e0::7",
        ] {
            assert_eq!(
                status.peer_for(hostname).unwrap().host_name,
                "Build-Box",
                "{hostname}"
            );
        }
        assert_eq!(status.peer_for("laptop").unwrap().host_name, "notebook");
        assert_eq!(
            status.this_box_dns_name(),
            Some("desk.example-tailnet.ts.net")
        );
        assert_eq!(
            status.peer_for("laptop").unwrap().dns_name(),
            Some("laptop.example-tailnet.ts.net")
        );
        assert_eq!(status.peer_for("192.168.1.9"), None);
        assert_eq!(status.peer_for("desk"), None, "this box is no peer");
        assert_eq!(status.peer_for("example-tailnet"), None);
    }

    #[test]
    fn a_peer_reads_as_offline_since_its_last_sight_and_its_path_by_the_network_it_crosses() {
        let status = TailnetStatus::parse(STATUS.as_bytes()).unwrap();
        let build = status.peer_for("build-box").unwrap();
        assert_eq!(
            build.state(),
            RemoteHostTailnetPeer::Offline {
                last_seen: Some(RemoteHostTime::from_unix_millis(1_767_323_045_500)),
            }
        );
        assert_eq!(
            build.path(),
            TailnetPeerPath::Undetermined,
            "a machine reached through a relay, or not at all, may be on any network"
        );
        let notebook = status.peer_for("notebook").unwrap();
        assert_eq!(
            notebook.state(),
            RemoteHostTailnetPeer::Online {
                last_handshake: None
            }
        );
        assert_eq!(
            notebook.path(),
            TailnetPeerPath::PrivateIpv4(Ipv4Addr::new(10, 20, 30, 40))
        );
        assert_eq!(
            status.peer_for("phone").unwrap().path(),
            TailnetPeerPath::PublicIpv4,
            "a public address is no local network"
        );
        assert_eq!(
            status.peer_for("tablet").unwrap().path(),
            TailnetPeerPath::Undetermined,
            "an IPv6 address may be on this box's network or another"
        );
        let never_seen = TailnetStatus::parse(
            br#"{"BackendState": "Running", "Peer": {"k": {"HostName": "x", "LastSeen": "0001-01-01T00:00:00Z"}}}"#,
        )
        .unwrap();
        assert_eq!(
            never_seen.peer_for("x").unwrap().state(),
            RemoteHostTailnetPeer::Offline { last_seen: None }
        );
    }

    #[test]
    fn this_boxs_own_link_works_only_while_online_without_a_warning_that_may_concern_it() {
        let link_works = |health: &str| {
            TailnetStatus::parse(
                format!(
                    r#"{{"BackendState": "Running", "Self": {{"Online": true}}, "Health": {health}}}"#
                )
                .as_bytes(),
            )
            .unwrap()
            .this_box_link_works()
        };
        assert!(link_works("[]"));
        assert!(link_works("null"));
        for unrelated in [
            "An update from version 1.104.2 to 1.106.0 is available.",
            "A security update from version 1.104.2 to 1.104.4 is available. Run `tailscale update` or `tailscale set --auto-update` to update now.",
            "Tailscale SSH enabled, but access controls don't allow anyone to access this device. Update your tailnet's ACLs to allow access.",
            "Stateful filtering is enabled and Docker was detected; this may prevent Docker containers on this host from resolving DNS and connecting to Tailscale nodes. See https://tailscale.com/s/stateful-docker",
            "UDP GRO forwarding is suboptimally configured on enp3s0, UDP forwarding throughput capability will increase with a configuration change.",
        ] {
            assert!(
                link_works(&serde_json::to_string(&[unrelated]).unwrap()),
                "{unrelated}"
            );
        }
        for concerning in [
            "Tailscale cannot connect because the network is down. Check your Internet connection.",
            "Unable to connect to the Tailscale coordination server to synchronize the state of your tailnet. Peer reachability might degrade over time.",
            "Tailscale could not connect to any relay server. Check your Internet connection.",
            "Tailscale hasn't heard from the home relay server (region ID '11') in 2m0s. The server might be temporarily unavailable, or your Internet connection might be down.",
            "Tailscale hasn't received a network map from the coordination server in 5m0s.",
            "A warning this Mimux does not know",
        ] {
            let health = serde_json::to_string(&[
                "An update from version 1.104.2 to 1.106.0 is available.",
                concerning,
            ])
            .unwrap();
            assert!(!link_works(&health), "{concerning}");
        }
        let offline = TailnetStatus::parse(
            br#"{"BackendState": "Running", "Self": {"Online": false}, "Health": []}"#,
        )
        .unwrap();
        assert!(!offline.this_box_link_works());
    }

    #[test]
    fn this_box_is_off_the_tailnet_unless_it_runs_and_is_online() {
        for status in [
            r#"{"BackendState": "Stopped", "Self": {"Online": true}}"#,
            r#"{"BackendState": "NeedsLogin", "Self": {"Online": false}, "Peer": null}"#,
            r#"{"BackendState": "Running", "Self": {"Online": false}}"#,
            r#"{"BackendState": "Running"}"#,
        ] {
            let status = TailnetStatus::parse(status.as_bytes()).unwrap();
            assert!(!status.this_box_online(), "{status:?}");
        }
        assert!(matches!(
            TailnetStatus::parse(b"not json"),
            Err(TailnetStatusError::Undecodable(_))
        ));
    }

    #[test]
    fn an_online_machine_is_dated_by_its_handshake_and_an_offline_one_by_its_last_sight() {
        // An online machine's non-zero `LastSeen` is left from an earlier time it went offline.
        let status = TailnetStatus::parse(
            br#"{"BackendState": "Running", "Peer": {
  "k1": {"HostName": "stale", "TailscaleIPs": ["fd7a:115c:a1e0::5", "100.64.0.5"], "Online": true,
    "LastSeen": "2026-01-02T03:00:00Z", "LastHandshake": "2026-01-02T05:30:00-03:00"},
  "k2": {"HostName": "idle", "Online": true, "LastSeen": "2026-01-02T03:00:00Z",
    "LastHandshake": "0001-01-01T00:00:00Z"},
  "k3": {"HostName": "gone", "Online": false, "LastSeen": "2026-01-02T07:00:00Z",
    "LastHandshake": "2026-01-02T08:00:00Z"}}}"#,
        )
        .unwrap();
        let at = |text: &str| {
            Some(RemoteHostTime::from_unix_millis(
                text.parse::<jiff::Timestamp>().unwrap().as_millisecond(),
            ))
        };
        let stale = status.peer_for("stale").unwrap();
        assert_eq!(
            stale.state(),
            RemoteHostTailnetPeer::Online {
                last_handshake: at("2026-01-02T08:30:00Z")
            }
        );
        assert_eq!(
            stale.ping_address(),
            Some("100.64.0.5".parse().unwrap()),
            "an IPv4 address is pinged first"
        );
        assert_eq!(
            status.peer_for("idle").unwrap().state(),
            RemoteHostTailnetPeer::Online {
                last_handshake: None
            },
            "an online machine without a handshake has no time"
        );
        assert_eq!(
            status.peer_for("gone").unwrap().state(),
            RemoteHostTailnetPeer::Offline {
                last_seen: at("2026-01-02T07:00:00Z")
            }
        );
        assert_eq!(status.peer_for("idle").unwrap().ping_address(), None);
    }

    #[tokio::test]
    async fn a_ping_reads_a_reply_or_its_absence_and_anything_else_is_an_error() {
        let address: IpAddr = "100.64.0.8".parse().unwrap();
        let wait = Duration::from_millis(1_500);
        let ping = |script: &str| {
            fixture_executable(
                "tailscale",
                &format!(
                    "[ \"$*\" = 'ping --c 1 --until-direct=false --timeout 1500ms 100.64.0.8' ] || exit 64\n{script}"
                ),
            )
        };
        let (_directory, executable) =
            ping("echo 'pong from notebook (100.64.0.8) via DERP(sao) in 52ms'");
        assert_eq!(
            TailscaleTailnet::at(executable)
                .ping(address, wait)
                .await
                .unwrap(),
            TailnetPingReply::Answered
        );
        let (_directory, executable) = ping(
            "echo 'pong from notebook (100.64.0.8) via DERP(sao) in 52ms'\necho 'direct connection not established' >&2; exit 1",
        );
        assert_eq!(
            TailscaleTailnet::at(executable)
                .ping(address, wait)
                .await
                .unwrap(),
            TailnetPingReply::Answered,
            "a reply through the relay is a reply"
        );
        let (_directory, executable) =
            ping("echo 'ping \"100.64.0.8\" timed out'\necho 'no reply' >&2; exit 1");
        assert_eq!(
            TailscaleTailnet::at(executable)
                .ping(address, wait)
                .await
                .unwrap(),
            TailnetPingReply::NoReply
        );
        let (_directory, executable) = ping(
            "echo 'failed to connect to local tailscaled; it doesn’t appear to be running' >&2; exit 1",
        );
        let failed = TailscaleTailnet::at(executable)
            .ping(address, wait)
            .await
            .unwrap_err();
        assert!(
            matches!(&failed, TailnetPingError::Failed { output, .. } if output.contains("tailscaled")),
            "{failed:?}"
        );
        let (_directory, executable) = fixture_executable("tailscale", "exec sleep 30");
        let started = std::time::Instant::now();
        let hung = TailscaleTailnet::at(executable)
            .ping(address, Duration::from_millis(100))
            .await
            .unwrap_err();
        assert!(matches!(hung, TailnetPingError::TimedOut(_)), "{hung:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn the_status_is_read_from_tailscale_and_its_failures_are_errors() {
        let (_directory, executable) = fixture_executable(
            "tailscale",
            &format!("[ \"$*\" = 'status --json' ] || exit 64\ncat <<'JSON'\n{STATUS}\nJSON"),
        );
        let status = TailscaleTailnet::at(executable).read().await.unwrap();
        assert!(status.peer_for("notebook").is_some());

        let (_directory, executable) = fixture_executable(
            "tailscale",
            "echo 'failed to connect to local tailscaled' >&2; exit 1",
        );
        let failed = TailscaleTailnet::at(executable).read().await.unwrap_err();
        assert!(
            matches!(&failed, TailnetStatusError::Failed { stderr, .. } if stderr.contains("tailscaled")),
            "{failed:?}"
        );
    }
}
