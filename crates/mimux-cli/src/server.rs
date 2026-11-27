use std::{collections::HashSet, net::IpAddr, path::Path};

use mimux_models::connections::ConfiguredServerPort;
use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
};

#[cfg_attr(target_os = "linux", path = "server/linux.rs")]
#[cfg_attr(
    any(target_os = "macos", target_os = "windows"),
    path = "server/portable.rs"
)]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
    path = "server/unsupported.rs"
)]
mod platform;

const SCHEMA_VERSION: u8 = 1;

pub fn status(port: ConfiguredServerPort, json: bool) -> Result<Outcome, Error> {
    let state = match platform::inspect(port) {
        Ok(snapshot) => evaluate(port, &snapshot),
        Err(Error::Unavailable(reason)) => ServerState::Unavailable {
            port: port.get(),
            reason,
        },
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

/// Refuses with a conflict while any process listens on `port` or, where the platform lists open
/// files, holds the database at `database` or its journal open, so a database swap cannot pull
/// the file out from under a server running outside the service.
pub fn require_released(port: ConfiguredServerPort, database: &Path) -> Result<(), Error> {
    let snapshot = platform::inspect(port)?;
    let database_holders = platform::database_holders(database)?;
    release_conflict(port, &snapshot, &database_holders, database).map_or(Ok(()), |reason| {
        Err(Error::Conflict(format!(
            "refusing to import Mimux data while {reason}; stop that process and run the import \
             again. The current database is unchanged"
        )))
    })
}

fn release_conflict(
    port: ConfiguredServerPort,
    snapshot: &ServerSnapshot,
    database_holders: &[i32],
    database: &Path,
) -> Option<String> {
    let mut reasons = Vec::new();
    if !snapshot.listeners.is_empty() {
        let owners = if snapshot.owners.is_empty() {
            "a process this user cannot inspect".to_owned()
        } else {
            process_list(snapshot.owners.iter().map(|owner| owner.pid))
        };
        reasons.push(format!("port {} is still in use by {owners}", port.get()));
    }
    if !database_holders.is_empty() {
        reasons.push(format!(
            "the database at `{}` is still open in {}",
            database.display(),
            process_list(database_holders.iter().copied())
        ));
    }
    (!reasons.is_empty()).then(|| reasons.join(" and "))
}

fn process_list(pids: impl Iterator<Item = i32>) -> String {
    pids.map(|pid| format!("pid {pid}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn evaluate(port: ConfiguredServerPort, snapshot: &ServerSnapshot) -> ServerState {
    if snapshot.listeners.is_empty() {
        return ServerState::Stopped { port: port.get() };
    }

    let listeners = snapshot
        .listeners
        .iter()
        .map(|listener| listener.address.to_string())
        .collect::<Vec<_>>();
    let listener_ids = snapshot
        .listeners
        .iter()
        .map(|listener| listener.id)
        .collect::<HashSet<_>>();
    let mimux_owner = snapshot
        .owners
        .iter()
        .find(|owner| owner.is_mimux_server && owner.listener_ids == listener_ids);
    let mimux_pid = mimux_owner.map(|owner| owner.pid);

    if snapshot
        .listeners
        .iter()
        .any(|listener| !listener.address.is_loopback())
    {
        return ServerState::Unhealthy {
            port: port.get(),
            pid: mimux_pid,
            listeners,
            reason: "the configured port is not loopback-only".to_owned(),
        };
    }

    match (snapshot.owners.as_slice(), mimux_owner) {
        ([owner], Some(_)) => ServerState::Healthy {
            port: port.get(),
            pid: owner.pid,
            listeners,
        },
        _ => ServerState::Unhealthy {
            port: port.get(),
            pid: mimux_pid,
            listeners,
            reason: "the configured listener is not owned by mimux-server".to_owned(),
        },
    }
}

pub(super) struct ServerSnapshot {
    pub listeners: Vec<ListenerSnapshot>,
    pub owners: Vec<ProcessSnapshot>,
}

pub(super) struct ListenerSnapshot {
    pub address: IpAddr,
    pub id: u64,
}

pub(super) struct ProcessSnapshot {
    pub pid: i32,
    pub is_mimux_server: bool,
    pub listener_ids: HashSet<u64>,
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

    #[test]
    fn healthy_requires_one_mimux_process_to_own_every_listener() {
        let listeners = vec![
            ListenerSnapshot {
                address: "127.0.0.1".parse().unwrap(),
                id: 12345,
            },
            ListenerSnapshot {
                address: "::1".parse().unwrap(),
                id: 22345,
            },
        ];
        let incomplete = ServerSnapshot {
            listeners,
            owners: vec![ProcessSnapshot {
                pid: 42,
                is_mimux_server: true,
                listener_ids: HashSet::from([12345]),
            }],
        };
        assert!(matches!(
            evaluate(ConfiguredServerPort::try_new(7681).unwrap(), &incomplete),
            ServerState::Unhealthy { .. }
        ));

        let complete = ServerSnapshot {
            listeners: incomplete.listeners,
            owners: vec![ProcessSnapshot {
                pid: 42,
                is_mimux_server: true,
                listener_ids: HashSet::from([12345, 22345]),
            }],
        };
        assert!(matches!(
            evaluate(ConfiguredServerPort::try_new(7681).unwrap(), &complete),
            ServerState::Healthy { pid: 42, .. }
        ));
    }

    #[test]
    fn a_foreign_or_non_loopback_listener_is_unhealthy() {
        let foreign = ServerSnapshot {
            listeners: vec![ListenerSnapshot {
                address: "127.0.0.1".parse().unwrap(),
                id: 1,
            }],
            owners: vec![ProcessSnapshot {
                pid: 9,
                is_mimux_server: false,
                listener_ids: HashSet::from([1]),
            }],
        };
        assert!(matches!(
            evaluate(ConfiguredServerPort::try_new(7681).unwrap(), &foreign),
            ServerState::Unhealthy { .. }
        ));

        let exposed = ServerSnapshot {
            listeners: vec![ListenerSnapshot {
                address: "0.0.0.0".parse().unwrap(),
                id: 2,
            }],
            owners: vec![ProcessSnapshot {
                pid: 42,
                is_mimux_server: true,
                listener_ids: HashSet::from([2]),
            }],
        };
        assert!(matches!(
            evaluate(ConfiguredServerPort::try_new(7681).unwrap(), &exposed),
            ServerState::Unhealthy { .. }
        ));
    }
}
