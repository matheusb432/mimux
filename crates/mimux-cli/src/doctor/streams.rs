//! What phones need to reach the server: its WebTransport UDP port, which Tailscale Serve does
//! not proxy, and Tailscale's HTTPS and `MagicDNS`, which carry the app and its requests.

use std::net::IpAddr;

use mimux_models::connections::{
    ConfiguredServerPort, TailscaleUnavailable, TailscaleUnavailableReason,
};

use super::report::{Check, CheckId};
use crate::{
    error::Error,
    server::{ServerState, UdpSocketSnapshot},
    tailscale::TailscaleState,
};

const TAILSCALE_DNS_SETTINGS: &str = "https://login.tailscale.com/admin/dns";

/// Whether the server listens for terminal streams on its UDP port where phones reach it:
/// loopback, and its Tailscale addresses while Serve maps it.
pub(super) fn webtransport_check(
    port: ConfiguredServerPort,
    server: Result<&ServerState, &Error>,
    sockets: Result<&[UdpSocketSnapshot], &Error>,
    tailscale: Result<&TailscaleState, &Error>,
) -> Check {
    let sockets = match sockets {
        Ok(sockets) => sockets,
        Err(error) => {
            return Check::skip(
                CheckId::WebtransportUdp,
                format!("UDP sockets cannot be listed here: {error}"),
            );
        }
    };
    let server_pid = match server {
        Ok(ServerState::Healthy { pid, .. }) => *pid,
        Ok(ServerState::Unhealthy { pid, .. }) => {
            return held_elsewhere(port, sockets, *pid).unwrap_or_else(|| {
                Check::skip(
                    CheckId::WebtransportUdp,
                    "Waits on the Server check, since the server is not healthy.",
                )
            });
        }
        Ok(ServerState::Stopped { .. } | ServerState::Unavailable { .. }) | Err(_) => {
            return held_elsewhere(port, sockets, None).unwrap_or_else(|| {
                Check::skip(
                    CheckId::WebtransportUdp,
                    format!(
                        "UDP port {port} is free; start Mimux with `mimux up` to check that it \
                         listens there."
                    ),
                )
            });
        }
    };
    let bound: Vec<IpAddr> = sockets
        .iter()
        .filter(|socket| socket.holders.contains(&server_pid))
        .map(|socket| socket.address)
        .collect();
    if bound.is_empty() {
        let holders = holder_list(sockets, Some(server_pid));
        return Check::fail(
            CheckId::WebtransportUdp,
            format!(
                "mimux-server holds no socket on UDP port {port}, so browsers cannot open \
                 terminals{}.",
                holders.map_or_else(String::new, |holders| format!("; {holders} holds it"))
            ),
            format!(
                "Free UDP port {port}, or move Mimux to a free port with \
                 `mimux --port PORT setup`, then restart it with `mimux down` and `mimux up`."
            ),
        );
    }
    let everywhere = bound.iter().any(IpAddr::is_unspecified);
    let unbound: Vec<String> = match tailscale {
        Ok(TailscaleState::Enabled { addresses, .. }) if !everywhere => addresses
            .iter()
            .filter(|address| !bound.contains(address))
            .map(ToString::to_string)
            .collect(),
        _ => Vec::new(),
    };
    if !unbound.is_empty() {
        return Check::fail(
            CheckId::WebtransportUdp,
            format!(
                "Tailscale Serve maps Mimux, but mimux-server does not listen on UDP port {port} \
                 at this machine's Tailscale {} {}, so phones on the tailnet cannot open \
                 terminals.",
                if unbound.len() == 1 {
                    "address"
                } else {
                    "addresses"
                },
                unbound.join(", ")
            ),
            "Restart Mimux with `mimux down` and `mimux up`; when it still does not listen \
             there, its log says why binding failed.",
        );
    }
    let addresses: Vec<String> = bound.iter().map(ToString::to_string).collect();
    Check::pass(
        CheckId::WebtransportUdp,
        format!(
            "mimux-server listens for terminal streams on UDP port {port} at {}. Tailscale Serve \
             carries only HTTPS, so phones reach this port directly, through the firewall.",
            addresses.join(", ")
        ),
    )
}

/// A failure when a process other than `server_pid` holds the UDP port the server needs.
fn held_elsewhere(
    port: ConfiguredServerPort,
    sockets: &[UdpSocketSnapshot],
    server_pid: Option<i32>,
) -> Option<Check> {
    let holders = holder_list(sockets, server_pid)?;
    Some(Check::fail(
        CheckId::WebtransportUdp,
        format!(
            "{holders} holds UDP port {port}, where mimux-server listens for terminal streams."
        ),
        format!("Stop {holders}, or move Mimux to a free port with `mimux --port PORT setup`."),
    ))
}

