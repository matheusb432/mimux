//! Rebuilds one project's grouping from merged entries. Concurrent edits on two boxes can merge
//! into groups whose parent is missing, cyclic, or too deep, or into members of a removed group;
//! every box repairs them alike, so the written grouping is always a valid tree.

use std::collections::{BTreeMap, BTreeSet};

use pwf_models::{
    project::ProjectId,
    task::{TaskGroupName, TaskGroupPath},
};
use pwf_wire::replication::ReplicaEntries;

use super::{MergePlan, merged};
use crate::ports::task_groups::{ProjectGroupingRecords, TaskGroupRecord};

/// Returns the project's merged grouping and how many of its entries the repair changed.
pub(super) fn merged_records(
    project: &ProjectId,
    local: &ReplicaEntries,
    plan: &MergePlan,
) -> (ProjectGroupingRecords, usize) {
    let adopted = &plan.adopted;
    let dropped = &plan.dropped;
    let group_keys: BTreeSet<_> = local
        .task_groups
        .keys()
        .chain(adopted.task_groups.keys())
        .filter(|key| key.project == *project)
        .collect();
    let mut parents = BTreeMap::new();
    for key in group_keys {
        if let Some(group) = merged(
            key,
            &local.task_groups,
            &adopted.task_groups,
            &dropped.task_groups,
        ) {
            parents.insert(key.name.clone(), group.parent.clone());
        }
    }
    let mut repairs = repair_tree(&mut parents);

    let member_keys: BTreeSet<_> = local
        .task_group_members
        .keys()
        .chain(adopted.task_group_members.keys())
        .filter(|task| task.project_id() == project)
        .collect();
    let mut members = Vec::new();
    for task in member_keys {
        let Some(group) = merged(
            task,
            &local.task_group_members,
            &adopted.task_group_members,
            &dropped.task_group_members,
        ) else {
            continue;
        };
        if parents.contains_key(group) {
            members.push((task.clone(), group.clone()));
        } else {
            repairs += 1;
        }
    }

    let fold_keys: BTreeSet<_> = local
        .task_fold_choices
        .keys()
        .chain(adopted.task_fold_choices.keys())
        .filter(|task| task.project_id() == project)
        .collect();
    let fold_choices = fold_keys
        .into_iter()
        .filter_map(|task| {
            merged(
                task,
                &local.task_fold_choices,
                &adopted.task_fold_choices,
                &dropped.task_fold_choices,
            )
            .map(|choice| (task.clone(), *choice))
        })
        .collect();

    let records = ProjectGroupingRecords {
        groups: parents
            .into_iter()
            .map(|(name, parent)| TaskGroupRecord { name, parent })
            .collect(),
        members,
        fold_choices,
    };
    (records, repairs)
}

/// Makes `parents` a tree no deeper than [`TaskGroupPath::DEPTH_MAX`]: missing parents become
/// roots, each cycle detaches its first group by name, and groups below the limit move to the
/// root. Returns how many parents it changed.
fn repair_tree(parents: &mut BTreeMap<TaskGroupName, Option<TaskGroupName>>) -> usize {
    let names: Vec<TaskGroupName> = parents.keys().cloned().collect();
    let mut repairs = 0;
    for name in &names {
        if parents[name]
            .as_ref()
            .is_some_and(|parent| !parents.contains_key(parent))
        {
            parents.insert(name.clone(), None);
            repairs += 1;
        }
    }
    // Each repair detaches one group, so every group needs at most one.
    for _ in 0..names.len() {
        let Some(detached) = first_invalid_group(parents, &names) else {
            break;
        };
        parents.insert(detached, None);
        repairs += 1;
    }
    repairs
}

/// Finds the first group by name that lies on a cycle or below the depth limit, and returns the
/// group to detach: the cycle's first group by name, or the ancestor that becomes a root with
/// the group at the deepest allowed level.
fn first_invalid_group(
    parents: &BTreeMap<TaskGroupName, Option<TaskGroupName>>,
    names: &[TaskGroupName],
) -> Option<TaskGroupName> {
    for name in names {
        let mut chain = vec![name];
        let mut current = name;
        while let Some(Some(parent)) = parents.get(current) {
            if let Some(start) = chain.iter().position(|ancestor| *ancestor == parent) {
                return chain[start..].iter().min().map(|group| (*group).clone());
            }
            chain.push(parent);
            current = parent;
        }
        if chain.len() > TaskGroupPath::DEPTH_MAX {
            // Detaching the ancestor at the limit keeps the subtree below it whole.
            return Some(chain[TaskGroupPath::DEPTH_MAX - 1].clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::group::ProjectTaskGroups;

    fn name(raw: &str) -> TaskGroupName {
        raw.parse().unwrap()
    }

    fn tree(edges: &[(&str, Option<&str>)]) -> BTreeMap<TaskGroupName, Option<TaskGroupName>> {
        edges
            .iter()
            .map(|(group, parent)| (name(group), parent.map(name)))
            .collect()
    }

    fn assert_valid(parents: &BTreeMap<TaskGroupName, Option<TaskGroupName>>) {
        ProjectTaskGroups::try_new(
            parents
                .iter()
                .map(|(name, parent)| TaskGroupRecord {
                    name: name.clone(),
                    parent: parent.clone(),
                })
                .collect(),
        )
        .unwrap();
    }

    #[test]
    fn missing_parents_become_roots_and_cycles_detach_their_first_group() {
        let mut parents = tree(&[
            ("alpha", Some("beta")),
            ("beta", Some("alpha")),
            ("gamma", Some("removed")),
            ("delta", Some("gamma")),
        ]);
        assert_eq!(repair_tree(&mut parents), 2);
        assert_eq!(
            parents,
            tree(&[
                ("alpha", None),
                ("beta", Some("alpha")),
                ("gamma", None),
                ("delta", Some("gamma")),
            ])
        );
        assert_valid(&parents);
    }

    #[test]
    fn chains_deeper_than_the_limit_split_at_the_limit() {
        let names: Vec<String> = (0..=TaskGroupPath::DEPTH_MAX)
            .map(|level| format!("level_{level}"))
            .collect();
        let edges: Vec<(&str, Option<&str>)> = names
            .iter()
            .enumerate()
            .map(|(level, group)| {
                (
                    group.as_str(),
                    level.checked_sub(1).map(|parent| names[parent].as_str()),
                )
            })
            .collect();
        let mut parents = tree(&edges);
        assert_eq!(repair_tree(&mut parents), 1);
        assert_valid(&parents);
        assert_eq!(parents[&name("level_1")], None);
        assert_eq!(parents[&name("level_8")], Some(name("level_7")));
    }
}
