//! Presence lists: what each module on a box holds live, such as the tasks agents work on there.
//! This box streams its modules' lists to the peers that pull its records, and keeps each peer's
//! lists only while the peer's stream lasts; nothing stores them. Each stream reports how far its
//! peer confirmed this box's lists, so the last list before this box goes down can be known to have
//! arrived.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use mimux_models::MachineName;
use mimux_replica_models::{PresenceList, ReplicaModuleName};
use tokio::sync::watch;

/// One box's presence lists, by module.
pub(crate) type PresenceLists = BTreeMap<ReplicaModuleName, PresenceList>;

/// Counts the changes to this box's lists, so a peer can say which it took.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct PresenceRevision(u64);

impl PresenceRevision {
    pub(crate) const fn new(revision: u64) -> Self {
        Self(revision)
    }

    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

/// This box's lists as of a revision.
#[derive(Clone, Debug, Default)]
pub(crate) struct LocalPresence {
    pub(crate) revision: PresenceRevision,
    pub(crate) lists: PresenceLists,
    /// The revision after which streams end, as this box goes down.
    pub(crate) parting: Option<PresenceRevision>,
}

/// How a stream shows that its peer holds this box's lists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PresenceConfirmation {
    /// The peer, this machine, acknowledges each revision it took.
    AcknowledgedBy(MachineName),
    /// The peer predates acknowledgements, so the most that shows is that everything left this
    /// server before its stream ended.
    Drained,
}

/// An open stream to a peer, as a parting watches it.
#[derive(Clone)]
struct PeerStream {
    confirmation: PresenceConfirmation,
    /// The revision the peer confirmed, whose sender drops with the stream.
    confirmed: watch::Receiver<PresenceRevision>,
}

type PeerStreams = Arc<Mutex<BTreeMap<u64, PeerStream>>>;

pub(crate) struct ReplicaPresence {
    local: watch::Sender<LocalPresence>,
    peers: watch::Sender<BTreeMap<MachineName, PresenceLists>>,
    streams: PeerStreams,
    next_stream: AtomicU64,
}

impl Default for ReplicaPresence {
    fn default() -> Self {
        Self {
            local: watch::Sender::new(LocalPresence::default()),
            peers: watch::Sender::new(BTreeMap::new()),
            streams: PeerStreams::default(),
            next_stream: AtomicU64::new(0),
        }
    }
}

impl ReplicaPresence {
    /// Replaces this box's list for the list's module, which the streams to peers send next.
    pub(crate) fn publish(&self, list: PresenceList) {
        self.local.send_if_modified(|local| local.replace(list));
    }

    /// Publishes `list` as the last one the streams to peers send before they end, as this box goes
    /// down, until [`Self::publish_return`].
    pub(crate) fn publish_parting(&self, list: PresenceList) -> PresenceParting {
        let mut revision = PresenceRevision::default();
        self.local.send_modify(|local| {
            local.replace(list);
            revision = local.revision;
            local.parting = Some(revision);
        });
        PresenceParting {
            revision,
            streams: lock(&self.streams).values().cloned().collect(),
        }
    }

    /// Publishes `list` as this box is back up, so streams go on after it.
    pub(crate) fn publish_return(&self, list: PresenceList) {
        self.local.send_modify(|local| {
            local.replace(list);
            local.parting = None;
        });
    }

    /// This box's lists, which each stream to a peer follows.
    pub(crate) fn local(&self) -> watch::Receiver<LocalPresence> {
        self.local.subscribe()
    }

