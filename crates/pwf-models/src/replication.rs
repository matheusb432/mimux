//! Values that name the boxes of a replication fleet and order their registry writes.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::change::BoxName;

/// A hybrid logical clock reading: Unix milliseconds in the high 48 bits and a counter that
/// orders writes within one millisecond in the low 16 bits. Zero marks rows that predate
/// replication.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HybridTimestamp(u64);

impl HybridTimestamp {
    pub const LEGACY: Self = Self(0);
    const LOGICAL_BITS: u32 = 16;

    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn is_legacy(self) -> bool {
        self.0 == 0
    }

    /// Returns the reading of a write made after this one at `wall_ms` Unix milliseconds.
    #[must_use]
    pub fn next(self, wall_ms: u64) -> Self {
        let physical = wall_ms.saturating_mul(1 << Self::LOGICAL_BITS);
        Self(self.0.saturating_add(1).max(physical))
    }
}

/// Orders replicated writes by clock reading, then by the box that wrote them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReplicaVersion {
    timestamp: HybridTimestamp,
    origin: Option<BoxName>,
}

impl ReplicaVersion {
    #[must_use]
    pub const fn new(timestamp: HybridTimestamp, origin: Option<BoxName>) -> Self {
        Self { timestamp, origin }
    }

    /// Versions a row that existed before its box recorded replication versions.
    #[must_use]
    pub const fn legacy() -> Self {
        Self::new(HybridTimestamp::LEGACY, None)
    }

    #[must_use]
    pub const fn timestamp(&self) -> HybridTimestamp {
        self.timestamp
    }

    #[must_use]
    pub fn origin(&self) -> Option<&BoxName> {
        self.origin.as_ref()
    }

    #[must_use]
    pub const fn is_legacy(&self) -> bool {
        self.timestamp.is_legacy()
    }

    #[must_use]
    pub fn into_parts(self) -> (HybridTimestamp, Option<BoxName>) {
        (self.timestamp, self.origin)
    }
}

/// Reports a replication configuration whose box and peers do not form a fleet.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReplicationConfigError {
    #[error("peer_socket_dir must be an absolute path")]
    RelativePeerSocketDir,
    #[error("peers names {0} more than once")]
    DuplicatePeer(BoxName),
    #[error("peers names this box, {0}")]
    SelfPeer(BoxName),
    #[error("peers names more than {} boxes", ReplicationConfig::PEERS_MAX)]
    TooManyPeers,
    #[error("seed_from names {0}, which is not one of the peers")]
    SeedNotPeer(BoxName),
}

/// One box's replication settings: its own name, where forwarded peer sockets appear, the peers
/// it pulls from, and the peer whose legacy rows replace its own until their first sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationConfig {
    box_name: BoxName,
    peer_socket_dir: PathBuf,
    peers: Vec<BoxName>,
    seed_from: Option<BoxName>,
}

impl ReplicationConfig {
    pub const PEERS_MAX: usize = 16;

    pub fn try_new(
        box_name: BoxName,
        peer_socket_dir: PathBuf,
        peers: Vec<BoxName>,
        seed_from: Option<BoxName>,
    ) -> Result<Self, ReplicationConfigError> {
        if !peer_socket_dir.is_absolute() {
            return Err(ReplicationConfigError::RelativePeerSocketDir);
        }
        if peers.len() > Self::PEERS_MAX {
            return Err(ReplicationConfigError::TooManyPeers);
        }
        let mut distinct = Vec::with_capacity(peers.len());
        for peer in peers {
            if peer == box_name {
                return Err(ReplicationConfigError::SelfPeer(peer));
            }
            if distinct.contains(&peer) {
                return Err(ReplicationConfigError::DuplicatePeer(peer));
            }
            distinct.push(peer);
        }
        if let Some(seed) = &seed_from
            && !distinct.contains(seed)
        {
            return Err(ReplicationConfigError::SeedNotPeer(seed.clone()));
        }
        Ok(Self {
            box_name,
            peer_socket_dir,
            peers: distinct,
            seed_from,
        })
    }

