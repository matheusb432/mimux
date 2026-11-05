//! The Details screen's order, which every client shares: projects most urgent first, each
//! holding its agents and apps' items most urgent first, and Other last.

use std::cmp::Ordering;

use crate::{
    agents::{AgentSummaryState, AgentTime},
    apps::items::AppItemState,
};

/// How much an entry wants the user, most first.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DetailsUrgency {
    NeedsYou,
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
        let timed = |rank: &Self| {
            rank.since.map(|since| match rank.urgency {
                DetailsUrgency::NeedsYou | DetailsUrgency::Working => since.unix_micros(),
                DetailsUrgency::Settled => since.unix_micros().saturating_neg(),
            })
        };
        self.urgency
            .cmp(&other.urgency)
            .then_with(|| match (timed(self), timed(other)) {
                (Some(own), Some(other)) => own.cmp(&other),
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

/// Orders `groups`, given in Home's project order: groups without entries go, projects with
/// something more urgent come first, equals keep Home's order, and Other comes last. Each group's
/// entries order by `rank`, equals keeping their given order.
pub fn order_details<P, E>(
    mut groups: Vec<DetailsGroup<P, E>>,
    rank: impl Fn(&E) -> DetailsRank,
) -> Vec<DetailsGroup<P, E>> {
    groups.retain(|group| !group.entries.is_empty());
    for group in &mut groups {
        group.entries.sort_by_key(&rank);
    }
    groups.sort_by_key(|group| {
        (
            group.project.is_none(),
            group.entries.first().map(|entry| rank(entry).urgency),
        )
    });
    groups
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

    type Entry = (&'static str, DetailsRank);

    fn group(
        project: Option<&'static str>,
        entries: Vec<Entry>,
    ) -> DetailsGroup<&'static str, Entry> {
        DetailsGroup { project, entries }
    }

    fn names(
        groups: &[DetailsGroup<&'static str, Entry>],
    ) -> Vec<(Option<&'static str>, Vec<&'static str>)> {
        groups
            .iter()
            .map(|group| {
                (
                    group.project,
                    group.entries.iter().map(|(name, _)| *name).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn projects_order_most_urgent_first_keeping_homes_order_and_other_last() {
        use DetailsUrgency::{NeedsYou, Settled, Working};
        let ordered = order_details(
            vec![
                group(Some("quill"), vec![("q-done", rank(Settled, Some(1)))]),
                group(Some("empty"), Vec::new()),
                group(Some("lumen"), vec![("l-work", rank(Working, Some(5)))]),
                group(None, vec![("other-wait", rank(NeedsYou, Some(1)))]),
                group(
                    Some("atlas"),
                    vec![
                        ("a-work", rank(Working, Some(3))),
                        ("a-round", rank(NeedsYou, Some(13))),
                        ("a-agent", rank(NeedsYou, Some(1))),
                    ],
                ),
                group(Some("kestrel"), vec![("k-wait", rank(NeedsYou, None))]),
            ],
            |(_, rank)| *rank,
        );
        assert_eq!(
            names(&ordered),
            [
                (Some("atlas"), vec!["a-agent", "a-round", "a-work"]),
                (Some("kestrel"), vec!["k-wait"]),
                (Some("lumen"), vec!["l-work"]),
                (Some("quill"), vec!["q-done"]),
                (None, vec!["other-wait"]),
            ]
        );
    }

    #[test]
    fn entries_put_the_longest_waiting_and_working_and_the_latest_settled_first() {
        use DetailsUrgency::{NeedsYou, Settled, Working};
        let ordered = order_details(
            vec![group(
                Some("atlas"),
                vec![
                    ("settled-untimed", rank(Settled, None)),
                    ("settled-old", rank(Settled, Some(1))),
                    ("settled-new", rank(Settled, Some(9))),
                    ("working-new", rank(Working, Some(9))),
                    ("working-old", rank(Working, Some(1))),
                    ("waiting-untimed", rank(NeedsYou, None)),
                    ("waiting-new", rank(NeedsYou, Some(9))),
                    ("waiting-old", rank(NeedsYou, Some(1))),
                ],
            )],
            |(_, rank)| *rank,
        );
        assert_eq!(
            names(&ordered)[0].1,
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
}