    /// Registers a stream to a peer, which reports what the peer confirmed until it drops.
    pub(crate) fn deliver(&self, confirmation: PresenceConfirmation) -> PresenceDelivery {
        let stream = self.next_stream.fetch_add(1, Ordering::Relaxed);
        let confirmed = watch::Sender::new(PresenceRevision::default());
        lock(&self.streams).insert(
            stream,
            PeerStream {
                confirmation: confirmation.clone(),
                confirmed: confirmed.subscribe(),
            },
        );
        PresenceDelivery {
            stream,
            confirmation,
            handed: PresenceRevision::default(),
            confirmed,
            streams: Arc::clone(&self.streams),
        }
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

impl LocalPresence {
    /// Replaces the list for `list`'s module, returning whether that changed it.
    fn replace(&mut self, list: PresenceList) -> bool {
        let changed = self.lists.get(list.module()) != Some(&list);
        if changed {
            self.lists.insert(list.module().clone(), list);
            self.revision = PresenceRevision(self.revision.0.wrapping_add(1));
        }
        changed
    }
}

fn lock(streams: &PeerStreams) -> std::sync::MutexGuard<'_, BTreeMap<u64, PeerStream>> {
    streams.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The last list this box sends before it goes down, and the streams to peers open as it was
/// published.
pub(crate) struct PresenceParting {
    revision: PresenceRevision,
    streams: Vec<PeerStream>,
}

impl PresenceParting {
    /// Resolves once every peer confirmed the list or its stream ended; at once without any.
    pub(crate) async fn settled(&mut self) {
        for stream in &mut self.streams {
            let _ = stream
                .confirmed
                .wait_for(|confirmed| *confirmed >= self.revision)
                .await;
        }
    }

    /// What became of the list so far at each of the `joined` peers and each other that follows
    /// this box. A peer counts once, by the stream of its that got furthest.
    pub(crate) fn peers_told(&self, joined: &BTreeSet<MachineName>) -> PeersTold {
        let mut told = PeersTold::default();
        let mut named = BTreeMap::<&MachineName, AcknowledgingPeer>::new();
        let mut older = 0;
        for stream in &self.streams {
            let confirmed = *stream.confirmed.borrow() >= self.revision;
            let ended = stream.confirmed.has_changed().is_err();
            match &stream.confirmation {
                PresenceConfirmation::AcknowledgedBy(machine) => {
                    let peer = named.entry(machine).or_default();
                    *peer = (*peer).max(AcknowledgingPeer::from_stream(confirmed, ended));
                }
                PresenceConfirmation::Drained => {
                    older += 1;
                    *match (confirmed, ended) {
                        (true, _) => &mut told.unconfirmed,
                        (false, false) => &mut told.silent,
                        (false, true) => &mut told.gone,
                    } += 1;
                }
            }
        }
        for peer in named.values() {
            *match peer {
                AcknowledgingPeer::Told => &mut told.acknowledged,
                AcknowledgingPeer::Silent => &mut told.silent,
                AcknowledgingPeer::Gone => &mut told.gone,
            } += 1;
        }
        // An older peer's stream does not say whose it is, so it may be any unnamed joined peer's.
        told.absent = joined
            .iter()
            .filter(|machine| !named.contains_key(machine))
            .count()
            .saturating_sub(older);
        told
    }
}

/// How far the streams of a peer that acknowledges got, the furthest last.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum AcknowledgingPeer {
    #[default]
    Gone,
    Silent,
    Told,
}

impl AcknowledgingPeer {
    const fn from_stream(confirmed: bool, ended: bool) -> Self {
        match (confirmed, ended) {
            (true, _) => Self::Told,
            (false, false) => Self::Silent,
            (false, true) => Self::Gone,
        }
    }
}

/// What became of a parting list at the peers that share this box's workspace.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PeersTold {
    /// Peers that acknowledged it.
    pub(crate) acknowledged: usize,
    /// Peers whose older build acknowledges nothing, to which it left whole.
    pub(crate) unconfirmed: usize,
    /// Peers whose stream is open and that have not confirmed it.
    pub(crate) silent: usize,
    /// Peers whose stream ended before they confirmed it.
    pub(crate) gone: usize,
    /// Joined peers that did not follow this box.
    pub(crate) absent: usize,
}

impl PeersTold {
    /// Whether no peer is known to lack the list or not known to hold it.
    pub(crate) const fn all(self) -> bool {
        self.unconfirmed == 0 && self.silent == 0 && self.gone == 0 && self.absent == 0
    }
}

/// One stream's report of the revision of this box's lists its peer confirmed.
pub(crate) struct PresenceDelivery {
    stream: u64,
    confirmation: PresenceConfirmation,
    handed: PresenceRevision,
    confirmed: watch::Sender<PresenceRevision>,
    streams: PeerStreams,
}

impl PresenceDelivery {
    /// Whether the peer acknowledges what it took.
    pub(crate) const fn is_acknowledged(&self) -> bool {
        matches!(self.confirmation, PresenceConfirmation::AcknowledgedBy(_))
    }

    /// Records that the stream sends the lists of `revision` next.
    pub(crate) const fn hand(&mut self, revision: PresenceRevision) {
        self.handed = revision;
    }

    /// Records that the peer confirmed `revision`, unless the stream did not send it yet.
    pub(crate) fn confirm(&self, revision: PresenceRevision) {
        if revision > self.handed {
            return;
        }
        self.confirmed.send_if_modified(|confirmed| {
            let later = revision > *confirmed;
            if later {
                *confirmed = revision;
            }
            later
        });
    }

