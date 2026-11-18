//! Reviews the grouping model's proposals for one project before applying the accepted ones.

use std::time::Instant;

use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskId},
};

use crate::keymap::Navigation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FoldProposal {
    pub task: TaskId,
    pub choice: FoldChoice,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GroupProposal {
    pub name: TaskGroupName,
    /// The parent of a group that does not exist yet.
    pub parent: Option<TaskGroupName>,
    pub existing: bool,
    pub members: Vec<TaskId>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Proposal {
    Group(GroupProposal),
    Fold(FoldProposal),
}

pub(super) struct ProposalItem {
    pub proposal: Proposal,
    pub accepted: bool,
}

/// Accepted proposals, applied together or not at all.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct GroupingDecision {
    pub project: ProjectId,
    pub groups: Vec<GroupProposal>,
    pub folds: Vec<FoldProposal>,
}

impl GroupingDecision {
    /// Counts the accepted groups and fold choices, such as `1 group and 2 fold choices`.
    pub fn counts(&self) -> String {
        let count = |count: usize, noun: &str| {
            format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
        };
        format!(
            "{} and {}",
            count(self.groups.len(), "group"),
            count(self.folds.len(), "fold choice"),
        )
    }

    pub fn summary(&self) -> String {
        format!("Applied {} in {}.", self.counts(), self.project)
    }
}

pub(super) struct GroupingReview {
    pub project: ProjectId,
    pub started: Instant,
    /// The proposals once the model answers; every one starts accepted, and nothing applies
    /// until the user confirms.
    pub items: Option<Vec<ProposalItem>>,
    pub selected: usize,
    /// Why the last proposal or apply failed.
    pub error: Option<String>,
}

impl GroupingReview {
    pub fn new(project: ProjectId) -> Self {
        Self {
            project,
            started: Instant::now(),
            items: None,
            selected: 0,
            error: None,
        }
    }

    /// Lists group proposals before fold choices.
    pub fn proposed(&mut self, mut proposals: Vec<Proposal>) {
        proposals.sort_by_key(|proposal| matches!(proposal, Proposal::Fold(_)));
        self.items = Some(
            proposals
                .into_iter()
                .map(|proposal| ProposalItem {
                    proposal,
                    accepted: true,
                })
                .collect(),
        );
        self.selected = 0;
        self.error = None;
    }

    pub fn toggle(&mut self) {
        if let Some(item) = self
            .items
            .as_mut()
            .and_then(|items| items.get_mut(self.selected))
        {
            item.accepted = !item.accepted;
        }
    }

    pub fn navigate(&mut self, navigation: Navigation) {
        let last = self.items.as_ref().map_or(0, Vec::len).saturating_sub(1);
        self.selected = match navigation {
            Navigation::Up => self.selected.saturating_sub(1),
            Navigation::Down => self.selected.saturating_add(1).min(last),
            Navigation::PageUp => self.selected.saturating_sub(5),
            Navigation::PageDown => self.selected.saturating_add(5).min(last),
            Navigation::First => 0,
            Navigation::Last => last,
            Navigation::Left | Navigation::Right => self.selected,
        };
    }

    pub fn accepted_count(&self) -> usize {
        self.items
            .iter()
            .flatten()
            .filter(|item| item.accepted)
            .count()
    }

    /// The accepted proposals; `None` until at least one is accepted.
    pub fn decision(&self) -> Option<GroupingDecision> {
        let mut decision = GroupingDecision {
            project: self.project.clone(),
            groups: Vec::new(),
            folds: Vec::new(),
        };
        for item in self.items.iter().flatten().filter(|item| item.accepted) {
            match &item.proposal {
                Proposal::Group(group) => decision.groups.push(group.clone()),
                Proposal::Fold(fold) => decision.folds.push(fold.clone()),
            }
        }
        (!decision.groups.is_empty() || !decision.folds.is_empty()).then_some(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold(raw: &str) -> Proposal {
        Proposal::Fold(FoldProposal {
            task: raw.parse().unwrap(),
            choice: FoldChoice::Followup,
            reason: "continues its blocker".into(),
        })
    }

    #[test]
    fn proposals_start_accepted_and_apply_only_what_stays_accepted() {
        let group = Proposal::Group(GroupProposal {
            name: TaskGroupName::try_new("release_prep").unwrap(),
            parent: None,
            existing: false,
            members: vec!["foo1".parse().unwrap(), "foo2".parse().unwrap()],
            reason: "ship together".into(),
        });
        let mut review = GroupingReview::new("FOO".parse().unwrap());
        assert!(review.decision().is_none());
        review.proposed(vec![fold("foo3"), group.clone(), fold("foo4")]);
        assert!(matches!(
            review.items.as_ref().unwrap()[0].proposal,
            Proposal::Group(_)
        ));
        assert_eq!(review.accepted_count(), 3);
        review.navigate(Navigation::Last);
        review.toggle();
        let decision = review.decision().unwrap();
        assert_eq!(decision.groups.len(), 1);
        assert_eq!(decision.folds.len(), 1);
        assert_eq!(
            decision.summary(),
            "Applied 1 group and 1 fold choice in FOO."
        );
        for navigation in [Navigation::First, Navigation::Down] {
            review.navigate(navigation);
            review.toggle();
        }
        assert!(review.decision().is_none());
        assert_eq!(review.accepted_count(), 0);
    }
}
