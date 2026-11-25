//! The card on the owner's phone that shows what agents on every machine need from them, free of
//! names, prompts and output, and of any provider's terms.

mod budget;
mod state;

pub use budget::{PhoneCardBudget, PhoneCardCalls};
pub use state::{PhoneCardFailure, PhoneCardKeyProblem, PhoneCardState};

use crate::agents::{
    AgentActivity, AgentStatus, AgentThreadHistory, AgentsSnapshot,
    thread_zones::{LocalReviews, ThreadZones},
};

/// What agents need from their owner.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PhoneCardCounts {
    pub to_review: u32,
    pub waiting: u32,
    pub failed: u32,
}

impl PhoneCardCounts {
    /// The counts of `snapshot` joined with `history`. An agent its machine retries, or whose
    /// thread the owner closed, does not count as failed.
    #[must_use]
    pub fn new(snapshot: &AgentsSnapshot, history: Option<&AgentThreadHistory>) -> Self {
        let zones = ThreadZones::new(snapshot, history, &LocalReviews::default());
        let count_needing_owner = |matches: fn(&AgentStatus) -> bool| {
            count(
                zones
                    .needs_owner
                    .iter()
                    .filter(|agent| matches(agent.status))
                    .count(),
            )
        };
        Self {
            to_review: count(zones.counts().to_review),
            waiting: count_needing_owner(|agent| {
                matches!(agent.activity, AgentActivity::Waiting(_))
            }),
            failed: count_needing_owner(|agent| {
                matches!(agent.activity, AgentActivity::Errored(_)) && !agent.retrying
            }),
        }
    }

    /// Whether a count that needs the owner is higher than in `shown`.
    #[must_use]
    pub const fn needs_owner_more_than(self, shown: Self) -> bool {
        self.waiting > shown.waiting || self.failed > shown.failed
    }
}

fn count(agents: usize) -> u32 {
    u32::try_from(agents).unwrap_or(u32::MAX)
}

/// What the card's agents show at a moment: its counts, and whether any agent works.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PhoneCardObservation {
    pub counts: PhoneCardCounts,
    pub agents_work: bool,
}

impl PhoneCardObservation {
    #[must_use]
    pub fn new(snapshot: &AgentsSnapshot, history: Option<&AgentThreadHistory>) -> Self {
        Self {
            counts: PhoneCardCounts::new(snapshot, history),
            agents_work: snapshot
                .hosted_agents()
                .any(|agent| agent.status.is_working() || agent.status.retrying),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PhoneCardTileKind {
    ToReview,
    Waiting,
    Failed,
}

impl PhoneCardTileKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ToReview => "To review",
            Self::Waiting => "Waiting",
            Self::Failed => "Failed",
        }
    }

    const fn needs_owner(self) -> bool {
        matches!(self, Self::Waiting | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhoneCardTile {
    pub kind: PhoneCardTileKind,
    pub count: u32,
}

impl PhoneCardTile {
    const fn needs_owner(self) -> bool {
        self.kind.needs_owner() && self.count > 0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PhoneCardTone {
    Calm,
    /// An agent waits or has failed.
    NeedsOwner,
}

/// What the card shows: its tiles in order, those that need the owner first, and its tone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhoneCard {
    counts: PhoneCardCounts,
    tiles: [PhoneCardTile; 3],
}

impl PhoneCard {
    #[must_use]
    pub fn new(counts: PhoneCardCounts) -> Self {
        let mut tiles = [
            PhoneCardTile {
                kind: PhoneCardTileKind::ToReview,
                count: counts.to_review,
            },
            PhoneCardTile {
                kind: PhoneCardTileKind::Waiting,
                count: counts.waiting,
            },
            PhoneCardTile {
                kind: PhoneCardTileKind::Failed,
                count: counts.failed,
            },
        ];
        tiles.sort_by_key(|tile| !tile.needs_owner());
        Self { counts, tiles }
    }

    #[must_use]
    pub const fn counts(&self) -> PhoneCardCounts {
        self.counts
    }

    #[must_use]
    pub const fn tiles(&self) -> &[PhoneCardTile; 3] {
        &self.tiles
    }

    #[must_use]
    pub const fn tone(&self) -> PhoneCardTone {
        if self.tiles[0].needs_owner() {
            PhoneCardTone::NeedsOwner
        } else {
            PhoneCardTone::Calm
        }
    }
}

#[cfg(test)]
mod tests;
