use std::{
    collections::HashSet,
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
};

use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
};

const PROC_ROOT: &str = "/proc";
const SCHEMA_VERSION: u8 = 1;
const SERVER_PROCESS_NAME: &str = "mimux-server";

pub fn status(port: u16, json: bool) -> Result<Outcome, Error> {
    let state = match inspect(port) {
        Ok(state) => state,
        Err(Error::Unavailable(reason)) => ServerState::Unavailable { port, reason },
        Err(error) => return Err(error),
    };
    let code = state.exit_code();
    if json {
        return Outcome::json(
            code,
            &ServerStatusReport {
                schema_version: SCHEMA_VERSION,
                state,
            },
        );
    }
    Ok(Outcome::stdout(code, state.human_message()))
}

fn inspect(port: u16) -> Result<ServerState, Error> {
    inspect_linux(Path::new(PROC_ROOT), port)
        .map(|snapshot| evaluate(port, &snapshot))
        .map_err(|error| {
            Error::Unavailable(format!(
                "Linux server health inspection is unavailable: {error}"
            ))
        })
}

fn evaluate(port: u16, snapshot: &ServerSnapshot) -> ServerState {
    if snapshot.listeners.is_empty() {
        return ServerState::Stopped { port };
    }

    let listeners = snapshot
        .listeners
        .iter()
        .map(|listener| listener.address.to_string())
        .collect::<Vec<_>>();
    let listener_inodes = snapshot
        .listeners
        .iter()
        .map(|listener| listener.socket_inode)
        .collect::<HashSet<_>>();
    let mimux_owner = snapshot.owners.iter().find(|owner| {
        owner.process_name.as_deref() == Some(SERVER_PROCESS_NAME)
            && owner.socket_inodes == listener_inodes
    });
    let mimux_pid = mimux_owner.map(|owner| owner.pid);

    if snapshot
        .listeners
        .iter()
        .any(|listener| !listener.address.is_loopback())
    {
        return ServerState::Unhealthy {
            port,
            pid: mimux_pid,
            listeners,
            reason: "the configured port is not loopback-only".to_owned(),
        };
    }

    match (snapshot.owners.as_slice(), mimux_owner) {
        ([owner], Some(_)) => ServerState::Healthy {
            port,
            pid: owner.pid,
            listeners,
        },
        _ => ServerState::Unhealthy {
            port,
            pid: mimux_pid,
            listeners,
            reason: "the configured listener is not owned by mimux-server".to_owned(),
        },
    }
}

fn inspect_linux(proc_root: &Path, port: u16) -> io::Result<ServerSnapshot> {
    let listeners = read_listeners(proc_root, port)?;
    let listener_inodes = listeners
        .iter()
        .map(|listener| listener.socket_inode)
        .collect::<HashSet<_>>();
    let owners = read_listener_owners(proc_root, &listener_inodes)?;
    Ok(ServerSnapshot { listeners, owners })
}

fn read_listener_owners(
    proc_root: &Path,
    listener_inodes: &HashSet<u64>,
) -> io::Result<Vec<ProcessSnapshot>> {
    if listener_inodes.is_empty() {
        return Ok(Vec::new());
    }

    let mut owners = Vec::new();
    for entry in fs::read_dir(proc_root)? {
        let Ok(entry) = entry else {
            continue;
        };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(socket_inodes) = process_socket_inodes(proc_root, pid, listener_inodes) else {
            continue;
        };
        if socket_inodes.is_empty() {
            continue;
        }
        let process_name = fs::read_to_string(proc_root.join(pid.to_string()).join("comm"))
            .ok()
            .map(|name| name.trim().to_owned());
        owners.push(ProcessSnapshot {
            pid,
            process_name,
            socket_inodes,
        });
    }
    Ok(owners)
}

fn process_socket_inodes(
    proc_root: &Path,
    pid: i32,
    listener_inodes: &HashSet<u64>,
) -> io::Result<HashSet<u64>> {
    let mut inodes = HashSet::new();
    for entry in fs::read_dir(proc_root.join(pid.to_string()).join("fd"))? {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        if let Some(inode) = socket_inode(&target)
            && listener_inodes.contains(&inode)
        {
            inodes.insert(inode);
        }
    }
    Ok(inodes)
}

