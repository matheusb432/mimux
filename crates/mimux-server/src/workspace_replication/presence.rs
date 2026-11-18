//! Presence lists: what each module on a box holds live, such as the tasks agents work on there.
//! This box streams its modules' lists to the peers that pull its records, and keeps each peer's
//! lists only while the peer's stream lasts; nothing stores them.

use std::collections::BTreeMap;

use mimux_models::MachineName;
use mimux_replica_models::{PresenceList, ReplicaModuleName};
use tokio::sync::watch;

/// One box's presence lists, by module.
pub(crate) type PresenceLists = BTreeMap<ReplicaModuleName, PresenceList>;

pub(crate) struct ReplicaPresence {
    local: watch::Sender<PresenceLists>,
    peers: watch::Sender<BTreeMap<MachineName, PresenceLists>>,
}

impl Default for ReplicaPresence {
    fn default() -> Self {
        Self {
            local: watch::Sender::new(PresenceLists::new()),
            peers: watch::Sender::new(BTreeMap::new()),
        }
    }
}

impl ReplicaPresence {
    /// Replaces this box's list for the list's module, which the streams to peers send next.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the tasks module publishes pwf's live claims here once it lands (MUX-0492)"
        )
    )]
    pub(crate) fn publish(&self, list: PresenceList) {
        self.local.send_if_modified(|lists| {
            let changed = lists.get(list.module()) != Some(&list);
            if changed {
                lists.insert(list.module().clone(), list);
            }
            changed
        });
    }

    /// This box's lists, which each stream to a peer follows.
    pub(crate) fn local(&self) -> watch::Receiver<PresenceLists> {
        self.local.subscribe()
    }

    /// Each peer's lists while its stream lasts, which modules and the replication report follow.
    pub(crate) fn peers(&self) -> watch::Receiver<BTreeMap<MachineName, PresenceLists>> {
        self.peers.subscribe()
    }

    /// Takes `peer`'s list for its module, replacing the one it sent before.
    pub(crate) fn receive(&self, peer: &MachineName, list: PresenceList) {
        self.peers.send_modify(|peers| {
            peers
                .entry(peer.clone())
                .or_default()
                .insert(list.module().clone(), list);
        });
    }

    /// Drops `peer`'s lists, as its stream ended.
    pub(crate) fn lapse(&self, peer: &MachineName) {
        self.peers
            .send_if_modified(|peers| peers.remove(peer).is_some());
    }
}

/// The lists to send a peer that holds `sent` so it holds `current`: each module's list that
/// changed, and an empty list for each module that stopped publishing.
pub(crate) fn presence_changes(sent: &PresenceLists, current: &PresenceLists) -> Vec<PresenceList> {
    let changed = current
        .iter()
        .filter(|(module, list)| sent.get(*module) != Some(*list))
        .map(|(_, list)| list.clone());
    let dropped = sent
        .keys()
        .filter(|module| !current.contains_key(*module))
        .filter_map(|module| PresenceList::try_new(module.clone(), Vec::new()).ok());
    changed.chain(dropped).collect()
}

#[cfg(test)]
mod tests {
    use mimux_replica_models::PresenceEntry;

    use super::*;

    fn list(module: &str, entries: &[&str]) -> PresenceList {
        PresenceList::try_new(
            ReplicaModuleName::try_new(module.to_owned()).unwrap(),
            entries
                .iter()
                .map(|entry| PresenceEntry::try_new(entry.as_bytes().to_vec()).unwrap())
                .collect(),
        )
        .unwrap()
    }

    fn lists(lists: &[PresenceList]) -> PresenceLists {
        lists
            .iter()
            .map(|list| (list.module().clone(), list.clone()))
            .collect()
    }

    #[test]
    fn a_peer_takes_each_changed_list_and_an_empty_one_for_a_module_that_stopped() {
        let sent = lists(&[list("tasks", &["MUX-1"]), list("git", &["push"])]);
        let current = lists(&[list("tasks", &["MUX-1", "MUX-2"])]);
        assert_eq!(
            presence_changes(&sent, &current),
            [list("tasks", &["MUX-1", "MUX-2"]), list("git", &[])]
        );
        assert_eq!(presence_changes(&current, &current), Vec::new());
    }

    #[test]
    fn a_module_publishing_again_replaces_its_list_and_wakes_the_streams_only_on_change() {
        let presence = ReplicaPresence::default();
        let mut local = presence.local();
        presence.publish(list("tasks", &["MUX-1"]));
        assert!(local.has_changed().unwrap());
        local.borrow_and_update();
        presence.publish(list("tasks", &["MUX-1"]));
        assert!(!local.has_changed().unwrap());
        presence.publish(list("tasks", &["MUX-2"]));
        assert_eq!(
            *local.borrow_and_update(),
            lists(&[list("tasks", &["MUX-2"])])
        );
    }

    #[test]
    fn a_peers_lists_replace_its_earlier_ones_and_lapse_with_its_stream() {
        let presence = ReplicaPresence::default();
        let peers = presence.peers();
        let gus = MachineName::try_new("gus".to_owned()).unwrap();
        presence.receive(&gus, list("tasks", &["MUX-1"]));
        presence.receive(&gus, list("tasks", &["MUX-2"]));
        assert_eq!(
            peers.borrow().get(&gus),
            Some(&lists(&[list("tasks", &["MUX-2"])]))
        );
        presence.lapse(&gus);
        assert!(peers.borrow().is_empty());
    }
}
