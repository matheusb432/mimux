//! Owns task groups: named per-project containers, group membership, and fold choices.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskGroupPath, TaskId},
};

use crate::ports::task_groups::{
    ProjectGroupingRecords, TaskGroupChange, TaskGroupRecord, TaskGroupStore, TaskGroupStoreError,
};

pub mod apply_task_grouping;
pub mod delete_task_group;
pub mod list_task_groups;
pub mod propose_task_grouping;
pub mod repair_group_tree;
pub mod update_task_group;

/// Reports stored groups that do not form a tree within the nesting limit.
#[derive(Debug, thiserror::Error)]
pub enum TaskGroupTreeError {
    #[error("stored group {group} names missing parent {parent}")]
    MissingParent {
        group: TaskGroupName,
        parent: TaskGroupName,
    },
    #[error("stored group {group} is its own ancestor")]
    Cycle { group: TaskGroupName },
    #[error(
        "stored group {group} nests deeper than {} groups",
        TaskGroupPath::DEPTH_MAX
    )]
    TooDeep { group: TaskGroupName },
}

/// Reports a group path that names no group or contradicts the stored ancestry.
#[derive(Debug, thiserror::Error)]
pub enum ResolveTaskGroupError {
    #[error("unknown group {name}")]
    Unknown { name: TaskGroupName },
    #[error("group {group} is not inside {expected}; its path is {actual}")]
    ParentMismatch {
        group: TaskGroupName,
        expected: TaskGroupName,
        actual: Box<TaskGroupPath>,
    },
    #[error(
        "group {group} would nest deeper than {} groups",
        TaskGroupPath::DEPTH_MAX
    )]
    TooDeep { group: TaskGroupName },
}

/// One project's groups, validated as a tree no deeper than [`TaskGroupPath::DEPTH_MAX`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectTaskGroups {
    parents: BTreeMap<TaskGroupName, Option<TaskGroupName>>,
}

impl ProjectTaskGroups {
    pub fn try_new(records: Vec<TaskGroupRecord>) -> Result<Self, TaskGroupTreeError> {
        let parents: BTreeMap<_, _> = records
            .into_iter()
            .map(|record| (record.name, record.parent))
            .collect();
        for group in parents.keys() {
            validate_ancestry(&parents, group)?;
        }
        Ok(Self { parents })
    }

