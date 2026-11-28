//! Presence lists: what each module on a box holds live, such as the tasks agents work on there.
//! This box streams its modules' lists to the peers that pull its records, and keeps each peer's
//! lists only while the peer's stream lasts; nothing stores them. Each stream reports how far it
//! has handed this box's lists to its transport, so a module can wait for its list to leave.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use mimux_models::MachineName;
use mimux_replica_models::{PresenceList, ReplicaModuleName};
use tokio::sync::watch;

/// One box's presence lists, by module.
pub(crate) type PresenceLists = BTreeMap<ReplicaModuleName, PresenceList>;

/// Counts the changes to this box's lists, so a stream can say which it has handed on.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct PresenceRevision(u64);

/// This box's lists as of a revision.
#[derive(Clone, Debug, Default)]
pub(crate) struct LocalPresence {
    pub(crate) revision: PresenceRevision,
    pub(crate) lists: PresenceLists,
}

/// The revision each open stream to a peer has handed to its transport, by stream.
type StreamDeliveries = BTreeMap<u64, PresenceRevision>;

pub(crate) struct ReplicaPresence {
    local: watch::Sender<LocalPresence>,
    peers: watch::Sender<BTreeMap<MachineName, PresenceLists>>,
    deliveries: Arc<watch::Sender<StreamDeliveries>>,
    next_stream: AtomicU64,
}

impl Default for ReplicaPresence {
    fn default() -> Self {
        Self {
            local: watch::Sender::new(LocalPresence::default()),
            peers: watch::Sender::new(BTreeMap::new()),
            deliveries: Arc::new(watch::Sender::new(StreamDeliveries::new())),
            next_stream: AtomicU64::new(0),
        }
    }
}

impl ReplicaPresence {
    /// Replaces this box's list for the list's module, which the streams to peers send next, and
    /// returns the revision that holds it.
    pub(crate) fn publish(&self, list: PresenceList) -> PresenceRevision {
        self.local.send_if_modified(|local| {
            let changed = local.lists.get(list.module()) != Some(&list);
            if changed {
                local.lists.insert(list.module().clone(), list);
                local.revision = PresenceRevision(local.revision.0.wrapping_add(1));
            }
            changed
        });
        self.local.borrow().revision
    }

    /// This box's lists, which each stream to a peer follows.
    pub(crate) fn local(&self) -> watch::Receiver<LocalPresence> {
        self.local.subscribe()
    }

    /// Registers a stream to a peer, which reports what it handed on until it drops.
    pub(crate) fn deliver(&self) -> PresenceDelivery {
        let stream = self.next_stream.fetch_add(1, Ordering::Relaxed);
        self.deliveries.send_modify(|deliveries| {
            deliveries.insert(stream, PresenceRevision::default());
        });
        PresenceDelivery {
            stream,
            deliveries: Arc::clone(&self.deliveries),
        }
    }

    /// Resolves once every stream to a peer open now or later has handed on `revision` or a later
    /// one; at once without any.
    pub(crate) async fn delivered(&self, revision: PresenceRevision) {
        let mut deliveries = self.deliveries.subscribe();
        let _ = deliveries
            .wait_for(|deliveries| deliveries.values().all(|handed| *handed >= revision))
            .await;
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

/// One stream's report of the revision of this box's lists it handed to its transport.
pub(crate) struct PresenceDelivery {
    stream: u64,
    deliveries: Arc<watch::Sender<StreamDeliveries>>,
}

impl PresenceDelivery {
    pub(crate) fn handed(&self, revision: PresenceRevision) {
        self.deliveries.send_if_modified(|deliveries| {
            deliveries
                .get_mut(&self.stream)
                .is_some_and(|handed| std::mem::replace(handed, revision) != revision)
        });
    }
}

impl Drop for PresenceDelivery {
    fn drop(&mut self) {
        self.deliveries.send_modify(|deliveries| {
            deliveries.remove(&self.stream);
        });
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
        let first = presence.publish(list("tasks", &["MUX-1"]));
        assert!(local.has_changed().unwrap());
        local.borrow_and_update();
        assert_eq!(presence.publish(list("tasks", &["MUX-1"])), first);
        assert!(!local.has_changed().unwrap());
        assert!(presence.publish(list("tasks", &["MUX-2"])) > first);
        assert_eq!(
            local.borrow_and_update().lists,
            lists(&[list("tasks", &["MUX-2"])])
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_is_delivered_once_every_open_stream_handed_it_on() {
        let presence = ReplicaPresence::default();
        let revision = presence.publish(list("power", &["sleep"]));
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                presence.delivered(revision)
            )
            .await
            .is_ok(),
            "with no stream open, nothing waits"
        );

        let quick = presence.deliver();
        let slow = presence.deliver();
        quick.handed(revision);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                presence.delivered(revision)
            )
            .await
            .is_err(),
            "a stream that has not handed the list on holds the delivery"
        );
        drop(slow);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_secs(1),
                presence.delivered(revision)
            )
            .await
            .is_ok(),
            "a stream that ended holds nothing"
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