fn socket_inode(target: &Path) -> Option<u64> {
    target
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn read_listeners(proc_root: &Path, port: u16) -> io::Result<Vec<ListenerSnapshot>> {
    let mut listeners = Vec::new();
    let mut source_found = false;
    for name in ["tcp", "tcp6"] {
        match fs::read_to_string(proc_root.join("net").join(name)) {
            Ok(contents) => {
                source_found = true;
                listeners.extend(listeners_on_port(&contents, port));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if !source_found {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Linux TCP listener tables are unavailable",
        ));
    }
    Ok(listeners)
}

fn listeners_on_port(contents: &str, port: u16) -> impl Iterator<Item = ListenerSnapshot> + '_ {
    contents
        .lines()
        .skip(1)
        .filter_map(parse_listener)
        .filter_map(move |(candidate_port, listener)| (candidate_port == port).then_some(listener))
}

fn parse_listener(line: &str) -> Option<(u16, ListenerSnapshot)> {
    let columns = line.split_whitespace().collect::<Vec<_>>();
    if columns.len() < 10 || columns[3] != "0A" {
        return None;
    }
    let (address_hex, port_hex) = columns[1].split_once(':')?;
    let address = match address_hex.len() {
        8 => IpAddr::V4(Ipv4Addr::from(
            u32::from_str_radix(address_hex, 16).ok()?.swap_bytes(),
        )),
        32 => {
            let mut octets = [0_u8; 16];
            for (index, chunk) in octets.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let group =
                    u32::from_str_radix(&address_hex[index * 8..(index + 1) * 8], 16).ok()?;
                chunk.copy_from_slice(&group.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some((
        u16::from_str_radix(port_hex, 16).ok()?,
        ListenerSnapshot {
            address,
            socket_inode: columns[9].parse().ok()?,
        },
    ))
}

struct ServerSnapshot {
    listeners: Vec<ListenerSnapshot>,
    owners: Vec<ProcessSnapshot>,
}

struct ListenerSnapshot {
    address: IpAddr,
    socket_inode: u64,
}

struct ProcessSnapshot {
    pid: i32,
    process_name: Option<String>,
    socket_inodes: HashSet<u64>,
}

#[derive(Serialize)]
struct ServerStatusReport {
    schema_version: u8,
    #[serde(flatten)]
    state: ServerState,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum ServerState {
    Healthy {
        port: u16,
        pid: i32,
        listeners: Vec<String>,
    },
    Stopped {
        port: u16,
    },
    Unhealthy {
        port: u16,
        pid: Option<i32>,
        listeners: Vec<String>,
        reason: String,
    },
    Unavailable {
        port: u16,
        reason: String,
    },
}

impl ServerState {
    const fn exit_code(&self) -> ExitCode {
        match self {
            Self::Healthy { .. } => ExitCode::Success,
            Self::Stopped { .. } => ExitCode::Inactive,
            Self::Unhealthy { .. } => ExitCode::Conflict,
            Self::Unavailable { .. } => ExitCode::Unavailable,
        }
    }

    fn human_message(&self) -> String {
        match self {
            Self::Healthy {
                port,
                pid,
                listeners,
            } => format!(
                "Mimux server: healthy\nPort: {port}\nProcess: {pid}\nListeners: {}",
                listeners.join(", ")
            ),
            Self::Stopped { port } => format!("Mimux server: stopped\nPort: {port}"),
            Self::Unhealthy {
                port,
                pid,
                listeners,
                reason,
            } => format!(
                "Mimux server: unhealthy\nPort: {port}\nProcess: {}\nListeners: {}\nReason: {reason}",
                pid.map_or_else(|| "none".to_owned(), |pid| pid.to_string()),
                if listeners.is_empty() {
                    "none".to_owned()
                } else {
                    listeners.join(", ")
                }
            ),
            Self::Unavailable { port, reason } => {
                format!("Mimux server: unavailable\nPort: {port}\nReason: {reason}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1E61 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0
   1: 0100007F:0050 00000000:0000 01 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000000000000000 100 0 0 10 0";
    const TCP6: &str = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1E61 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 22345 1 0000000000000000 100 0 0 10 0";

    #[test]
    fn extracts_only_listeners_on_the_requested_port() {
        let listeners = listeners_on_port(TCP, 7777).collect::<Vec<_>>();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].address, Ipv4Addr::LOCALHOST);
        assert_eq!(listeners[0].socket_inode, 12345);
        assert!(listeners_on_port(TCP, 80).next().is_none());
    }

    #[test]
    fn extracts_ipv6_loopback_listener() {
        let listeners = listeners_on_port(TCP6, 7777).collect::<Vec<_>>();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].address, Ipv6Addr::LOCALHOST);
        assert_eq!(listeners[0].socket_inode, 22345);
    }

    #[test]
    fn healthy_requires_one_mimux_process_to_own_every_listener() {
        let listeners = vec![
            ListenerSnapshot {
                address: Ipv4Addr::LOCALHOST.into(),
                socket_inode: 12345,
            },
            ListenerSnapshot {
                address: Ipv6Addr::LOCALHOST.into(),
                socket_inode: 22345,
            },
        ];
        let incomplete = ServerSnapshot {
            listeners,
            owners: vec![ProcessSnapshot {
                pid: 42,
                process_name: Some(SERVER_PROCESS_NAME.to_owned()),
                socket_inodes: HashSet::from([12345]),
            }],
        };
        assert!(matches!(
            evaluate(7681, &incomplete),
            ServerState::Unhealthy { .. }
        ));

        let complete = ServerSnapshot {
            listeners: incomplete.listeners,
            owners: vec![ProcessSnapshot {
                pid: 42,
                process_name: Some(SERVER_PROCESS_NAME.to_owned()),
                socket_inodes: HashSet::from([12345, 22345]),
            }],
        };
        assert!(matches!(
            evaluate(7681, &complete),
            ServerState::Healthy { pid: 42, .. }
        ));
    }

    #[test]
    fn parses_socket_inode_links() {
        assert_eq!(socket_inode(Path::new("socket:[12345]")), Some(12345));
        assert_eq!(socket_inode(Path::new("pipe:[12345]")), None);
    }
}