    #[must_use]
    pub fn contains(&self, name: &TaskGroupName) -> bool {
        self.parents.contains_key(name)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    #[must_use]
    pub fn parent(&self, name: &TaskGroupName) -> Option<&TaskGroupName> {
        self.parents.get(name)?.as_ref()
    }

    /// Group names in name order.
    pub fn names(&self) -> impl Iterator<Item = &TaskGroupName> {
        self.parents.keys()
    }

    /// The direct subgroups of `parent`, or the root groups, in name order.
    pub fn children<'a>(
        &'a self,
        parent: Option<&'a TaskGroupName>,
    ) -> impl Iterator<Item = &'a TaskGroupName> {
        self.parents
            .iter()
            .filter(move |(_, candidate)| candidate.as_ref() == parent)
            .map(|(name, _)| name)
    }

    /// The group's ancestry from its root group, or `None` for an unknown group.
    #[must_use]
    pub fn path(&self, name: &TaskGroupName) -> Option<TaskGroupPath> {
        let mut ancestor = self.parents.get(name)?.as_ref();
        let mut names = vec![name.clone()];
        while let Some(current) = ancestor {
            names.push(current.clone());
            ancestor = self.parent(current);
        }
        names.reverse();
        TaskGroupPath::try_new(names).ok()
    }

    /// Nesting level of a known group, one for root groups.
    #[must_use]
    pub fn depth(&self, name: &TaskGroupName) -> usize {
        self.path(name).map_or(0, |path| path.depth())
    }

    /// Levels in the subtree rooted at `name`, one for a group without subgroups.
    #[must_use]
    pub fn height(&self, name: &TaskGroupName) -> usize {
        1 + self
            .children(Some(name))
            .map(|child| self.height(child))
            .max()
            .unwrap_or(0)
    }

    /// Whether `ancestor` is `name` or one of its ancestors.
    #[must_use]
    pub fn is_within(&self, name: &TaskGroupName, ancestor: &TaskGroupName) -> bool {
        let mut current = Some(name);
        while let Some(group) = current {
            if group == ancestor {
                return true;
            }
            current = self.parent(group);
        }
        false
    }

    /// The group `name` and every group nested inside it.
    #[must_use]
    pub fn subtree(&self, name: &TaskGroupName) -> BTreeSet<TaskGroupName> {
        self.names()
            .filter(|candidate| self.is_within(candidate, name))
            .cloned()
            .collect()
    }

    /// Resolves an existing group, checking every parent the path asserts.
    pub fn resolve(&self, path: &TaskGroupPath) -> Result<TaskGroupName, ResolveTaskGroupError> {
        let mut previous: Option<&TaskGroupName> = None;
        for name in path.names() {
            if !self.contains(name) {
                return Err(ResolveTaskGroupError::Unknown { name: name.clone() });
            }
            self.check_parent(name, previous)?;
            previous = Some(name);
        }
        Ok(path.leaf().clone())
    }

    /// Plans the creations a path assignment needs: existing groups must match the asserted
    /// ancestry, and missing ones are created under the preceding path segment.
    pub fn plan_assignment(
        &self,
        path: &TaskGroupPath,
    ) -> Result<TaskGroupAssignment, ResolveTaskGroupError> {
        let mut previous: Option<(&TaskGroupName, TaskGroupPath)> = None;
        let mut changes = Vec::new();
        let mut created = Vec::new();
        for name in path.names() {
            let current = if self.contains(name) {
                self.check_parent(name, previous.as_ref().map(|(name, _)| *name))?;
                self.path(name)
                    .ok_or_else(|| ResolveTaskGroupError::Unknown { name: name.clone() })?
            } else {
                let mut names: Vec<TaskGroupName> = previous
                    .as_ref()
                    .map_or_default(|(_, path)| path.names().cloned().collect());
                names.push(name.clone());
                let created_path =
                    TaskGroupPath::try_new(names).map_err(|_| ResolveTaskGroupError::TooDeep {
                        group: name.clone(),
                    })?;
                changes.push(TaskGroupChange::Create {
                    name: name.clone(),
                    parent: previous.as_ref().map(|(name, _)| (*name).clone()),
                });
                created.push(created_path.clone());
                created_path
            };
            previous = Some((name, current));
        }
        Ok(TaskGroupAssignment {
            group: path.leaf().clone(),
            changes,
            created,
        })
    }

    fn check_parent(
        &self,
        name: &TaskGroupName,
        expected: Option<&TaskGroupName>,
    ) -> Result<(), ResolveTaskGroupError> {
        let Some(expected) = expected else {
            return Ok(());
        };
        if self.parent(name) == Some(expected) {
            return Ok(());
        }
        Err(ResolveTaskGroupError::ParentMismatch {
            group: name.clone(),
            expected: expected.clone(),
            actual: Box::new(
                self.path(name)
                    .unwrap_or_else(|| TaskGroupPath::from_name(name.clone())),
            ),
        })
    }
}

/// Walks a group's ancestors, rejecting cycles, missing parents, and excess depth.
fn validate_ancestry(
    parents: &BTreeMap<TaskGroupName, Option<TaskGroupName>>,
    group: &TaskGroupName,
) -> Result<(), TaskGroupTreeError> {
    let mut ancestor = parents.get(group).and_then(Option::as_ref);
    let mut chain = vec![group];
    while let Some(current) = ancestor {
        if chain.contains(&current) {
            return Err(TaskGroupTreeError::Cycle {
                group: current.clone(),
            });
        }
        chain.push(current);
        if chain.len() > TaskGroupPath::DEPTH_MAX {
            return Err(TaskGroupTreeError::TooDeep {
                group: group.clone(),
            });
        }
        ancestor = parents
            .get(current)
            .ok_or_else(|| TaskGroupTreeError::MissingParent {
                group: group.clone(),
                parent: current.clone(),
            })?
            .as_ref();
    }
    Ok(())
}

/// The group a task joins and the groups created on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGroupAssignment {
    pub group: TaskGroupName,
    /// Creations in root-first order.
    pub changes: Vec<TaskGroupChange>,
    pub created: Vec<TaskGroupPath>,
}

