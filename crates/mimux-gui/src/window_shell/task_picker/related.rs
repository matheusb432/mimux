//! The tasks one key marks together: the highlighted task's pwf group, or its blocker chain.

use std::collections::{HashMap, HashSet};

use mimux_models::{
    agents::AgentTaskId,
    task_session::task_project_code,
    task_tracker::{TrackedTask, TrackedTaskListing},
};

/// Which of the listed tasks a key marks with the highlighted one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskPickerRelation {
    /// The tasks of its pwf group, nested groups included.
    Group,
    /// The tasks it waits on and the tasks waiting on it, through every listed link.
    BlockerChain,
}

/// Why a task relates to no other task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Unrelated {
    NoGroup,
    NoChain,
}

/// The listed tasks of `anchor`'s project that `relation` relates to it, `anchor` among them,
/// blockers before the tasks waiting on them and otherwise oldest first, with the related tasks
/// of other projects, which a session cannot take, apart.
pub(super) struct RelatedTasks<'a> {
    pub tasks: Vec<&'a TrackedTask>,
    pub other_projects: Vec<&'a TrackedTask>,
}

pub(super) fn related<'a>(
    listing: &'a TrackedTaskListing,
    anchor: &'a TrackedTask,
    relation: TaskPickerRelation,
) -> Result<RelatedTasks<'a>, Unrelated> {
    let tasks = match relation {
        TaskPickerRelation::Group => {
            let group = anchor.group.as_ref().ok_or(Unrelated::NoGroup)?;
            listing
                .tasks
                .iter()
                .filter(|task| {
                    task.group
                        .as_ref()
                        .is_some_and(|other| group.contains(other))
                })
                .collect()
        }
        TaskPickerRelation::BlockerChain => chain(listing, anchor),
    };
    let project = task_project_code(&anchor.id);
    let (tasks, other_projects): (Vec<&TrackedTask>, Vec<&TrackedTask>) = tasks
        .into_iter()
        .partition(|task| task_project_code(&task.id) == project);
    if relation == TaskPickerRelation::BlockerChain && tasks.len() + other_projects.len() <= 1 {
        return Err(Unrelated::NoChain);
    }
    Ok(RelatedTasks {
        tasks: blockers_first(tasks),
        other_projects,
    })
}

/// `anchor`, the listed tasks it waits on through any number of links, and the listed tasks
/// waiting on it the same way.
fn chain<'a>(listing: &'a TrackedTaskListing, anchor: &'a TrackedTask) -> Vec<&'a TrackedTask> {
    let by_id: HashMap<&AgentTaskId, &TrackedTask> =
        listing.tasks.iter().map(|task| (&task.id, task)).collect();
    let mut chain: HashSet<&AgentTaskId> = HashSet::from([&anchor.id]);
    // Each task joins the chain once, so both walks end within the listing's size.
    let mut blockers = vec![anchor];
    while let Some(task) = blockers.pop() {
        for blocker in &task.blocked_by {
            if let Some(blocker) = by_id.get(blocker)
                && chain.insert(&blocker.id)
            {
                blockers.push(blocker);
            }
        }
    }
    let mut waiting: HashSet<&AgentTaskId> = HashSet::from([&anchor.id]);
    let mut dependents = vec![anchor];
    while let Some(task) = dependents.pop() {
        for dependent in &listing.tasks {
            if dependent.blocked_by.contains(&task.id) && waiting.insert(&dependent.id) {
                chain.insert(&dependent.id);
                dependents.push(dependent);
            }
        }
    }
    listing
        .tasks
        .iter()
        .filter(|task| chain.contains(&task.id))
        .collect()
}

/// `tasks` with each after the ones among them it waits on, and otherwise oldest first; a
/// cycle, which pwf refuses, places its oldest task first.
fn blockers_first(mut tasks: Vec<&TrackedTask>) -> Vec<&TrackedTask> {
    tasks.sort_by(|left, right| (left.created_on, &left.id).cmp(&(right.created_on, &right.id)));
    let mut ordered = Vec::with_capacity(tasks.len());
    // Each pass places one task, so the passes end with the tasks.
    while !tasks.is_empty() {
        let ready = tasks
            .iter()
            .position(|task| {
                task.blocked_by
                    .iter()
                    .all(|blocker| !tasks.iter().any(|waiting| waiting.id == *blocker))
            })
            .unwrap_or(0);
        ordered.push(tasks.remove(ready));
    }
    ordered
}