    #[must_use]
    pub fn box_name(&self) -> &BoxName {
        &self.box_name
    }

    #[must_use]
    pub fn peer_socket_dir(&self) -> &Path {
        &self.peer_socket_dir
    }

    /// Returns where the forward of `peer`'s server socket appears while it is connected.
    #[must_use]
    pub fn peer_socket_path(&self, peer: &BoxName) -> PathBuf {
        self.peer_socket_dir.join(peer.as_ref()).join("pwf.sock")
    }

    #[must_use]
    pub fn peers(&self) -> &[BoxName] {
        &self.peers
    }

    #[must_use]
    pub fn seed_from(&self) -> Option<&BoxName> {
        self.seed_from.as_ref()
    }

    /// Reports whether this box resolves shared-file conflicts at once: the fleet's first box by
    /// name does, and the others only act on conflicts it leaves unresolved.
    #[must_use]
    pub fn resolves_conflicts_first(&self) -> bool {
        self.peers.iter().all(|peer| self.box_name < *peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> BoxName {
        BoxName::try_new(raw).unwrap()
    }

    #[test]
    fn clock_readings_follow_both_the_previous_reading_and_the_wall_clock() {
        let start = HybridTimestamp::LEGACY.next(1_000);
        assert_eq!(start.get(), 1_000 << 16);
        assert_eq!(start.next(1_000).get(), (1_000 << 16) + 1);
        assert_eq!(start.next(999).get(), (1_000 << 16) + 1);
        assert_eq!(start.next(1_001).get(), 1_001 << 16);
        assert!(!start.is_legacy());
        assert_eq!(HybridTimestamp::new(u64::MAX).next(0).get(), u64::MAX);
    }

    #[test]
    fn versions_order_by_reading_then_box_and_legacy_rows_come_first() {
        let early = ReplicaVersion::new(HybridTimestamp::new(5), Some(name("gus")));
        let late = ReplicaVersion::new(HybridTimestamp::new(6), Some(name("desktop")));
        let tied = ReplicaVersion::new(HybridTimestamp::new(6), Some(name("gus")));
        assert!(ReplicaVersion::legacy() < early);
        assert!(early < late);
        assert!(late < tied);
        assert!(ReplicaVersion::legacy().is_legacy());
    }

    #[test]
    fn configuration_rejects_peers_that_do_not_form_a_fleet() {
        let directory = PathBuf::from("/run/user/1000/box-peers");
        let config = ReplicationConfig::try_new(
            name("gus"),
            directory.clone(),
            vec![name("desktop")],
            Some(name("desktop")),
        )
        .unwrap();
        assert_eq!(
            config.peer_socket_path(&name("desktop")),
            directory.join("desktop/pwf.sock")
        );
        assert!(!config.resolves_conflicts_first());
        let desktop =
            ReplicationConfig::try_new(name("desktop"), directory.clone(), vec![name("gus")], None)
                .unwrap();
        assert!(desktop.resolves_conflicts_first());

        for (peers, seed, expected) in [
            (
                vec![name("gus")],
                None,
                ReplicationConfigError::SelfPeer(name("gus")),
            ),
            (
                vec![name("desktop"), name("desktop")],
                None,
                ReplicationConfigError::DuplicatePeer(name("desktop")),
            ),
            (
                vec![name("desktop")],
                Some(name("laptop")),
                ReplicationConfigError::SeedNotPeer(name("laptop")),
            ),
        ] {
            assert_eq!(
                ReplicationConfig::try_new(name("gus"), directory.clone(), peers, seed),
                Err(expected)
            );
        }
        assert_eq!(
            ReplicationConfig::try_new(name("gus"), PathBuf::from("peers"), Vec::new(), None),
            Err(ReplicationConfigError::RelativePeerSocketDir)
        );
        let many = (0..=ReplicationConfig::PEERS_MAX)
            .map(|index| name(&format!("box{index}")))
            .collect();
        assert_eq!(
            ReplicationConfig::try_new(name("gus"), directory, many, None),
            Err(ReplicationConfigError::TooManyPeers)
        );
    }
}
