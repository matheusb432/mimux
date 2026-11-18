//! Plans how a peer's replicated state merges into this box's: which writes win, which legacy
//! rows a seed peer replaces, and what the registry tables must hold afterwards.

use std::collections::{BTreeMap, BTreeSet};

use pwf_models::project::{ProjectId, ProjectLanding};
use pwf_wire::replication::{ProjectReplica, ReplicaEntries, ReplicaState, Versioned};

use crate::ports::task_groups::ProjectGroupingRecords;

mod grouping;

/// The registry changes one merge applies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergePlan {
    /// Peer writes that win; they replace this box's entries.
    pub adopted: ReplicaEntries,
    /// Legacy entries the seed peer does not have; they are removed without a tombstone.
    pub dropped: DroppedEntries,
    /// Project rows to write, or to delete when `None`.
    pub projects: BTreeMap<ProjectId, Option<PlannedProject>>,
    /// The complete grouping to write for each project whose grouping changed.
    pub groupings: BTreeMap<ProjectId, ProjectGroupingRecords>,
    /// Allocation counters the peer has advanced further.
    pub task_sequences: BTreeMap<ProjectId, u16>,
    /// Peer projects left out because they would share a title or task directory with another
    /// project; the next pull retries them.
    pub rejected_projects: Vec<RejectedProject>,
    /// Groups whose stored parent was missing, cyclic, or too deep, plus members of missing
    /// groups, which the written groupings correct.
    pub repairs: usize,
}

/// A project row as the merged entries describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedProject {
    pub fields: ProjectReplica,
    pub paused: bool,
    pub snapshot_enabled: bool,
    pub landing: ProjectLanding,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DroppedEntries {
    pub projects: BTreeSet<ProjectId>,
    pub project_pauses: BTreeSet<ProjectId>,
    pub project_snapshots: BTreeSet<ProjectId>,
    pub project_landings: BTreeSet<ProjectId>,
    pub task_groups: BTreeSet<pwf_wire::replication::TaskGroupKey>,
    pub task_group_members: BTreeSet<pwf_models::task::TaskId>,
    pub task_fold_choices: BTreeSet<pwf_models::task::TaskId>,
}