/// The processes other than `server_pid` that hold the port, or "a process this user cannot
/// inspect" for a socket whose holders are unknown; none when no other process holds it.
fn holder_list(sockets: &[UdpSocketSnapshot], server_pid: Option<i32>) -> Option<String> {
    let mut pids: Vec<i32> = Vec::new();
    let mut unknown = false;
    for socket in sockets {
        if socket.holders.is_empty() {
            unknown = true;
        }
        for &pid in &socket.holders {
            if Some(pid) != server_pid && !pids.contains(&pid) {
                pids.push(pid);
            }
        }
    }
    pids.sort_unstable();
    let mut holders: Vec<String> = pids.iter().map(|pid| format!("process {pid}")).collect();
    if unknown {
        holders.push("a process this user cannot inspect".to_owned());
    }
    (!holders.is_empty()).then(|| holders.join(" and "))
}

/// Tailscale's `MagicDNS` and HTTPS certificates, which `mimux tailscale enable` needs, and the
/// Serve mapping; Tailscale stays optional, so its absence skips the check.
pub(super) fn tailscale_check(state: Result<&TailscaleState, &Error>) -> Check {
    match state {
        Ok(TailscaleState::Enabled { url, .. }) => Check::pass(
            CheckId::Tailscale,
            format!(
                "Tailscale Serve maps {url} to Mimux, with MagicDNS and HTTPS certificates on."
            ),
        ),
        Ok(TailscaleState::Disabled { .. }) => Check::pass(
            CheckId::Tailscale,
            "MagicDNS and HTTPS certificates are on; `mimux tailscale enable` serves Mimux on \
             the tailnet.",
        ),
        Ok(TailscaleState::Conflict { reason, .. }) => Check::fail(
            CheckId::Tailscale,
            format!("Tailscale Serve holds HTTPS port 443 for something else: {reason}"),
            "Remove the port 443 handlers that are not Mimux's, as `tailscale serve status` \
             lists them, then run `mimux tailscale enable`.",
        ),
        Ok(TailscaleState::Unavailable { reason, .. }) => Check::fail(
            CheckId::Tailscale,
            reason.clone(),
            "Run `tailscale status` to see why Tailscale did not answer.",
        ),
        Err(Error::TailscaleUnavailable(unavailable)) => unavailable_check(unavailable),
        Err(error) => Check::fail(
            CheckId::Tailscale,
            error.to_string(),
            "Run `tailscale status` to see why Tailscale did not answer.",
        ),
    }
}