    /// Resolves once the peer confirmed `revision` or a later one.
    pub(crate) async fn confirmed(&self, revision: PresenceRevision) {
        let _ = self
            .confirmed
            .subscribe()
            .wait_for(|confirmed| *confirmed >= revision)
            .await;
    }
}

impl Drop for PresenceDelivery {
    fn drop(&mut self) {
        lock(&self.streams).remove(&self.stream);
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
        let first = local.borrow_and_update().revision;
        presence.publish(list("tasks", &["MUX-1"]));
        assert!(!local.has_changed().unwrap());
        presence.publish(list("tasks", &["MUX-2"]));
        let second = local.borrow_and_update();
        assert!(second.revision > first);
        assert_eq!(second.lists, lists(&[list("tasks", &["MUX-2"])]));
    }

    /// Whether `parting` settles within a second.
    async fn settles(parting: &mut PresenceParting) -> bool {
        tokio::time::timeout(std::time::Duration::from_secs(1), parting.settled())
            .await
            .is_ok()
    }

    fn machine(name: &str) -> MachineName {
        MachineName::try_new(name.to_owned()).unwrap()
    }

    fn acknowledged_by(name: &str) -> PresenceConfirmation {
        PresenceConfirmation::AcknowledgedBy(machine(name))
    }

    fn joined(names: &[&str]) -> BTreeSet<MachineName> {
        names.iter().copied().map(machine).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_parting_settles_once_every_open_stream_confirmed_it_or_ended() {
        let presence = ReplicaPresence::default();
        let mut parting = presence.publish_parting(list("power", &["sleep"]));
        assert!(settles(&mut parting).await, "with no stream, nothing waits");

        let mut acknowledging = presence.deliver(acknowledged_by("tower"));
        let mut older = presence.deliver(PresenceConfirmation::Drained);
        let ending = presence.deliver(acknowledged_by("ending"));
        let hung = presence.deliver(acknowledged_by("hung"));
        let mut parting = presence.publish_parting(list("power", &["shutdown"]));
        for delivery in [&mut acknowledging, &mut older] {
            delivery.hand(parting.revision);
            delivery.confirm(parting.revision);
        }
        drop(ending);
        assert!(!settles(&mut parting).await, "a hung peer holds it");
        let peers = joined(&["tower", "hung", "older"]);
        let told = parting.peers_told(&peers);
        assert_eq!(
            told,
            PeersTold {
                acknowledged: 1,
                unconfirmed: 1,
                silent: 1,
                gone: 1,
                absent: 0
            }
        );
        assert!(!told.all());

        drop((acknowledging, older, hung));
        assert!(
            settles(&mut parting).await,
            "a stream that ended holds none"
        );
        assert_eq!(
            parting.peers_told(&peers),
            PeersTold {
                acknowledged: 1,
                unconfirmed: 1,
                silent: 0,
                gone: 2,
                absent: 0
            },
            "a peer that confirmed counts after its stream ended"
        );
    }

    #[test]
    fn a_peer_counts_once_by_the_stream_that_got_furthest_and_a_joined_one_without_any_as_absent() {
        let presence = ReplicaPresence::default();
        let _stale = presence.deliver(acknowledged_by("tower"));
        let mut delivery = presence.deliver(acknowledged_by("tower"));
        let parting = presence.publish_parting(list("power", &["sleep"]));
        delivery.hand(parting.revision);
        delivery.confirm(parting.revision);
        let told = parting.peers_told(&joined(&["tower", "gus"]));
        assert_eq!(
            told,
            PeersTold {
                acknowledged: 1,
                absent: 1,
                ..PeersTold::default()
            }
        );
        assert!(!told.all());
        assert!(parting.peers_told(&joined(&["tower"])).all());
    }

    #[test]
    fn a_peer_confirms_only_what_its_stream_sent() {
        let presence = ReplicaPresence::default();
        let mut delivery = presence.deliver(acknowledged_by("tower"));
        let parting = presence.publish_parting(list("power", &["sleep"]));
        delivery.confirm(PresenceRevision::new(u64::MAX));
        assert!(!parting.peers_told(&BTreeSet::new()).all());
        delivery.hand(parting.revision);
        delivery.confirm(parting.revision);
        delivery.confirm(PresenceRevision::default());
        assert!(
            parting.peers_told(&BTreeSet::new()).all(),
            "an older confirmation takes nothing back"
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
