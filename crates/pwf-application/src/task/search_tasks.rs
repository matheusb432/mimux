use std::collections::HashSet;

use pwf_models::{
    project::Project,
    settings::TaskSearchBackend,
    task::{PriorityTier, TaskGroupName, TaskStatus},
};
use pwf_search::SearchField;
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::{
        FoundTask, ListDetail, ListedTask, SearchResults, SearchTasks, TaskSearchField,
        TaskSearchScope,
    },
};

use super::{
    blocked_by,
    group::{self, ProjectTaskGrouping, ReadTaskGroupingError, ResolveTaskGroupError},
    task_projection,
};
use crate::{
    ports::{
        project_store::ProjectStore,
        task_groups::TaskGroupStore,
        task_search::{TaskSearchRanker, TaskSearchReader, TaskSearchRecord},
        task_vault::TaskVault,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    project::{
        get_project::{self, GetProjectError},
        get_projects, list_projects,
    },
};

const SEMANTIC_CANDIDATES_MAX: usize = 400;

#[derive(Default)]
pub struct TaskSearchCache(std::sync::Mutex<pwf_search::SearchCache>);

#[derive(Debug, thiserror::Error)]
pub enum SearchTasksError {
    #[error(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    Project(#[from] GetProjectError),
    #[error("reading projects for task search: {0}")]
    Projects(#[source] anyhow::Error),
    #[error("reading task search text: {0}")]
    Read(#[source] anyhow::Error),
    #[error("invalid stored task: {0}")]
    Projection(#[source] anyhow::Error),
    #[error("search engine rejected a validated query: {0}")]
    Query(#[source] anyhow::Error),
    #[error(transparent)]
    Grouping(#[from] ReadTaskGroupingError),
    #[error(transparent)]
    Group(#[from] ResolveTaskGroupError),
}

struct SearchGroupFilter {
    grouping: ProjectTaskGrouping,
    root: TaskGroupName,
}

#[cqrsy::query]
pub async fn execute(
    request: SearchTasks,
    store: &(impl TaskSearchReader + TaskVault),
    projects: &impl ProjectStore,
    groups: &impl TaskGroupStore,
    settings_reader: &impl UserSettingsReader,
    ranker: &impl TaskSearchRanker,
    cache: &TaskSearchCache,
) -> Result<SearchResults, SearchTasksError> {
    let settings = settings_reader.load()?;
    let query = request.text.as_ref();
    let limit = request
        .limit
        .unwrap_or_else(|| settings.default_query_limit())
        .into_inner();
    let backend = settings
        .search_backend()
        .filter(|_| request.field == TaskSearchField::All);
    let (selected, group_filter) = resolve_scope(request.scope, projects, groups).await?;
    let records = selected
        .iter()
        .map(|project| {
            store
                .read_search_records(project)
                .map_err(|error| SearchTasksError::Read(anyhow::Error::new(error)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let field = match request.field {
        TaskSearchField::All => SearchField::All,
        TaskSearchField::Title => SearchField::Title,
        TaskSearchField::Body => SearchField::Body,
    };
    let documents = records
        .iter()
        .enumerate()
        .flat_map(|(project, records)| records.iter().map(move |record| (project, record)))
        .filter(|(_, record)| {
            request.status.includes(record.summary.status)
                && request
                    .task_ids
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&record.summary.id))
                && group_filter.as_ref().is_none_or(|filter| {
                    filter
                        .grouping
                        .group_of(&record.summary.id)
                        .is_some_and(|name| filter.grouping.groups().is_within(name, &filter.root))
                })
        })
        .map(|(project, record)| (&record.document, (project, record.as_ref())));
    let results = cache
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .search(
            query,
            field,
            documents,
            if backend.is_some() {
                limit.max(SEMANTIC_CANDIDATES_MAX)
            } else {
                limit
            },
            backend.is_some(),
        )
        .map_err(|error| SearchTasksError::Query(anyhow::Error::new(error)))?;
    let mut candidates = results.candidates;
    let semantic = rerank(&mut candidates, backend, query, ranker).await;
    let hidden = if semantic {
        candidates.len().saturating_sub(limit)
    } else {
        results.matches.saturating_sub(limit)
    };
    let mut found = Vec::new();
    for candidate in candidates
        .into_iter()
        .filter(|candidate| semantic || candidate.matched)
        .take(limit)
    {
        let (project_index, record) = candidate.value;
        let Some(task) = project_result(
            record,
            request.detail,
            &selected[project_index],
            store,
            projects,
            settings.default_priority(),
        )
        .await?
        else {
            continue;
        };
        found.push(FoundTask {
            task,
            indices: candidate.indices,
        });
    }
    if let Some(filter) = group_filter {
        for found in &mut found {
            mark_project_grouping(&mut found.task, &filter.grouping);
        }
    } else {
        mark_grouping(&mut found, groups).await?;
    }
    Ok(SearchResults { found, hidden })
}

async fn resolve_scope(
    scope: TaskSearchScope,
    projects: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<(Vec<Project>, Option<SearchGroupFilter>), SearchTasksError> {
    match scope {
        TaskSearchScope::Project { id, group } => {
            let project = get_project::execute(
                GetProject::new(id, ProjectStatusFilter::IncludingPaused),
                projects,
            )
            .await?;
            let filter = match group {
                Some(path) => {
                    let grouping = group::read_project_grouping(groups, &project.id).await?;
                    let root = grouping.groups().resolve(&path)?;
                    Some(SearchGroupFilter { grouping, root })
                }
                None => None,
            };
            Ok((vec![project], filter))
        }
        TaskSearchScope::AllProjects => Ok((
            list_projects::execute(ProjectStatusFilter::IncludingPaused, projects)
                .await
                .map_err(|error| SearchTasksError::Projects(anyhow::Error::new(error)))?,
            None,
        )),
    }
}

/// Adds each result's group and fold choice. Results leave `blocked` unset: computing it reads
/// the task index, which would delay seeing external edits that searches observe immediately.
async fn mark_grouping(
    found: &mut [FoundTask],
    groups: &impl TaskGroupStore,
) -> Result<(), SearchTasksError> {
    if found.is_empty() {
        return Ok(());
    }
    let project_ids = found
        .iter()
        .map(|found| found.task.id.project_id().clone())
        .collect();
    let grouping = group::read_grouping(groups, &project_ids).await?;
    for found in found {
        let task = &mut found.task;
        if let Some(grouping) = grouping.get(task.id.project_id()) {
            mark_project_grouping(task, grouping);
        }
    }
    Ok(())
}

fn mark_project_grouping(task: &mut ListedTask, grouping: &ProjectTaskGrouping) {
    task.group = grouping.group_path_of(&task.id);
    task.fold_choice = grouping.fold_choice(&task.id);
}

type Candidate<'a> = pwf_search::Found<(usize, &'a TaskSearchRecord)>;

async fn rerank(
    candidates: &mut Vec<Candidate<'_>>,
    backend: Option<&TaskSearchBackend>,
    query: &str,
    ranker: &impl TaskSearchRanker,
) -> bool {
    let Some(backend) = backend else {
        return false;
    };
    if candidates.iter().any(|candidate| {
        candidate
            .value
            .1
            .summary
            .id
            .as_ref()
            .eq_ignore_ascii_case(query.trim())
    }) {
        return false;
    }
    let titles: Vec<_> = candidates
        .iter()
        .take(SEMANTIC_CANDIDATES_MAX)
        .map(|candidate| {
            let summary = &candidate.value.1.summary;
            (
                summary.id.as_ref(),
                if summary.title.trim().is_empty() {
                    summary.id.as_ref()
                } else {
                    summary.title.as_str()
                },
            )
        })
        .collect();
    let semantic = if let Ok(ids) = ranker.rank(backend, query, &titles, titles.len()).await {
        let offered = titles.iter().map(|(id, _)| (*id).to_owned()).collect();
        retain_semantic_and_heading_matches(candidates, ids, &offered);
        true
    } else {
        false
    };
    // Heading matches lead, so provider-only picks cannot push them past the limit. Within each
    // of the two groups and each status tier, the provider's picks keep its order ahead of the
    // heading matches it left out.
    candidates.sort_by_key(|candidate| {
        let status = candidate.value.1.summary.status;
        (
            semantic && !candidate.heading_matched,
            status.is_closed(),
            status != TaskStatus::Active,
        )
    });
    semantic
}

fn retain_semantic_and_heading_matches(
    candidates: &mut Vec<Candidate<'_>>,
    ids: Vec<String>,
    offered: &HashSet<String>,
) {
    let mut chosen = Vec::new();
    for id in ids.into_iter().filter(|id| offered.contains(id)) {
        if let Some(position) = candidates
            .iter()
            .position(|candidate| candidate.value.1.summary.id.as_ref() == id)
        {
            chosen.push(candidates.remove(position));
        }
    }
    chosen.extend(
        candidates
            .drain(..)
            .filter(|candidate| candidate.heading_matched),
    );
    *candidates = chosen;
}

async fn project_result(
    record: &TaskSearchRecord,
    detail: ListDetail,
    project: &Project,
    store: &impl TaskVault,
    projects: &impl ProjectStore,
    default_priority: PriorityTier,
) -> Result<Option<ListedTask>, SearchTasksError> {
    let mut task = if detail == ListDetail::Summary {
        task_projection::summarize(record.summary.clone(), project.title.clone())
            .map_err(projection_error)?
    } else {
        let Some(record) = store
            .get_task_record_at(project, &record.summary.id, &record.summary.locator)
            .map_err(|error| SearchTasksError::Read(anyhow::Error::new(error)))?
        else {
            return Ok(None);
        };
        let path = project
            .source
            .as_ref()
            .map(pwf_models::project::ProjectSource::value);
        match detail {
            ListDetail::Detailed => task_projection::detailed(record, project.title.clone(), path),
            ListDetail::Preview | ListDetail::Summary => {
                task_projection::preview(record, project.title.clone(), path)
            }
        }
        .map_err(projection_error)?
    };
    task.priority = Some(task.priority.unwrap_or(default_priority));
    if detail.includes_relationship_statuses()
        && let Some(details) = &mut task.details
    {
        let ids = details.blocked_by.as_ref().map_or_default(|ids| {
            ids.iter()
                .map(pwf_models::task::TaskId::project_id)
                .cloned()
                .collect()
        });
        let related = get_projects::execute(&ids, projects)
            .await
            .map_err(|error| SearchTasksError::Projects(anyhow::Error::new(error)))?;
        details.blocked_by_statuses = details
            .blocked_by
            .as_ref()
            .map_or_default(|ids| blocked_by::statuses(ids, store, Some(project), &related));
    }
    Ok(Some(task))
}

fn projection_error(error: task_projection::TaskProjectionError) -> SearchTasksError {
    SearchTasksError::Projection(anyhow::Error::new(error))
}