fn unavailable_check(unavailable: &TailscaleUnavailable) -> Check {
    let fix = match unavailable.reason {
        TailscaleUnavailableReason::NotInstalled => {
            return Check::skip(
                CheckId::Tailscale,
                "Tailscale is not installed, so phones can reach Mimux only through LAN access.",
            );
        }
        TailscaleUnavailableReason::NotConnected => {
            "Connect this machine to the tailnet with `tailscale up`.".to_owned()
        }
        TailscaleUnavailableReason::DnsUnavailable => {
            format!("Turn on MagicDNS in the tailnet's DNS settings, {TAILSCALE_DNS_SETTINGS}.")
        }
        TailscaleUnavailableReason::HttpsUnavailable => format!(
            "Turn on HTTPS certificates in the tailnet's DNS settings, {TAILSCALE_DNS_SETTINGS}."
        ),
        TailscaleUnavailableReason::VersionUnsupported => format!(
            "Update Tailscale to {}.{} or newer.",
            crate::tailscale::MINIMUM_MAJOR_VERSION,
            crate::tailscale::MINIMUM_MINOR_VERSION
        ),
        TailscaleUnavailableReason::NodeMissing
        | TailscaleUnavailableReason::CommandFailed
        | TailscaleUnavailableReason::CommandTimedOut
        | TailscaleUnavailableReason::CliIncompatible => {
            "Run `tailscale status` to see why Tailscale did not answer.".to_owned()
        }
    };
    Check::fail(CheckId::Tailscale, unavailable.message.clone(), fix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::report::CheckStatus;

    const LOOPBACK: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    const TAILNET: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(100, 64, 0, 5));

    fn port() -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(7681).unwrap()
    }

    fn healthy(pid: i32) -> ServerState {
        ServerState::Healthy {
            port: 7681,
            pid,
            listeners: vec!["127.0.0.1".to_owned()],
        }
    }

    fn socket(address: IpAddr, holders: &[i32]) -> UdpSocketSnapshot {
        UdpSocketSnapshot {
            address,
            holders: holders.to_vec(),
        }
    }

    fn enabled(addresses: Vec<IpAddr>) -> TailscaleState {
        TailscaleState::Enabled {
            port: 7681,
            url: "https://box.example.ts.net".to_owned(),
            target: "http://127.0.0.1:7681".to_owned(),
            addresses,
        }
    }

    fn unavailable(reason: TailscaleUnavailableReason) -> Error {
        Error::TailscaleUnavailable(TailscaleUnavailable {
            reason,
            message: "Tailscale said no".to_owned(),
        })
    }

    #[test]
    fn a_healthy_server_bound_at_loopback_and_its_tailscale_addresses_passes() {
        let sockets = [socket(LOOPBACK, &[42]), socket(TAILNET, &[42])];

        let check = webtransport_check(
            port(),
            Ok(&healthy(42)),
            Ok(&sockets),
            Ok(&enabled(vec![TAILNET])),
        );

        assert_eq!(check.status(), CheckStatus::Pass, "{check:?}");
        let disabled = TailscaleState::Disabled { port: 7681 };
        assert_eq!(
            webtransport_check(port(), Ok(&healthy(42)), Ok(&sockets[..1]), Ok(&disabled)).status(),
            CheckStatus::Pass
        );
    }

    #[test]
    fn a_server_not_listening_at_its_tailscale_address_while_serve_maps_it_fails() {
        let check = webtransport_check(
            port(),
            Ok(&healthy(42)),
            Ok(&[socket(LOOPBACK, &[42])]),
            Ok(&enabled(vec![TAILNET])),
        );

        assert_eq!(check.status(), CheckStatus::Fail);
        assert!(check.detail().contains("100.64.0.5"), "{check:?}");
        let everywhere = [socket(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), &[42])];
        assert_eq!(
            webtransport_check(
                port(),
                Ok(&healthy(42)),
                Ok(&everywhere),
                Ok(&enabled(vec![TAILNET]))
            )
            .status(),
            CheckStatus::Pass
        );
    }

    #[test]
    fn a_healthy_server_without_the_udp_port_fails_naming_who_holds_it() {
        let not_installed = unavailable(TailscaleUnavailableReason::NotInstalled);

        let check = webtransport_check(
            port(),
            Ok(&healthy(42)),
            Ok(&[socket(LOOPBACK, &[7])]),
            Err(&not_installed),
        );

        assert_eq!(check.status(), CheckStatus::Fail);
        assert!(check.detail().contains("process 7 holds it"), "{check:?}");
    }

    #[test]
    fn a_stopped_server_fails_only_while_another_process_holds_its_udp_port() {
        let stopped = ServerState::Stopped { port: 7681 };
        let not_installed = unavailable(TailscaleUnavailableReason::NotInstalled);
        let tailscale: Result<&TailscaleState, &Error> = Err(&not_installed);

        let held = webtransport_check(
            port(),
            Ok(&stopped),
            Ok(&[socket(LOOPBACK, &[])]),
            tailscale,
        );
        assert_eq!(held.status(), CheckStatus::Fail);
        assert!(
            held.detail()
                .starts_with("a process this user cannot inspect holds")
        );
        assert_eq!(
            webtransport_check(port(), Ok(&stopped), Ok(&[]), tailscale).status(),
            CheckStatus::Skip
        );
    }

    #[test]
    fn tailscale_prerequisites_fail_with_their_own_fix_and_its_absence_skips() {
        for (reason, fix) in [
            (TailscaleUnavailableReason::NotConnected, "tailscale up"),
            (TailscaleUnavailableReason::DnsUnavailable, "MagicDNS"),
            (
                TailscaleUnavailableReason::HttpsUnavailable,
                "HTTPS certificates",
            ),
            (TailscaleUnavailableReason::VersionUnsupported, "1.52"),
            (
                TailscaleUnavailableReason::CommandTimedOut,
                "tailscale status",
            ),
        ] {
            let check = tailscale_check(Err(&unavailable(reason)));
            assert_eq!(check.status(), CheckStatus::Fail, "{reason:?}");
            assert!(check.fix().unwrap().contains(fix), "{check:?}");
        }
        assert_eq!(
            tailscale_check(Err(&unavailable(TailscaleUnavailableReason::NotInstalled))).status(),
            CheckStatus::Skip
        );
        assert_eq!(
            tailscale_check(Ok(&TailscaleState::Disabled { port: 7681 })).status(),
            CheckStatus::Pass
        );
        assert_eq!(
            tailscale_check(Ok(&TailscaleState::Conflict {
                port: 7681,
                reason: "Funnel is on".to_owned()
            }))
            .status(),
            CheckStatus::Fail
        );
    }
}
