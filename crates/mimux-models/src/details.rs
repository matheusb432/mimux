//! Shared urgency and age ranks for agent and app activity, with optional project grouping.

use std::cmp::Ordering;

use crate::{
    agents::{AgentSummaryState, AgentTime},
    apps::items::AppItemState,
};

/// How much an entry wants the user, most first.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DetailsUrgency {
    NeedsYou,
    ToReview,
    Working,
    Settled,
}

impl From<AppItemState> for DetailsUrgency {
    fn from(state: AppItemState) -> Self {
        match state {
            AppItemState::NeedsYou => Self::NeedsYou,
            AppItemState::Working => Self::Working,
            AppItemState::Done => Self::Settled,
        }
    }
}

impl From<AgentSummaryState> for DetailsUrgency {
    fn from(state: AgentSummaryState) -> Self {
        if state.needs_owner() {
            Self::NeedsYou
        } else if state.is_working() {
            Self::Working
        } else {
            Self::Settled
        }
    }
}

/// Where an entry falls within its project: by urgency, then what has waited or worked longest,
/// or settled most recently; entries without a time follow those with one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DetailsRank {
    pub urgency: DetailsUrgency,
    pub since: Option<AgentTime>,
}

impl Ord for DetailsRank {
    fn cmp(&self, other: &Self) -> Ordering {
        self.urgency
            .cmp(&other.urgency)
            .then_with(|| match (self.since, other.since) {
                (Some(own), Some(other)) => match self.urgency {
                    DetailsUrgency::NeedsYou | DetailsUrgency::Working => own.cmp(&other),
                    DetailsUrgency::ToReview | DetailsUrgency::Settled => other.cmp(&own),
                },
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
    }
}

impl PartialOrd for DetailsRank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A project's entries, or Other's without a project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetailsGroup<P, E> {
    pub project: Option<P>,
    pub entries: Vec<E>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(urgency: DetailsUrgency, minute: Option<i64>) -> DetailsRank {
        DetailsRank {
            urgency,
            since: minute.map(|minute| AgentTime::from_unix_micros(minute * 60_000_000)),
        }
    }

    #[test]
    fn ranks_put_the_longest_waiting_and_working_and_the_latest_settled_first() {
        use DetailsUrgency::{NeedsYou, Settled, Working};
        let mut ranked = [
            ("settled-untimed", rank(Settled, None)),
            ("settled-old", rank(Settled, Some(1))),
            ("settled-new", rank(Settled, Some(9))),
            ("working-new", rank(Working, Some(9))),
            ("working-old", rank(Working, Some(1))),
            ("waiting-untimed", rank(NeedsYou, None)),
            ("waiting-new", rank(NeedsYou, Some(9))),
            ("waiting-old", rank(NeedsYou, Some(1))),
        ];
        ranked.sort_by_key(|(_, rank)| *rank);
        assert_eq!(
            ranked.map(|(name, _)| name),
            [
                "waiting-old",
                "waiting-new",
                "waiting-untimed",
                "working-old",
                "working-new",
                "settled-new",
                "settled-old",
                "settled-untimed",
            ]
        );
    }

    #[test]
    fn agents_and_items_share_urgencies() {
        assert_eq!(
            DetailsUrgency::from(AgentSummaryState::Failed),
            DetailsUrgency::NeedsYou
        );
        assert_eq!(
            DetailsUrgency::from(AgentSummaryState::Delegating),
            DetailsUrgency::Working
        );
        assert_eq!(
            DetailsUrgency::from(AppItemState::Done),
            DetailsUrgency::Settled
        );
    }

    #[test]
    fn recent_first_ranks_distinguish_the_earliest_representable_timestamps() {
        for urgency in [DetailsUrgency::ToReview, DetailsUrgency::Settled] {
            let earliest = DetailsRank {
                urgency,
                since: Some(AgentTime::from_unix_micros(i64::MIN)),
            };
            let later = DetailsRank {
                urgency,
                since: Some(AgentTime::from_unix_micros(i64::MIN + 1)),
            };

            assert_ne!(earliest, later);
            assert!(later < earliest);
            assert_eq!(earliest.cmp(&later), Ordering::Greater);
        }
    }
}
