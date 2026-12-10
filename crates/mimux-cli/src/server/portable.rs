use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use listeners::{Protocol, SocketState};
use mimux_models::connections::ConfiguredServerPort;

use super::{ListenerSnapshot, ProcessSnapshot, ServerSnapshot, UdpSocketSnapshot};
use crate::error::Error;

const SERVER_PROCESS_NAME: &str = "mimux-server";

pub(super) fn inspect(port: ConfiguredServerPort) -> Result<ServerSnapshot, Error> {
    let mut system_listeners = listeners::get_all()
        .map_err(|error| Error::Unavailable(format!("server health inspection failed: {error}")))?
        .into_iter()
        .filter(|listener| {
            listener.protocol == Protocol::TCP
                && listener.state == SocketState::Listen
                && listener.socket.port() == port.get()
        })
        .collect::<Vec<_>>();
    system_listeners.sort_by(|left, right| {
        left.socket
            .cmp(&right.socket)
            .then_with(|| left.process.pid.cmp(&right.process.pid))
    });

    let mut listeners = Vec::with_capacity(system_listeners.len());
    let mut owners = HashMap::<(u32, String, String), ProcessSnapshot>::new();
    for (index, listener) in system_listeners.into_iter().enumerate() {
        let id = u64::try_from(index).map_err(|error| {
            Error::Unexpected(format!("assigning a listener identity failed: {error}"))
        })?;
        let pid = i32::try_from(listener.process.pid).map_err(|error| {
            Error::Unexpected(format!("decoding the listener process ID failed: {error}"))
        })?;
        let key = (
            listener.process.pid,
            listener.process.name.clone(),
            listener.process.path.clone(),
        );
        owners
            .entry(key)
            .or_insert_with(|| ProcessSnapshot {
                pid,
                is_mimux_server: is_mimux_server(&listener.process.name, &listener.process.path),
                listener_ids: HashSet::default(),
            })
            .listener_ids
            .insert(id);
        listeners.push(ListenerSnapshot {
            address: listener.socket.ip(),
            id,
        });
    }
    let mut owners = owners.into_values().collect::<Vec<_>>();
    owners.sort_by_key(|owner| owner.pid);
    Ok(ServerSnapshot { listeners, owners })
}

pub(super) fn udp_sockets(port: ConfiguredServerPort) -> Result<Vec<UdpSocketSnapshot>, Error> {
    let mut sockets = listeners::get_all()
        .map_err(|error| Error::Unavailable(format!("UDP socket inspection failed: {error}")))?
        .into_iter()
        .filter(|socket| socket.protocol == Protocol::UDP && socket.socket.port() == port.get())
        .fold(
            HashMap::<std::net::IpAddr, Vec<i32>>::new(),
            |mut sockets, socket| {
                let holders = sockets.entry(socket.socket.ip()).or_default();
                if let Ok(pid) = i32::try_from(socket.process.pid)
                    && !holders.contains(&pid)
                {
                    holders.push(pid);
                }
                sockets
            },
        )
        .into_iter()
        .map(|(address, holders)| UdpSocketSnapshot { address, holders })
        .collect::<Vec<_>>();
    sockets.sort_by_key(|socket| socket.address);
    Ok(sockets)
}

/// The `listeners` crate lists sockets but not open files, so on these platforms the listener
/// check alone guards a database swap.
pub(super) fn database_holders(_database: &Path) -> Result<Vec<i32>, Error> {
    Ok(Vec::new())
}

fn is_mimux_server(name: &str, path: &str) -> bool {
    [
        Some(name),
        Path::new(path).file_name().and_then(|name| name.to_str()),
    ]
    .into_iter()
    .flatten()
    .any(|candidate| {
        let candidate = candidate.trim_suffix(".exe");
        if cfg!(target_os = "windows") {
            candidate.eq_ignore_ascii_case(SERVER_PROCESS_NAME)
        } else {
            candidate == SERVER_PROCESS_NAME
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_identity_accepts_the_platform_server_name_or_path() {
        assert!(is_mimux_server("mimux-server", ""));
        assert!(is_mimux_server("unknown", "/opt/mimux/mimux-server"));
        if cfg!(target_os = "windows") {
            assert!(is_mimux_server(
                "mimux-server.exe",
                r"C:\Users\mips\.cargo\bin\mimux-server.exe"
            ));
        }
        assert!(!is_mimux_server("other-server", "/opt/mimux/other"));
    }
}
