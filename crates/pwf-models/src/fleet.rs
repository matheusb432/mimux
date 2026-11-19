//! The boxes this box replicates with: its own name and its peers', which pick the box that
//! resolves shared-file conflicts first and the boxes landing fast-forwards.

use thiserror::Error;

use crate::change::BoxName;

/// Reports a box and peers that do not form a fleet.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FleetError {
    #[error("peers names {0} more than once")]
    DuplicatePeer(BoxName),
    #[error("peers names this box, {0}")]
    SelfPeer(BoxName),
    #[error("peers names more than {} boxes", Fleet::PEERS_MAX)]
    TooManyPeers,
}

/// This box's name and the peers it replicates with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    box_name: BoxName,
    peers: Vec<BoxName>,
}

impl Fleet {
    pub const PEERS_MAX: usize = 16;

    pub fn try_new(box_name: BoxName, peers: Vec<BoxName>) -> Result<Self, FleetError> {
        if peers.len() > Self::PEERS_MAX {
            return Err(FleetError::TooManyPeers);
        }
        let mut distinct = Vec::with_capacity(peers.len());
        for peer in peers {
            if peer == box_name {
                return Err(FleetError::SelfPeer(peer));
            }
            if distinct.contains(&peer) {
                return Err(FleetError::DuplicatePeer(peer));
            }
            distinct.push(peer);
        }
        Ok(Self {
            box_name,
            peers: distinct,
        })
    }

    /// A box that replicates with nobody.
    #[must_use]
    pub const fn standalone(box_name: BoxName) -> Self {
        Self {
            box_name,
            peers: Vec::new(),
        }
    }

    #[must_use]
    pub fn box_name(&self) -> &BoxName {
        &self.box_name
    }

    #[must_use]
    pub fn peers(&self) -> &[BoxName] {
        &self.peers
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
    fn the_first_box_by_name_resolves_conflicts_first() {
        let gus = Fleet::try_new(name("gus"), vec![name("desktop")]).unwrap();
        assert!(!gus.resolves_conflicts_first());
        let desktop = Fleet::try_new(name("desktop"), vec![name("gus")]).unwrap();
        assert!(desktop.resolves_conflicts_first());
        assert!(Fleet::standalone(name("gus")).resolves_conflicts_first());
    }

    #[test]
    fn peers_that_do_not_form_a_fleet_are_rejected() {
        assert_eq!(
            Fleet::try_new(name("gus"), vec![name("gus")]),
            Err(FleetError::SelfPeer(name("gus")))
        );
        assert_eq!(
            Fleet::try_new(name("gus"), vec![name("desktop"), name("desktop")]),
            Err(FleetError::DuplicatePeer(name("desktop")))
        );
        let many = (0..=Fleet::PEERS_MAX)
            .map(|index| name(&format!("box{index}")))
            .collect();
        assert_eq!(
            Fleet::try_new(name("gus"), many),
            Err(FleetError::TooManyPeers)
        );
    }
}