impl DroppedEntries {
    #[must_use]
    pub fn len(&self) -> usize {
        self.projects.len()
            + self.project_pauses.len()
            + self.project_snapshots.len()
            + self.project_landings.len()
            + self.task_groups.len()
            + self.task_group_members.len()
            + self.task_fold_choices.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Names the project a peer project would collide with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectCollision {
    Title { other: ProjectId },
    TasksPath { other: ProjectId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedProject {
    pub id: ProjectId,
    pub collision: ProjectCollision,
}

/// What one merge changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeOutcome {
    pub adopted: usize,
    pub dropped: usize,
    pub raised_task_sequences: usize,
    pub rejected_projects: Vec<RejectedProject>,
    pub repairs: usize,
    /// Project rows or groupings were written, so registry readers must reload.
    pub registry_changed: bool,
    /// This merge replaced legacy rows with the seed peer's.
    pub seeded: bool,
    /// This merge completed the first sync from the peer.
    pub first_sync: bool,
}

/// Plans the merge of `peer` into this box's `local` entries and initialized allocation counters.
///
/// A peer that still waits for its own seed has unauthoritative legacy rows, which are ignored.
/// While `seeding`, this box's legacy rows lose to the peer's, whatever their version, and are
/// dropped when the peer lacks them; versioned rows always merge last-writer-wins.
#[must_use]
pub fn plan(
    local: &ReplicaEntries,
    local_task_sequences: &BTreeMap<ProjectId, u16>,
    peer: &ReplicaState,
    seeding: bool,
) -> MergePlan {
    let rule = Rule {
        ignore_peer_legacy: peer.seed_pending,
        seeding: seeding && !peer.seed_pending,
    };
    let remote = &peer.entries;
    let mut plan = MergePlan::default();
    rule.decide(
        &local.projects,
        &remote.projects,
        &mut plan.adopted.projects,
        &mut plan.dropped.projects,
    );
    rule.decide(
        &local.project_pauses,
        &remote.project_pauses,
        &mut plan.adopted.project_pauses,
        &mut plan.dropped.project_pauses,
    );
    rule.decide(
        &local.project_snapshots,
        &remote.project_snapshots,
        &mut plan.adopted.project_snapshots,
        &mut plan.dropped.project_snapshots,
    );
    rule.decide(
        &local.project_landings,
        &remote.project_landings,
        &mut plan.adopted.project_landings,
        &mut plan.dropped.project_landings,
    );
    rule.decide(
        &local.task_groups,
        &remote.task_groups,
        &mut plan.adopted.task_groups,
        &mut plan.dropped.task_groups,
    );
    rule.decide(
        &local.task_group_members,
        &remote.task_group_members,
        &mut plan.adopted.task_group_members,
        &mut plan.dropped.task_group_members,
    );
    rule.decide(
        &local.task_fold_choices,
        &remote.task_fold_choices,
        &mut plan.adopted.task_fold_choices,
        &mut plan.dropped.task_fold_choices,
    );
    plan.rejected_projects = reject_colliding_projects(local, &mut plan);
    let live: BTreeSet<ProjectId> = local
        .projects
        .keys()
        .chain(plan.adopted.projects.keys())
        .filter(|id| {
            merged(
                *id,
                &local.projects,
                &plan.adopted.projects,
                &plan.dropped.projects,
            )
            .is_some()
        })
        .cloned()
        .collect();
    // Settings and grouping rows belong to their project, so their values wait until the
    // project exists here; removals need no row and apply at once.
    plan.adopted
        .project_pauses
        .retain(|id, entry| entry.value.is_none() || live.contains(id));
    plan.adopted
        .project_snapshots
        .retain(|id, entry| entry.value.is_none() || live.contains(id));
    plan.adopted
        .project_landings
        .retain(|id, entry| entry.value.is_none() || live.contains(id));
    plan.adopted
        .task_groups
        .retain(|key, entry| entry.value.is_none() || live.contains(&key.project));
    plan.adopted
        .task_group_members
        .retain(|task, entry| entry.value.is_none() || live.contains(task.project_id()));
    plan.adopted
        .task_fold_choices
        .retain(|task, entry| entry.value.is_none() || live.contains(task.project_id()));
    plan.projects = planned_projects(local, &plan);
    let regrouped = grouping_projects(&plan, &live);
    for project in regrouped {
        let (records, repairs) = grouping::merged_records(&project, local, &plan);
        plan.repairs += repairs;
        plan.groupings.insert(project, records);
    }
    for (project, number) in &peer.task_sequences {
        if live.contains(project)
            && local_task_sequences
                .get(project)
                .is_none_or(|current| current < number)
        {
            plan.task_sequences.insert(project.clone(), *number);
        }
    }
    plan
}

#[derive(Debug, Clone, Copy)]
struct Rule {
    ignore_peer_legacy: bool,
    seeding: bool,
}

impl Rule {
    fn decide<K: Ord + Clone, V: Ord + Clone>(
        self,
        local: &BTreeMap<K, Versioned<V>>,
        remote: &BTreeMap<K, Versioned<V>>,
        adopted: &mut BTreeMap<K, Versioned<V>>,
        dropped: &mut BTreeSet<K>,
    ) {
        for (key, theirs) in remote {
            if self.ignore_peer_legacy && theirs.version.is_legacy() {
                continue;
            }
            let adopt = match local.get(key) {
                None => true,
                Some(ours) if self.seeding && ours.version.is_legacy() => ours != theirs,
                Some(ours) => theirs.supersedes(ours),
            };
            if adopt {
                adopted.insert(key.clone(), theirs.clone());
            }
        }
        if self.seeding {
            dropped.extend(
                local
                    .iter()
                    .filter(|(key, ours)| ours.version.is_legacy() && !remote.contains_key(*key))
                    .map(|(key, _)| key.clone()),
            );
        }
    }
}

fn merged<'entries, K: Ord, V>(
    key: &K,
    local: &'entries BTreeMap<K, Versioned<V>>,
    adopted: &'entries BTreeMap<K, Versioned<V>>,
    dropped: &BTreeSet<K>,
) -> Option<&'entries V> {
    if dropped.contains(key) {
        return None;
    }
    adopted
        .get(key)
        .or_else(|| local.get(key))
        .and_then(|entry| entry.value.as_ref())
}

/// Leaves out adopted projects that would share a title, compared without ASCII case, or a task
/// directory with another project. A collision between two adopted projects keeps the later
/// write, so every box that sees both resolves it alike.
fn reject_colliding_projects(local: &ReplicaEntries, plan: &mut MergePlan) -> Vec<RejectedProject> {
    let mut rejected = Vec::new();
    // Each pass rejects one adopted project, so the loop ends within that many passes.
    for _ in 0..=plan.adopted.projects.len() {
        let Some(rejection) = first_collision(local, plan) else {
            break;
        };
        plan.adopted.projects.remove(&rejection.id);
        rejected.push(rejection);
    }
    rejected
}

fn first_collision(local: &ReplicaEntries, plan: &MergePlan) -> Option<RejectedProject> {
    let mut titles: BTreeMap<String, &ProjectId> = BTreeMap::new();
    let mut paths: BTreeMap<&str, &ProjectId> = BTreeMap::new();
    let ids: BTreeSet<&ProjectId> = local
        .projects
        .keys()
        .chain(plan.adopted.projects.keys())
        .collect();
    for id in ids {
        let Some(project) = merged(
            id,
            &local.projects,
            &plan.adopted.projects,
            &plan.dropped.projects,
        ) else {
            continue;
        };
        let title = project.title.as_ref().to_ascii_lowercase();
        if let Some(other) = titles.insert(title, id)
            && let Some(rejected) =
                loser(plan, id, other, |other| ProjectCollision::Title { other })
        {
            return Some(rejected);
        }
        if let Some(other) = paths.insert(project.tasks.path().as_ref(), id)
            && let Some(rejected) = loser(plan, id, other, |other| ProjectCollision::TasksPath {
                other,
            })
        {
            return Some(rejected);
        }
    }
    None
}

/// Rejects the adopted side of a collision, or the earlier write when both are adopted. Local
/// projects never collide with each other, because the registry's constraints prevent it.
fn loser(
    plan: &MergePlan,
    first: &ProjectId,
    second: &ProjectId,
    collision: impl Fn(ProjectId) -> ProjectCollision,
) -> Option<RejectedProject> {
    let version = |id: &ProjectId| plan.adopted.projects.get(id).map(|entry| &entry.version);
    let (rejected, kept) = match (version(first), version(second)) {
        (None, None) => return None,
        (Some(_), None) => (first, second),
        (None, Some(_)) => (second, first),
        (Some(first_version), Some(second_version)) => {
            if (first_version, first) < (second_version, second) {
                (first, second)
            } else {
                (second, first)
            }
        }
    };
    Some(RejectedProject {
        id: rejected.clone(),
        collision: collision(kept.clone()),
    })
}

/// Rows for every project whose fields or settings changed; removed projects map to `None`.
fn planned_projects(
    local: &ReplicaEntries,
    plan: &MergePlan,
) -> BTreeMap<ProjectId, Option<PlannedProject>> {
    let (adopted, dropped) = (&plan.adopted, &plan.dropped);
    let removable: BTreeSet<&ProjectId> =
        adopted.projects.keys().chain(&dropped.projects).collect();
    let changed: BTreeSet<&ProjectId> = removable
        .iter()
        .copied()
        .chain(adopted.project_pauses.keys())
        .chain(&dropped.project_pauses)
        .chain(adopted.project_snapshots.keys())
        .chain(&dropped.project_snapshots)
        .chain(adopted.project_landings.keys())
        .chain(&dropped.project_landings)
        .collect();
    let mut projects = BTreeMap::new();
    for id in changed {
        let Some(fields) = merged(id, &local.projects, &adopted.projects, &dropped.projects) else {
            if removable.contains(id) {
                projects.insert(id.clone(), None);
            }
            continue;
        };
        let paused = merged(
            id,
            &local.project_pauses,
            &adopted.project_pauses,
            &dropped.project_pauses,
        );
        let snapshot_enabled = merged(
            id,
            &local.project_snapshots,
            &adopted.project_snapshots,
            &dropped.project_snapshots,
        );
        let landing = merged(
            id,
            &local.project_landings,
            &adopted.project_landings,
            &dropped.project_landings,
        );
        projects.insert(
            id.clone(),
            Some(PlannedProject {
                fields: fields.clone(),
                paused: paused.copied().unwrap_or(false),
                snapshot_enabled: snapshot_enabled.copied().unwrap_or(false),
                landing: landing.cloned().unwrap_or_default(),
            }),
        );
    }
    projects
}

/// Live projects whose grouping entries changed, or whose row this merge writes, which also
/// covers projects that become present here.
fn grouping_projects(plan: &MergePlan, live: &BTreeSet<ProjectId>) -> BTreeSet<ProjectId> {
    let adopted = &plan.adopted;
    let dropped = &plan.dropped;
    adopted
        .task_groups
        .keys()
        .chain(&dropped.task_groups)
        .map(|key| &key.project)
        .chain(
            adopted
                .task_group_members
                .keys()
                .chain(&dropped.task_group_members)
                .chain(adopted.task_fold_choices.keys())
                .chain(&dropped.task_fold_choices)
                .map(pwf_models::task::TaskId::project_id),
        )
        .chain(plan.projects.keys())
        .filter(|project| live.contains(*project))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests;
