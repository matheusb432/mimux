use std::collections::{BTreeSet, HashMap, HashSet};

use pwf_models::{
    project::{Project, ProjectId},
    task::{FoldChoice, TaskGroupName, TaskGroupPath, TaskId, TaskStatus},
};
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::{
        StoredBlockedBy,
        group::{FoldProposal, GroupProposal, ProposalReason, TaskGroupingProposals},
    },
};

use super::{ProjectTaskGrouping, ReadTaskGroupingError, read_project_grouping};
use crate::{
    ports::{
        project_store::ProjectStore,
        task_grouping_advisor::{
            GroupingAdviceError, GroupingCandidate, GroupingQuestion, GroupingSuggestions,
            TaskGroupingAdvisor,
        },
        task_groups::TaskGroupStore,
        task_vault::TaskVault,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    project::{
        get_project::{self, GetProjectError},
        get_projects,
    },
    task::blocked_by,
};

/// Most tasks offered to the model, newest first.
const CANDIDATES_MAX: usize = 200;
/// Longest body excerpt offered per task, in characters.
const EXCERPT_CHARS_MAX: usize = 400;
const FOLD_PROPOSALS_MAX: usize = CANDIDATES_MAX;
const GROUP_PROPOSALS_MAX: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum ProposeTaskGroupingError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("task read failed: {0}")]
    ReadStore(#[source] anyhow::Error),
    #[error(transparent)]
    Advice(#[from] GroupingAdviceError),
}

/// Asks the configured grouping model for group and fold-choice proposals for one project's open
/// tasks. Proposing changes nothing; proposals naming unknown or ineligible tasks are dropped.
#[cqrsy::query]
pub async fn execute(
    project_id: ProjectId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
    settings_reader: &impl UserSettingsReader,
    advisor: &impl TaskGroupingAdvisor,
) -> Result<TaskGroupingProposals, ProposeTaskGroupingError> {
    let project = get_project::execute(
        GetProject::new(project_id, ProjectStatusFilter::IncludingPaused),
        project_store,
    )
    .await?;
    let model = settings_reader.load()?.grouping_model().clone();
    let grouping = read_project_grouping(groups, &project.id).await?;
    let mut records = store
        .list_tasks(&project)
        .map_err(|error| ProposeTaskGroupingError::ReadStore(anyhow::Error::new(error)))?;
    records.retain(|record| !record.status.is_closed());
    records.sort_by(|a, b| b.id.cmp(&a.id));
    let statuses = blocker_statuses(&project, &records, store, project_store).await?;
    let mut candidates = Vec::new();
    for record in records {
        if candidates.len() == CANDIDATES_MAX {
            break;
        }
        let blockers: Vec<(TaskId, Option<TaskStatus>)> = match &record.blocked_by {
            StoredBlockedBy::Valid(blockers) => blockers
                .iter()
                .map(|id| (id.clone(), statuses.get(id).copied()))
                .collect(),
            StoredBlockedBy::Absent | StoredBlockedBy::Malformed { .. } => Vec::new(),
        };
        let blocked = blockers
            .iter()
            .any(|(_, status)| status.is_some_and(blocked_by::blocks));
        let group = grouping.group_path_of(&record.id);
        let unclassified = grouping.fold_choice(&record.id).is_none();
        if group.is_some() && !(blocked && unclassified) {
            continue;
        }
        candidates.push(GroupingCandidate {
            needs_fold_choice: blocked && unclassified && group.is_none(),
            id: record.id,
            title: record.title,
            status: record.status,
            group,
            blocked_by: blockers,
            excerpt: excerpt(&record.body),
        });
    }
    if candidates.is_empty() {
        return Ok(TaskGroupingProposals::default());
    }
    let question = GroupingQuestion {
        groups: grouping
            .groups()
            .names()
            .filter_map(|name| grouping.groups().path(name))
            .collect(),
        candidates,
    };
    let suggestions = advisor.suggest(&model, &question).await?;
    Ok(validate(suggestions, &question, &grouping))
}

/// Current statuses of every blocker the open tasks name, read once per referenced project.
async fn blocker_statuses(
    project: &Project,
    records: &[pwf_wire::task::TaskRecord],
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<HashMap<TaskId, TaskStatus>, ProposeTaskGroupingError> {
    let blockers: HashSet<&TaskId> = records
        .iter()
        .filter_map(|record| match &record.blocked_by {
            StoredBlockedBy::Valid(blockers) => Some(blockers.iter()),
            StoredBlockedBy::Absent | StoredBlockedBy::Malformed { .. } => None,
        })
        .flatten()
        .collect();
    let mut referenced: BTreeSet<ProjectId> =
        blockers.iter().map(|id| id.project_id().clone()).collect();
    let mut projects = Vec::new();
    if referenced.remove(&project.id) {
        projects.push(project.clone());
    }
    if !referenced.is_empty() {
        projects.extend(
            get_projects::execute(&referenced, project_store)
                .await
                .map_err(|error| ProposeTaskGroupingError::ReadStore(anyhow::Error::new(error)))?,
        );
    }
    let mut statuses = HashMap::new();
    for project in &projects {
        let Ok(snapshot) = store.list_task_graph_records(project) else {
            continue;
        };
        for id in blockers.iter().filter(|id| id.project_id() == &project.id) {
            if let Some(Ok(record)) =
                crate::ports::task_vault::TaskGraphSnapshot::get(&snapshot, id)
            {
                statuses.insert((*id).clone(), record.status);
            }
        }
    }
    Ok(statuses)
}

fn excerpt(body: &str) -> String {
    let text = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut excerpt: String = text.chars().take(EXCERPT_CHARS_MAX).collect();
    if excerpt.len() < text.len() {
        excerpt.push('…');
    }
    excerpt
}

/// Keeps suggestions that name offered tasks in their eligible role: fold choices only for
/// blocked, ungrouped, unclassified tasks, and group members only for ungrouped tasks, each task
/// in at most one group.
fn validate(
    suggestions: GroupingSuggestions,
    question: &GroupingQuestion,
    grouping: &ProjectTaskGrouping,
) -> TaskGroupingProposals {
    let offered: HashMap<TaskId, &GroupingCandidate> = question
        .candidates
        .iter()
        .map(|candidate| (candidate.id.clone(), candidate))
        .collect();
    let parse_task = |raw: &str| -> Option<TaskId> {
        raw.parse::<TaskId>()
            .ok()
            .filter(|id| offered.contains_key(id))
    };
    let mut folds = Vec::new();
    let mut folded = HashSet::new();
    for suggestion in suggestions.folds {
        let (Some(task_id), Ok(choice)) = (
            parse_task(&suggestion.task),
            suggestion.choice.parse::<FoldChoice>(),
        ) else {
            continue;
        };
        if folds.len() == FOLD_PROPOSALS_MAX
            || !offered[&task_id].needs_fold_choice
            || !folded.insert(task_id.clone())
        {
            continue;
        }
        folds.push(FoldProposal {
            task_id,
            choice,
            reason: ProposalReason::new(&suggestion.reason),
        });
    }

    let tree = grouping.groups();
    let new_names: HashSet<TaskGroupName> = suggestions
        .groups
        .iter()
        .filter_map(|group| TaskGroupName::try_new(&group.name).ok())
        .filter(|name| !tree.contains(name))
        .collect();
    let mut groups: Vec<GroupProposal> = Vec::new();
    let mut assigned = HashSet::new();
    for suggestion in suggestions.groups {
        if groups.len() == GROUP_PROPOSALS_MAX {
            break;
        }
        let Ok(name) = TaskGroupName::try_new(&suggestion.name) else {
            continue;
        };
        if groups.iter().any(|group| group.name == name) {
            continue;
        }
        let existing = tree.contains(&name);
        let parent = if existing {
            None
        } else {
            suggestion
                .parent
                .as_deref()
                .and_then(|parent| TaskGroupName::try_new(parent).ok())
                .filter(|parent| {
                    *parent != name && (tree.contains(parent) || new_names.contains(parent))
                })
                .filter(|parent| tree.depth(parent) < TaskGroupPath::DEPTH_MAX)
        };
        let members: Vec<TaskId> = suggestion
            .members
            .iter()
            .filter_map(|raw| parse_task(raw))
            .filter(|id| offered[id].group.is_none())
            .filter(|id| assigned.insert(id.clone()))
            .collect();
        if members.is_empty() {
            continue;
        }
        groups.push(GroupProposal {
            name,
            parent,
            existing,
            members,
            reason: ProposalReason::new(&suggestion.reason),
        });
    }
    TaskGroupingProposals { folds, groups }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{
        task_grouping_advisor::{SuggestedFold, SuggestedGroup},
        task_groups::{ProjectGroupingRecords, TaskGroupRecord},
    };

    fn id(raw: &str) -> TaskId {
        TaskId::try_new(raw).unwrap()
    }

    fn candidate(raw: &str, group: Option<&str>, needs_fold_choice: bool) -> GroupingCandidate {
        GroupingCandidate {
            id: id(raw),
            title: format!("task {raw}"),
            status: TaskStatus::Active,
            group: group.map(|group| group.parse().unwrap()),
            blocked_by: Vec::new(),
            needs_fold_choice,
            excerpt: String::new(),
        }
    }

    fn grouping() -> ProjectTaskGrouping {
        ProjectTaskGrouping::try_new(ProjectGroupingRecords {
            groups: vec![TaskGroupRecord {
                name: TaskGroupName::try_new("release_prep").unwrap(),
                parent: None,
            }],
            ..ProjectGroupingRecords::default()
        })
        .unwrap()
    }

    fn fold(task: &str, choice: &str) -> SuggestedFold {
        SuggestedFold {
            task: task.into(),
            choice: choice.into(),
            reason: "continues the blocker\nsecond line".into(),
        }
    }

    fn group(name: &str, parent: Option<&str>, members: &[&str]) -> SuggestedGroup {
        SuggestedGroup {
            name: name.into(),
            parent: parent.map(Into::into),
            members: members.iter().map(ToString::to_string).collect(),
            reason: "related".into(),
        }
    }

    #[test]
    fn proposals_keep_only_offered_eligible_tasks() {
        let question = GroupingQuestion {
            groups: Vec::new(),
            candidates: vec![
                candidate("FOO-0001", None, true),
                candidate("FOO-0002", None, false),
                candidate("FOO-0003", Some("release_prep"), false),
            ],
        };
        let proposals = validate(
            GroupingSuggestions {
                folds: vec![
                    fold("foo1", "followup"),
                    fold("FOO-0001", "independent"),
                    fold("FOO-0002", "independent"),
                    fold("FOO-0009", "followup"),
                    fold("FOO-0001", "child"),
                ],
                groups: vec![
                    group(
                        "Docs-API",
                        Some("release_prep"),
                        &["FOO-0002", "FOO-0003", "FOO-0009"],
                    ),
                    group("release_prep", Some("docs_api"), &["FOO-0001", "FOO-0002"]),
                    group("bad name", None, &["FOO-0001"]),
                    group("empty", None, &["FOO-0003"]),
                ],
            },
            &question,
            &grouping(),
        );
        assert_eq!(
            proposals.folds,
            [FoldProposal {
                task_id: id("FOO-0001"),
                choice: FoldChoice::Followup,
                reason: ProposalReason::new("continues the blocker"),
            }]
        );
        assert_eq!(proposals.groups.len(), 2);
        assert_eq!(proposals.groups[0].name.as_ref(), "docs_api");
        assert_eq!(
            proposals.groups[0].parent.as_ref().map(AsRef::as_ref),
            Some("release_prep")
        );
        assert!(!proposals.groups[0].existing);
        assert_eq!(proposals.groups[0].members, [id("FOO-0002")]);
        assert!(proposals.groups[1].existing);
        assert_eq!(proposals.groups[1].parent, None);
        assert_eq!(proposals.groups[1].members, [id("FOO-0001")]);
    }

    #[test]
    fn excerpts_collapse_whitespace_and_stay_bounded() {
        assert_eq!(excerpt("\n## Goals\n\n- ship   it\n"), "## Goals - ship it");
        let long = excerpt(&"word ".repeat(EXCERPT_CHARS_MAX));
        assert_eq!(long.chars().count(), EXCERPT_CHARS_MAX + 1);
        assert!(long.ends_with('…'));
    }
}
