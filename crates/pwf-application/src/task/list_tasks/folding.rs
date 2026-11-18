//! Folds sorted tasks into group rows and blocker rows without reading or writing state.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
};

use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, PriorityTier, TaskGroupName, TaskId, TaskStatus},
};
use pwf_wire::task::{ListedTask, TaskListGroupRow, TaskListRow, TaskListTaskRow};

use crate::task::group::ProjectTaskGroups;

/// Deepest blocker nesting kept below a top-level task; deeper dependents attach to the
/// ancestor at this depth so encoded rows stay within protobuf recursion limits.
const DEPENDENT_DEPTH_MAX: usize = 32;

/// One listed task with what folding needs to know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FoldingTask {
    pub(super) task: ListedTask,
    /// The task's group within its project; `None` for the project's ungrouped tasks.
    pub(super) group: Option<TaskGroupName>,
    /// Direct blockers that are active, backlogged, or cancelled, in `blocked_by` order.
    pub(super) unresolved_blockers: Vec<TaskId>,
    /// Whether an agent is executing the task now.
    pub(super) running: bool,
    /// Position of the first listed task this one ties with on the list order's keys; only the
    /// ID tie-break separates tasks that share it.
    pub(super) order_rank: usize,
}

type Container = (ProjectId, Option<TaskGroupName>);
type GroupKey = (ProjectId, TaskGroupName);

/// Where a task sorts among a group's rows: its order rank, then the step gating the most listed
/// open tasks, then the earliest task number, then its list position.
type PlanKey = (usize, Reverse<usize>, u16, usize);

/// Orders a group's lead candidates: running, then active, then unblocked tasks, then higher
/// priority, then the task gating the most listed open tasks, then the earliest task number.
type LeadKey = (
    Reverse<bool>,
    bool,
    bool,
    Reverse<Option<PriorityTier>>,
    Reverse<usize>,
    u16,
);

/// Folds tasks already in list order. Blocker folds stay within one project and one group.
/// Rows sort at their best member's position; inside a group, ties on the list order's keys
/// sort by [`PlanKey`] instead. `root` lists one group's contents instead of whole projects,
/// and `expanded` keeps members and dependents inside their rows.
pub(super) fn fold(
    tasks: Vec<FoldingTask>,
    groups: &BTreeMap<ProjectId, ProjectTaskGroups>,
    root: Option<&TaskGroupName>,
    expanded: bool,
) -> Vec<TaskListRow> {
    let positions: HashMap<&TaskId, usize> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (&task.task.id, index))
        .collect();
    let parents = blocker_parents(&tasks, &positions);
    let gated_counts = gated_counts(&tasks, &positions);
    let children = bounded_children(&parents);
    let order = preorder(&parents, &children);
    let mut best: Vec<usize> = (0..tasks.len()).collect();
    let mut plans: Vec<PlanKey> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| plan_key(task, gated_counts[index], index))
        .collect();
    let mut sizes = vec![1; tasks.len()];
    for &node in order.iter().rev() {
        for &child in &children[node] {
            best[node] = best[node].min(best[child]);
            plans[node] = plans[node].min(plans[child]);
            sizes[node] += sizes[child];
        }
    }
    let representatives = representatives(&tasks, groups, &gated_counts);
    let mut contexts: Vec<Option<Container>> = Vec::with_capacity(tasks.len());
    let mut slots: Vec<Option<ListedTask>> = Vec::with_capacity(tasks.len());
    for task in tasks {
        contexts.push(Some((task.task.id.project_id().clone(), task.group)));
        slots.push(Some(task.task));
    }
    let mut rows: Vec<Option<TaskListTaskRow>> = vec![None; slots.len()];
    for &node in order.iter().rev() {
        let mut dependents = Vec::new();
        if expanded {
            let mut nested = children[node].clone();
            if contexts[node]
                .as_ref()
                .is_some_and(|(_, group)| group.is_some())
            {
                nested.sort_by_key(|child| plans[*child]);
            } else {
                nested.sort_by_key(|child| best[*child]);
            }
            dependents = nested
                .into_iter()
                .filter_map(|child| rows[child].take())
                .collect();
        }
        if let Some(task) = slots[node].take() {
            rows[node] = Some(TaskListTaskRow {
                task,
                dependent_count: sizes[node] - 1,
                dependents,
            });
        }
    }

    let mut containers: BTreeMap<Container, Vec<Ranked>> = BTreeMap::new();
    for (node, (row, context)) in rows.into_iter().zip(contexts).enumerate() {
        if let (None, Some(row), Some(context)) = (parents[node], row, context) {
            containers.entry(context).or_default().push(Ranked {
                best: best[node],
                plan: plans[node],
                size: sizes[node],
                row: TaskListRow::Task(row),
            });
        }
    }
    let mut projects: Vec<ProjectId> = containers
        .keys()
        .map(|(project, _)| project.clone())
        .collect();
    projects.dedup();
    let mut builder = RowBuilder {
        containers,
        groups,
        representatives,
        expanded,
    };
    let mut top: Vec<Ranked> = projects
        .iter()
        .flat_map(|project| builder.contents(project, root))
        .collect();
    // Tasks outside the listed containers stay visible as top-level rows.
    top.extend(builder.containers.into_values().flatten());
    sort_rows(&mut top, root.is_some());
    top.into_iter().map(|ranked| ranked.row).collect()
}