/// One project's groups with the membership and fold choice of each task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectTaskGrouping {
    groups: ProjectTaskGroups,
    members: HashMap<TaskId, TaskGroupName>,
    fold_choices: HashMap<TaskId, FoldChoice>,
}

impl ProjectTaskGrouping {
    pub fn try_new(records: ProjectGroupingRecords) -> Result<Self, TaskGroupTreeError> {
        Ok(Self {
            groups: ProjectTaskGroups::try_new(records.groups)?,
            members: records.members.into_iter().collect(),
            fold_choices: records.fold_choices.into_iter().collect(),
        })
    }

    #[must_use]
    pub fn groups(&self) -> &ProjectTaskGroups {
        &self.groups
    }

    #[must_use]
    pub fn group_of(&self, task: &TaskId) -> Option<&TaskGroupName> {
        self.members.get(task)
    }

    #[must_use]
    pub fn group_path_of(&self, task: &TaskId) -> Option<TaskGroupPath> {
        self.groups.path(self.group_of(task)?)
    }

    #[must_use]
    pub fn fold_choice(&self, task: &TaskId) -> Option<FoldChoice> {
        self.fold_choices.get(task).copied()
    }
}

/// Reports an unreadable or invalid stored grouping.
#[derive(Debug, thiserror::Error)]
pub enum ReadTaskGroupingError {
    #[error(transparent)]
    Store(#[from] TaskGroupStoreError),
    #[error("project {project} has invalid task groups: {source}")]
    Tree {
        project: ProjectId,
        #[source]
        source: TaskGroupTreeError,
    },
}

/// Reads and validates the grouping of each project.
pub(crate) async fn read_grouping(
    groups: &impl TaskGroupStore,
    projects: &BTreeSet<ProjectId>,
) -> Result<BTreeMap<ProjectId, ProjectTaskGrouping>, ReadTaskGroupingError> {
    groups
        .read_task_grouping(projects)
        .await?
        .into_iter()
        .map(|(project, records)| {
            ProjectTaskGrouping::try_new(records)
                .map(|grouping| (project.clone(), grouping))
                .map_err(|source| ReadTaskGroupingError::Tree { project, source })
        })
        .collect()
}

/// Reads and validates one project's grouping.
pub(crate) async fn read_project_grouping(
    groups: &impl TaskGroupStore,
    project: &ProjectId,
) -> Result<ProjectTaskGrouping, ReadTaskGroupingError> {
    Ok(read_grouping(groups, &BTreeSet::from([project.clone()]))
        .await?
        .remove(project)
        .unwrap_or_default())
}

pub(super) struct TaskGrouping {
    pub(super) group: Option<TaskGroupPath>,
    pub(super) fold_choice: Option<FoldChoice>,
}

pub(super) async fn read_task_grouping_for_task(
    groups: &impl TaskGroupStore,
    task: &TaskId,
) -> Result<TaskGrouping, ReadTaskGroupingError> {
    let records = groups.read_task_grouping_for_task(task).await?;
    let tree = ProjectTaskGroups::try_new(records.groups).map_err(|source| {
        ReadTaskGroupingError::Tree {
            project: task.project_id().clone(),
            source,
        }
    })?;
    Ok(TaskGrouping {
        group: records.group.as_ref().and_then(|name| tree.path(name)),
        fold_choice: records.fold_choice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> TaskGroupName {
        TaskGroupName::try_new(raw).unwrap()
    }

    fn path(raw: &str) -> TaskGroupPath {
        raw.parse().unwrap()
    }

    fn groups(edges: &[(&str, Option<&str>)]) -> Result<ProjectTaskGroups, TaskGroupTreeError> {
        ProjectTaskGroups::try_new(
            edges
                .iter()
                .map(|(group, parent)| TaskGroupRecord {
                    name: name(group),
                    parent: parent.map(name),
                })
                .collect(),
        )
    }

    #[test]
    fn stored_trees_reject_cycles_missing_parents_and_excess_depth() {
        assert!(matches!(
            groups(&[("a", Some("b")), ("b", Some("a"))]),
            Err(TaskGroupTreeError::Cycle { .. })
        ));
        assert!(matches!(
            groups(&[("a", Some("b")), ("b", Some("c")), ("c", Some("b"))]),
            Err(TaskGroupTreeError::Cycle { group }) if group == name("b")
        ));
        assert!(matches!(
            groups(&[("a", Some("missing"))]),
            Err(TaskGroupTreeError::MissingParent { .. })
        ));
        let chain: Vec<(String, Option<String>)> = (0..=TaskGroupPath::DEPTH_MAX)
            .map(|index| {
                (
                    format!("g{index}"),
                    index.checked_sub(1).map(|parent| format!("g{parent}")),
                )
            })
            .collect();
        let edges: Vec<(&str, Option<&str>)> = chain
            .iter()
            .map(|(group, parent)| (group.as_str(), parent.as_deref()))
            .collect();
        assert!(matches!(
            groups(&edges),
            Err(TaskGroupTreeError::TooDeep { .. })
        ));
        assert!(groups(&edges[..TaskGroupPath::DEPTH_MAX]).is_ok());
    }

    #[test]
    fn paths_resolve_bare_names_and_check_asserted_parents() {
        let tree = groups(&[("release_prep", None), ("docs", Some("release_prep"))]).unwrap();
        assert_eq!(tree.path(&name("docs")), Some(path("release_prep/docs")));
        assert_eq!(tree.resolve(&path("docs")).unwrap(), name("docs"));
        assert_eq!(
            tree.resolve(&path("release_prep/docs")).unwrap(),
            name("docs")
        );
        assert!(matches!(
            tree.resolve(&path("other/docs")),
            Err(ResolveTaskGroupError::Unknown { .. })
        ));
        assert!(matches!(
            tree.resolve(&path("docs/release_prep")),
            Err(ResolveTaskGroupError::ParentMismatch { .. })
        ));
        assert_eq!(tree.subtree(&name("release_prep")).len(), 2);
        assert_eq!(tree.height(&name("release_prep")), 2);
    }

    #[test]
    fn unknown_groups_have_no_path_or_depth() {
        let populated = groups(&[("release_prep", None), ("docs", Some("release_prep"))]).unwrap();
        assert_eq!(populated.depth(&name("release_prep")), 1);
        assert_eq!(populated.depth(&name("docs")), 2);
        for tree in [ProjectTaskGroups::default(), populated] {
            assert_eq!(tree.path(&name("missing")), None);
            assert_eq!(tree.depth(&name("missing")), 0);
        }
    }

    #[test]
    fn assignments_create_missing_groups_under_the_preceding_segment() {
        let tree = groups(&[("release_prep", None)]).unwrap();
        let plan = tree
            .plan_assignment(&path("release_prep/docs/api"))
            .unwrap();
        assert_eq!(plan.group, name("api"));
        assert_eq!(
            plan.changes,
            [
                TaskGroupChange::Create {
                    name: name("docs"),
                    parent: Some(name("release_prep")),
                },
                TaskGroupChange::Create {
                    name: name("api"),
                    parent: Some(name("docs")),
                },
            ]
        );
        assert_eq!(
            plan.created,
            [path("release_prep/docs"), path("release_prep/docs/api")]
        );
        assert_eq!(
            tree.plan_assignment(&path("release_prep")).unwrap().changes,
            []
        );
        assert!(matches!(
            tree.plan_assignment(&path("new_root/release_prep")),
            Err(ResolveTaskGroupError::ParentMismatch { .. })
        ));
    }

    #[test]
    fn assignments_reject_nesting_beyond_the_limit_below_existing_groups() {
        let names: Vec<String> = (0..TaskGroupPath::DEPTH_MAX)
            .map(|index| format!("g{index}"))
            .collect();
        let edges: Vec<(&str, Option<&str>)> = names
            .iter()
            .enumerate()
            .map(|(index, group)| {
                (
                    group.as_str(),
                    index.checked_sub(1).map(|parent| names[parent].as_str()),
                )
            })
            .collect();
        let tree = groups(&edges).unwrap();
        let deepest = names.last().unwrap();
        assert!(matches!(
            tree.plan_assignment(&path(&format!("{deepest}/extra"))),
            Err(ResolveTaskGroupError::TooDeep { .. })
        ));
    }
}