#[cfg(test)]
mod tests {
    use mimux_models::task_tracker::{TrackedTaskBody, TrackedTaskGroup, TrackedTaskTitle};

    use super::*;

    fn task(id: &str, created_on: &str, group: Option<&str>, blocked_by: &[&str]) -> TrackedTask {
        TrackedTask {
            id: AgentTaskId::try_new(id.to_owned()).unwrap(),
            title: TrackedTaskTitle::try_new(id.to_lowercase()).unwrap(),
            effort: None,
            priority: None,
            created_on: created_on.parse().unwrap(),
            blocked_by: blocked_by
                .iter()
                .map(|id| AgentTaskId::try_new((*id).to_owned()).unwrap())
                .collect(),
            claim: None,
            group: group.map(|group| TrackedTaskGroup::try_new(group.to_owned()).unwrap()),
            body: TrackedTaskBody::from_text(String::new()),
        }
    }

    /// In `docs`: `ALP-0003`, which waits on the newer `ALP-0005` in `docs/api`, and `ALP-0004`.
    /// `ALP-0006` waits on `ALP-0003` outside any group, `BET-0001` in another project's `docs`
    /// waits on `ALP-0006`, and `ALP-0002` sits in `docs_site`.
    fn listing() -> TrackedTaskListing {
        TrackedTaskListing {
            tasks: vec![
                task("ALP-0002", "2026-11-01", Some("docs_site"), &[]),
                task("ALP-0003", "2026-11-02", Some("docs"), &["ALP-0005"]),
                task("ALP-0004", "2026-11-03", Some("docs"), &[]),
                task("ALP-0005", "2026-11-04", Some("docs/api"), &[]),
                task("ALP-0006", "2026-11-05", None, &["ALP-0003"]),
                task("BET-0001", "2026-11-06", Some("docs"), &["ALP-0006"]),
            ],
            skipped_task_count: 0,
        }
    }

    fn ids(tasks: &[&TrackedTask]) -> Vec<String> {
        tasks.iter().map(|task| task.id.to_string()).collect()
    }

    fn related_ids(
        anchor: &str,
        relation: TaskPickerRelation,
    ) -> Result<(Vec<String>, Vec<String>), Unrelated> {
        let listing = listing();
        let anchor = listing
            .tasks
            .iter()
            .find(|task| task.id.as_ref() == anchor)
            .unwrap();
        related(&listing, anchor, relation)
            .map(|related| (ids(&related.tasks), ids(&related.other_projects)))
    }

    #[test]
    fn a_group_takes_its_nested_groups_within_its_project_blockers_first() {
        assert_eq!(
            related_ids("ALP-0004", TaskPickerRelation::Group),
            Ok((
                vec![
                    "ALP-0004".to_owned(),
                    "ALP-0005".to_owned(),
                    "ALP-0003".to_owned()
                ],
                vec!["BET-0001".to_owned()]
            ))
        );
        assert_eq!(
            related_ids("ALP-0005", TaskPickerRelation::Group),
            Ok((vec!["ALP-0005".to_owned()], Vec::new())),
            "a nested group leaves its parent out"
        );
        assert_eq!(
            related_ids("ALP-0006", TaskPickerRelation::Group).err(),
            Some(Unrelated::NoGroup)
        );
    }

    #[test]
    fn a_chain_follows_blockers_and_dependents_but_not_their_other_links() {
        assert_eq!(
            related_ids("ALP-0003", TaskPickerRelation::BlockerChain),
            Ok((
                vec![
                    "ALP-0005".to_owned(),
                    "ALP-0003".to_owned(),
                    "ALP-0006".to_owned()
                ],
                vec!["BET-0001".to_owned()]
            ))
        );
        assert_eq!(
            related_ids("ALP-0002", TaskPickerRelation::BlockerChain).err(),
            Some(Unrelated::NoChain)
        );
    }
}