/// Picks each task's fold parent: its first unresolved blocker listed in the same container,
/// unless the task is independent or the fold would close a cycle.
fn blocker_parents(
    tasks: &[FoldingTask],
    positions: &HashMap<&TaskId, usize>,
) -> Vec<Option<usize>> {
    let mut parents: Vec<Option<usize>> = vec![None; tasks.len()];
    for (index, task) in tasks.iter().enumerate() {
        if task.task.fold_choice == Some(FoldChoice::Independent) {
            continue;
        }
        let candidate = task
            .unresolved_blockers
            .iter()
            .filter_map(|blocker| positions.get(blocker).copied())
            .find(|&blocker| {
                blocker != index
                    && tasks[blocker].task.id.project_id() == task.task.id.project_id()
                    && tasks[blocker].group == task.group
            });
        if let Some(parent) = candidate
            && !reaches(&parents, parent, index)
        {
            parents[index] = Some(parent);
        }
    }
    parents
}

/// How many listed open tasks wait on each grouped task, directly or through other listed
/// tasks; ungrouped tasks count zero because only group ordering reads the counts.
fn gated_counts(tasks: &[FoldingTask], positions: &HashMap<&TaskId, usize>) -> Vec<usize> {
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); tasks.len()];
    for (index, task) in tasks.iter().enumerate() {
        if task.task.status.is_closed() {
            continue;
        }
        for blocker in &task.unresolved_blockers {
            if let Some(&blocker) = positions.get(blocker)
                && blocker != index
            {
                dependents[blocker].push(index);
            }
        }
    }
    let mut visited_from = vec![usize::MAX; tasks.len()];
    let mut pending = Vec::new();
    (0..tasks.len())
        .map(|source| {
            if tasks[source].group.is_none() {
                return 0;
            }
            visited_from[source] = source;
            pending.extend_from_slice(&dependents[source]);
            let mut count = 0;
            while let Some(node) = pending.pop() {
                if visited_from[node] == source {
                    continue;
                }
                visited_from[node] = source;
                count += 1;
                pending.extend_from_slice(&dependents[node]);
            }
            count
        })
        .collect()
}

fn plan_key(task: &FoldingTask, gated_count: usize, index: usize) -> PlanKey {
    (
        task.order_rank,
        Reverse(gated_count),
        task.task.id.number(),
        index,
    )
}

/// Whether following fold parents from `start` reaches `target`.
fn reaches(parents: &[Option<usize>], start: usize, target: usize) -> bool {
    let mut visited = vec![false; parents.len()];
    let mut current = Some(start);
    while let Some(node) = current {
        if node == target || visited[node] {
            return true;
        }
        visited[node] = true;
        current = parents[node];
    }
    false
}

/// Children in list order, re-attaching nodes nested deeper than [`DEPENDENT_DEPTH_MAX`] to
/// their ancestor at that depth.
fn bounded_children(parents: &[Option<usize>]) -> Vec<Vec<usize>> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); parents.len()];
    for (node, parent) in parents.iter().enumerate() {
        if let Some(parent) = parent {
            children[*parent].push(node);
        }
    }
    let mut bounded: Vec<Vec<usize>> = vec![Vec::new(); parents.len()];
    for root in (0..parents.len()).filter(|node| parents[*node].is_none()) {
        let mut ancestors = vec![root];
        let mut pending: Vec<(usize, usize)> = children[root]
            .iter()
            .rev()
            .map(|child| (*child, 1))
            .collect();
        while let Some((node, depth)) = pending.pop() {
            ancestors.truncate(depth);
            if let Some(parent) = ancestors.last() {
                bounded[*parent].push(node);
            }
            if depth < DEPENDENT_DEPTH_MAX {
                ancestors.push(node);
            }
            let child_depth = (depth + 1).min(DEPENDENT_DEPTH_MAX);
            pending.extend(
                children[node]
                    .iter()
                    .rev()
                    .map(|child| (*child, child_depth)),
            );
        }
    }
    for list in &mut bounded {
        list.sort_unstable();
    }
    bounded
}

