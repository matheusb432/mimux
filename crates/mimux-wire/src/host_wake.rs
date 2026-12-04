//! Which hosts a box can wake now: to its peers as the entries of its `host_wake` presence list,
//! one host name each, by the box's own names for them.

use mimux_models::RemoteHost;
use mimux_replica_models::{PresenceEntry, PresenceError, PresenceList, ReplicaModuleName};
use thiserror::Error;

/// The presence module whose list carries the hosts a box can wake now.
pub const HOST_WAKE_PRESENCE_MODULE: &str = "host_wake";

/// Why the hosts a box can wake do not fit a presence list.
#[derive(Debug, Error)]
pub enum HostWakePresenceError {
    #[error("the host wake module's name is no module name")]
    Module,
    #[error(transparent)]
    Presence(#[from] PresenceError),
}

/// Why a peer's `host_wake` presence list is unreadable.
#[derive(Debug, Error)]
#[error("a host wake presence entry names no host")]
pub struct DecodeHostWakePresenceError;

/// Whether `list` is a box's `host_wake` presence list.
#[must_use]
pub fn is_host_wake_presence(list: &PresenceList) -> bool {
    list.module().as_str() == HOST_WAKE_PRESENCE_MODULE
}

/// The presence list that tells the box's peers it can wake `hosts` now.
pub fn host_wake_presence(hosts: &[RemoteHost]) -> Result<PresenceList, HostWakePresenceError> {
    let module = ReplicaModuleName::try_new(HOST_WAKE_PRESENCE_MODULE.to_owned())
        .map_err(|_| HostWakePresenceError::Module)?;
    let entries = hosts
        .iter()
        .map(|host| PresenceEntry::try_new(host.as_ref().as_bytes().to_vec()))
        .collect::<Result<_, _>>()?;
    Ok(PresenceList::try_new(module, entries)?)
}

/// The hosts a peer's `host_wake` presence list says it can wake now.
pub fn decode_host_wake_presence(
    list: &PresenceList,
) -> Result<Vec<RemoteHost>, DecodeHostWakePresenceError> {
    list.entries()
        .iter()
        .map(|entry| {
            let name =
                std::str::from_utf8(entry.as_bytes()).map_err(|_| DecodeHostWakePresenceError)?;
            RemoteHost::try_new(name.to_owned()).map_err(|_| DecodeHostWakePresenceError)
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn the_hosts_a_box_can_wake_round_trip_through_their_presence_list() {
        let hosts = [host("tower"), host("nas")];
        let list = host_wake_presence(&hosts).unwrap();
        assert!(is_host_wake_presence(&list));
        assert_eq!(decode_host_wake_presence(&list).unwrap(), hosts);
        let none = host_wake_presence(&[]).unwrap();
        assert_eq!(decode_host_wake_presence(&none).unwrap(), Vec::new());
    }

    #[test]
    fn an_entry_that_names_no_host_is_unreadable() {
        let module = ReplicaModuleName::try_new(HOST_WAKE_PRESENCE_MODULE.to_owned()).unwrap();
        for entry in [vec![0xff, 0xfe], Vec::new()] {
            let list =
                PresenceList::try_new(module.clone(), vec![PresenceEntry::try_new(entry).unwrap()])
                    .unwrap();
            assert!(decode_host_wake_presence(&list).is_err());
        }
    }
}
