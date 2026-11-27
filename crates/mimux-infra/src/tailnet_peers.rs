//! What this box's Tailscale says about itself and the machines of its tailnet, read from
//! `tailscale status --json`, which needs no privileges.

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
/// The state tailscaled reports while this box is logged in and connected.
const BACKEND_STATE_RUNNING: &str = "Running";

/// Reads the tailnet's state through the `tailscale` executable on `PATH`.
#[derive(Clone, Debug)]
pub struct TailscaleStatusReader {
    executable: &'static str,
}

impl Default for TailscaleStatusReader {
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

impl TailscaleStatusReader {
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
}

/// Whether this box is on the tailnet, and each other machine Tailscale lists.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TailnetStatus {
    this_box_online: bool,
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
    lan_address: Option<Ipv4Addr>,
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
    cur_addr: Option<String>,
}

impl TailnetStatus {
    fn parse(stdout: &[u8]) -> Result<Self, TailnetStatusError> {
        let status: StatusJson =
            serde_json::from_slice(stdout).map_err(TailnetStatusError::Undecodable)?;
        let this_box_online = status.backend_state == BACKEND_STATE_RUNNING
            && status.this_box.is_some_and(|this_box| this_box.online);
        let peers = status
            .peer
            .unwrap_or_default()
            .into_values()
            .map(TailnetPeer::from_json)
            .collect();
        Ok(Self {
            this_box_online,
            peers,
        })
    }

    /// Whether this box is logged in and connected to the tailnet.
    #[must_use]
    pub const fn this_box_online(&self) -> bool {
        self.this_box_online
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
            lan_address: peer.cur_addr.as_deref().and_then(lan_address),
            host_name: peer.host_name,
            dns_name: peer.dns_name,
            online: peer.online,
        }
    }

    /// Whether the coordination server holds the machine as connected, and when it last saw it
    /// otherwise.
    #[must_use]
    pub const fn state(&self) -> RemoteHostTailnetPeer {
        if self.online {
            RemoteHostTailnetPeer::Online
        } else {
            RemoteHostTailnetPeer::Offline {
                last_seen: self.last_seen,
            }
        }
    }

    /// The machine's address on a private network this box reaches it through directly, as
    /// Tailscale's current path to it shows.
    #[must_use]
    pub const fn lan_address(&self) -> Option<Ipv4Addr> {
        self.lan_address
    }
}

/// Tailscale's time of last sight, which it reports as the zero time for a machine never seen.
fn parse_last_seen(text: &str) -> Option<RemoteHostTime> {
    let timestamp = text.parse::<jiff::Timestamp>().ok()?;
    (timestamp.as_second() > 0)
        .then(|| RemoteHostTime::from_unix_millis(timestamp.as_millisecond()))
}

fn lan_address(current_address: &str) -> Option<Ipv4Addr> {
    match current_address.parse::<SocketAddr>().ok()? {
        SocketAddr::V4(address) if address.ip().is_private() => Some(*address.ip()),
        SocketAddr::V4(_) | SocketAddr::V6(_) => None,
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
  "Self": {"HostName": "desk", "DNSName": "desk.example-tailnet.ts.net.", "Online": true},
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
    }
  }
}"#;

    #[test]
    fn peers_are_found_by_host_name_dns_name_or_address_in_any_case() {
        let status = TailnetStatus::parse(STATUS.as_bytes()).unwrap();
        assert!(status.this_box_online());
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
        assert_eq!(status.peer_for("192.168.1.9"), None);
        assert_eq!(status.peer_for("desk"), None, "this box is no peer");
        assert_eq!(status.peer_for("example-tailnet"), None);
    }

    #[test]
    fn a_peer_reads_as_offline_since_its_last_sight_with_a_private_direct_address_kept() {
        let status = TailnetStatus::parse(STATUS.as_bytes()).unwrap();
        let build = status.peer_for("build-box").unwrap();
        assert_eq!(
            build.state(),
            RemoteHostTailnetPeer::Offline {
                last_seen: Some(RemoteHostTime::from_unix_millis(1_767_323_045_500)),
            }
        );
        assert_eq!(build.lan_address(), None);
        let notebook = status.peer_for("notebook").unwrap();
        assert_eq!(notebook.state(), RemoteHostTailnetPeer::Online);
        assert_eq!(notebook.lan_address(), Some(Ipv4Addr::new(10, 20, 30, 40)));
        assert_eq!(
            status.peer_for("phone").unwrap().lan_address(),
            None,
            "a public address is no local network"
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

    #[tokio::test]
    async fn the_status_is_read_from_tailscale_and_its_failures_are_errors() {
        let (_directory, executable) = fixture_executable(
            "tailscale",
            &format!("[ \"$*\" = 'status --json' ] || exit 64\ncat <<'JSON'\n{STATUS}\nJSON"),
        );
        let status = TailscaleStatusReader::at(executable).read().await.unwrap();
        assert!(status.peer_for("notebook").is_some());

        let (_directory, executable) = fixture_executable(
            "tailscale",
            "echo 'failed to connect to local tailscaled' >&2; exit 1",
        );
        let failed = TailscaleStatusReader::at(executable)
            .read()
            .await
            .unwrap_err();
        assert!(
            matches!(&failed, TailnetStatusError::Failed { stderr, .. } if stderr.contains("tailscaled")),
            "{failed:?}"
        );
    }
}