fn preorder(parents: &[Option<usize>], children: &[Vec<usize>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(parents.len());
    let mut pending: Vec<usize> = (0..parents.len())
        .filter(|node| parents[*node].is_none())
        .rev()
        .collect();
    while let Some(node) = pending.pop() {
        order.push(node);
        pending.extend(children[node].iter().rev());
    }
    order
}

/// Each group's lead task among its members and its subgroups' members, independent of list
/// order: see [`LeadKey`].
fn representatives(
    tasks: &[FoldingTask],
    groups: &BTreeMap<ProjectId, ProjectTaskGroups>,
    gated_counts: &[usize],
) -> HashMap<GroupKey, ListedTask> {
    let mut leads: HashMap<GroupKey, (LeadKey, usize)> = HashMap::new();
    for (index, task) in tasks.iter().enumerate() {
        let project = task.task.id.project_id();
        let (Some(group), Some(tree)) = (&task.group, groups.get(project)) else {
            continue;
        };
        let candidate = lead_key(task, gated_counts[index]);
        let mut current = tree.contains(group).then_some(group);
        while let Some(name) = current {
            leads
                .entry((project.clone(), name.clone()))
                .and_modify(|lead| *lead = (*lead).min((candidate, index)))
                .or_insert((candidate, index));
            current = tree.parent(name);
        }
    }
    leads
        .into_iter()
        .map(|(key, (_, index))| (key, tasks[index].task.clone()))
        .collect()
}

fn lead_key(task: &FoldingTask, gated_count: usize) -> LeadKey {
    (
        Reverse(task.running),
        task.task.status != TaskStatus::Active,
        task.task.blocked,
        Reverse(task.task.priority),
        Reverse(gated_count),
        task.task.id.number(),
    )
}

struct Ranked {
    best: usize,
    plan: PlanKey,
    size: usize,
    row: TaskListRow,
}

/// Sorts a group's rows by [`PlanKey`] and other rows at their best member's position.
fn sort_rows(rows: &mut [Ranked], in_group: bool) {
    if in_group {
        rows.sort_by_key(|ranked| ranked.plan);
    } else {
        rows.sort_by_key(|ranked| ranked.best);
    }
}

struct RowBuilder<'a> {
    containers: BTreeMap<Container, Vec<Ranked>>,
    groups: &'a BTreeMap<ProjectId, ProjectTaskGroups>,
    representatives: HashMap<GroupKey, ListedTask>,
    expanded: bool,
}

impl RowBuilder<'_> {
    /// The top-level task rows of one container and a row for each subgroup with listed tasks.
    fn contents(&mut self, project: &ProjectId, group: Option<&TaskGroupName>) -> Vec<Ranked> {
        let mut rows = self
            .containers
            .remove(&(project.clone(), group.cloned()))
            .unwrap_or_default();
        let groups = self.groups;
        if let Some(tree) = groups.get(project) {
            rows.extend(
                tree.children(group)
                    .filter_map(|subgroup| self.group_row(project, tree, subgroup)),
            );
        }
        sort_rows(&mut rows, group.is_some());
        rows
    }

    fn group_row(
        &mut self,
        project: &ProjectId,
        tree: &ProjectTaskGroups,
        group: &TaskGroupName,
    ) -> Option<Ranked> {
        let members = self.contents(project, Some(group));
        let best = members.iter().map(|member| member.best).min()?;
        let plan = members.iter().map(|member| member.plan).min()?;
        let size = members.iter().map(|member| member.size).sum();
        let representative = self
            .representatives
            .remove(&(project.clone(), group.clone()))?;
        Some(Ranked {
            best,
            plan,
            size,
            row: TaskListRow::Group(TaskListGroupRow {
                path: tree.path(group)?,
                member_count: size,
                representative,
                members: if self.expanded {
                    members.into_iter().map(|member| member.row).collect()
                } else {
                    Vec::new()
                },
            }),
        })
    }
}

#[cfg(test)]
mod tests;
