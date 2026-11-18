use crate::ports::project_store::ProjectStore;
mod folding;
mod snapshots;

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use pwf_models::{
    project::{Project, ProjectId, ProjectIdSet},
    settings::UserSettings,
    task::{
        BlockedBy, EffortTier, PriorityTier, TaskGroupName, TaskGroupPath, TaskId, TaskStatus,
        TaskTags,
        order::{OrderDirection, OrderField, OrderSpec},
    },
};
use pwf_wire::{
    pagination::CursorPage,
    project::ProjectStatusFilter,
    task::{
        ListDetail, ListTasks, ListedTask, ListedTasks, StatusFilter, TaskListFolding, TaskListRow,
        TaskPageSize, TaskPageToken,
    },
};
use serde::{Deserialize, Serialize};
pub use snapshots::ListTasksSnapshots;

use super::{
    blocked_by::{self, BlockerGraph, ReadBlockerGraphError},
    group::{
        self, ProjectTaskGrouping, ProjectTaskGroups, ReadTaskGroupingError, ResolveTaskGroupError,
    },
    task_claims::TaskClaims,
    task_projection,
};
use crate::{
    ports::{
        project_task_location::ProjectTaskLocationClient,
        task_groups::TaskGroupStore,
        task_vault::TaskVault,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    project::{get_project, get_projects, list_projects},
};

/// Retains invalid requested or persisted tag text for list diagnostics.
#[derive(Debug, thiserror::Error)]
#[error("{source}")]
pub struct TagParseError {
    raw: String,
    #[source]
    source: pwf_models::task::ParseTaskTagsError,
}

impl TagParseError {
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }
}

impl From<pwf_models::task::ParseTaskTagsError> for TagParseError {
    fn from(error: pwf_models::task::ParseTaskTagsError) -> Self {
        Self {
            raw: error.raw().to_string(),
            source: error,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ListTasksError {
    #[error(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error("task read failed: {0}")]
    ReadStore(#[source] anyhow::Error),
    #[error("managed project task path read failed: {0}")]
    ReadProjectTaskPath(#[source] anyhow::Error),
    #[error("task {id} has invalid tags frontmatter: {source}")]
    InvalidTags {
        id: TaskId,
        #[source]
        source: TagParseError,
    },
    #[error(transparent)]
    InvalidTaskProjection(anyhow::Error),
    #[error(transparent)]
    GetProject(#[from] crate::project::get_project::GetProjectError),
    #[error(transparent)]
    QueryProject(anyhow::Error),
    #[error("invalid page token: {reason}")]
    InvalidPageToken { reason: &'static str },
    #[error(transparent)]
    EncodePageToken(anyhow::Error),
    #[error("task-list snapshot storage is unavailable")]
    SnapshotUnavailable,
    #[error(transparent)]
    Grouping(#[from] ReadTaskGroupingError),
    #[error(transparent)]
    Group(#[from] ResolveTaskGroupError),
    #[error("a group filter requires a project")]
    GroupWithoutProject,
}

struct ResolvedListTasks {
    include_paused_projects: bool,
    project: Option<Project>,
    project_scope: Option<ProjectIdSet>,
    all: bool,
    cap: Option<usize>,
    effort: Option<EffortTier>,
    priority: Option<PriorityTier>,
    tags: Option<TaskTags>,
    order: OrderSpec,
    default_order: bool,
    default_priority: PriorityTier,
    status_filter: StatusFilter,
    detail: ListDetail,
    page_size: Option<TaskPageSize>,
    page_token: Option<TaskPageToken>,
    task_ids: Option<BTreeSet<TaskId>>,
    folding: TaskListFolding,
    group: Option<TaskGroupPath>,
}

#[derive(Debug, PartialEq, Eq)]
struct TaskListPage {
    page: CursorPage<TaskListRow, TaskPageToken>,
    /// Rows excluded by the list cap before pagination.
    hidden: usize,
}

#[cqrsy::query]
pub async fn execute(
    query: &ListTasks,
    store: &(impl TaskVault + ProjectTaskLocationClient),
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
    snapshots: &ListTasksSnapshots,
    settings_reader: &impl UserSettingsReader,
    claims: &TaskClaims,
) -> Result<ListedTasks, ListTasksError> {
    let selected = match query.project_id.as_ref() {
        Some(id) => Some(
            get_project::execute(
                pwf_wire::project::GetProject::new(
                    id.clone(),
                    project_status(query.include_paused_projects),
                ),
                project_store,
            )
            .await?,
        ),
        None => None,
    };
    if query.group.is_some() && selected.is_none() {
        return Err(ListTasksError::GroupWithoutProject);
    }
    let settings = settings_reader.load()?;
    let query = resolve_query(query, selected, &settings);
    let binding = page_binding(&query);
    let cursor = query
        .page_token
        .as_ref()
        .map(decode_page_token)
        .transpose()?;
    if let Some(cursor) = &cursor {
        validate_page_cursor(cursor, &binding)?;
    }
    let project_task_path = query
        .project
        .as_ref()
        .map(|project| store.project_task_path(project))
        .transpose()
        .map_err(|source| ListTasksError::ReadProjectTaskPath(anyhow::Error::new(source)))?;
    let mut result = collect_page(
        &query,
        cursor.as_ref(),
        &binding,
        Sources {
            store,
            project_store,
            groups,
        },
        snapshots,
        claims,
    )
    .await?;

    if query.detail.includes_relationship_statuses() {
        let listed_project = query.project.as_ref().map(|project| &project.id);
        let mut project_ids = BTreeSet::new();
        for row in &result.page.items {
            row.for_each_task(&mut |task| {
                let blockers = task
                    .details
                    .as_ref()
                    .and_then(|details| details.blocked_by.as_ref());
                project_ids.extend(
                    blockers
                        .into_iter()
                        .flat_map(BlockedBy::iter)
                        .map(TaskId::project_id)
                        .filter(|id| Some(*id) != listed_project)
                        .cloned(),
                );
            });
        }
        let relationship_projects = get_projects::execute(&project_ids, project_store)
            .await
            .map_err(|error| ListTasksError::QueryProject(anyhow::Error::new(error)))?;
        populate_relationship_statuses(
            &mut result.page.items,
            store,
            query.project.as_ref(),
            &relationship_projects,
        );
    }

    Ok(ListedTasks {
        rows: result.page.items,
        folding: query.folding,
        hidden: result.hidden,
        project: query.project.map(|project| project.title),
        project_task_path,
        status_filter: query.status_filter,
        detail: query.detail,
        next_page_token: result.page.next_key,
    })
}

/// The persistence capabilities one listing reads.
struct Sources<'a, Store, Projects, Groups> {
    store: &'a Store,
    project_store: &'a Projects,
    groups: &'a Groups,
}

async fn collect_page<Store: TaskVault, Projects: ProjectStore, Groups: TaskGroupStore>(
    query: &ResolvedListTasks,
    cursor: Option<&PageCursor>,
    binding: &str,
    sources: Sources<'_, Store, Projects, Groups>,
    snapshots: &ListTasksSnapshots,
    claims: &TaskClaims,
) -> Result<TaskListPage, ListTasksError> {
    let Sources {
        store,
        project_store,
        groups,
    } = sources;
    if let Some(cursor) = cursor.filter(|cursor| cursor.snapshot.is_some()) {
        return snapshots.page(cursor, query.page_size);
    }
    let projects = if query.project.is_some() {
        Vec::new()
    } else {
        let mut projects =
            list_projects::execute(project_status(query.include_paused_projects), project_store)
                .await
                .map_err(|error| ListTasksError::QueryProject(anyhow::Error::new(error)))?;
        if let Some(scope) = &query.project_scope {
            projects.retain(|project| scope.contains(&project.id));
        }
        projects
    };
    let running = claims.task_ids();
    let tasks = materialize_tasks(query, store, &projects, &running)?;
    let scanned = query
        .project
        .as_ref()
        .map_or(projects.as_slice(), std::slice::from_ref);
    let rows = fold_rows(
        query,
        tasks,
        &running,
        scanned,
        store,
        project_store,
        groups,
    )
    .await?;
    let (mut rows, hidden) = apply_cap(rows, query.cap);
    if query.detail != ListDetail::Summary {
        rows = load_contents(rows, query, store, &projects)?;
    }
    if cursor.is_none() {
        snapshots.first_page(rows, hidden, query.page_size, binding)
    } else {
        let page = apply_page(
            rows,
            query.page_size,
            cursor.map(|cursor| &cursor.after),
            binding,
        )?;
        Ok(TaskListPage { page, hidden })
    }
}

/// Marks blocked tasks and their groups, then folds them into rows unless the listing is flat.
async fn fold_rows<Store: TaskVault>(
    query: &ResolvedListTasks,
    tasks: Vec<ListedTask>,
    running: &BTreeSet<TaskId>,
    scanned: &[Project],
    store: &Store,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<Vec<TaskListRow>, ListTasksError> {
    let mut grouped_projects: BTreeSet<ProjectId> = tasks
        .iter()
        .map(|task| task.id.project_id().clone())
        .collect();
    grouped_projects.extend(query.project.as_ref().map(|project| project.id.clone()));
    let grouping = group::read_grouping(groups, &grouped_projects).await?;
    let root = match (&query.group, &query.project) {
        (Some(path), Some(project)) => Some(grouping.get(&project.id).map_or_else(
            || ProjectTaskGroups::default().resolve(path),
            |grouping| grouping.groups().resolve(path),
        )?),
        _ => None,
    };
    let graph = BlockerGraph::read(
        tasks.iter().map(|task| &task.id),
        scanned,
        store,
        project_store,
    )
    .await
    .map_err(|ReadBlockerGraphError(source)| ListTasksError::ReadStore(source))?;
    let order_ranks = order_ranks(&tasks, query.order, query.default_order, running);
    let mut foldable = Vec::with_capacity(tasks.len());
    for (mut task, order_rank) in tasks.into_iter().zip(order_ranks) {
        let project_grouping = grouping.get(task.id.project_id());
        let task_group = project_grouping.and_then(|grouping| task_group(grouping, &task.id));
        if let Some(root) = &root {
            let in_subtree = match (&task_group, project_grouping) {
                (Some(task_group), Some(grouping)) => grouping.groups().is_within(task_group, root),
                _ => false,
            };
            if !in_subtree {
                continue;
            }
        }
        let unresolved_blockers = graph.unresolved_blockers(&task.id);
        task.blocked = !unresolved_blockers.is_empty();
        task.group = task_group
            .as_ref()
            .and_then(|name| project_grouping.and_then(|grouping| grouping.groups().path(name)));
        task.fold_choice = project_grouping.and_then(|grouping| grouping.fold_choice(&task.id));
        foldable.push(folding::FoldingTask {
            running: running.contains(&task.id),
            task,
            group: task_group,
            unresolved_blockers,
            order_rank,
        });
    }
    let expanded = match query.folding {
        TaskListFolding::Flat => {
            return Ok(foldable
                .into_iter()
                .map(|task| TaskListRow::task(task.task))
                .collect());
        }
        TaskListFolding::Tree => true,
        TaskListFolding::Folded => root.is_some(),
    };
    let trees: BTreeMap<ProjectId, ProjectTaskGroups> = grouping
        .into_iter()
        .map(|(project, grouping)| (project, grouping.groups().clone()))
        .collect();
    Ok(folding::fold(foldable, &trees, root.as_ref(), expanded))
}

/// The task's group when its project's tree knows it.
fn task_group(grouping: &ProjectTaskGrouping, task: &TaskId) -> Option<TaskGroupName> {
    grouping
        .group_of(task)
        .filter(|name| grouping.groups().contains(name))
        .cloned()
}

/// Drops a whole row if any selected task disappeared or no longer matches the filters.
fn load_contents(
    rows: Vec<TaskListRow>,
    query: &ResolvedListTasks,
    store: &impl TaskVault,
    projects: &[Project],
) -> Result<Vec<TaskListRow>, ListTasksError> {
    let mut loaded = Vec::with_capacity(rows.len());
    for mut row in rows {
        let mut contents = BTreeMap::<TaskId, (ListedTask, usize)>::new();
        let mut missing = false;
        let mut failure = None;
        row.for_each_task(&mut |task| {
            if missing || failure.is_some() {
                return;
            }
            match contents.entry(task.id.clone()) {
                Entry::Occupied(mut entry) => entry.get_mut().1 += 1,
                Entry::Vacant(entry) => match load_content(task, query, store, projects) {
                    Ok(Some(content)) => {
                        entry.insert((content, 1));
                    }
                    Ok(None) => missing = true,
                    Err(error) => failure = Some(error),
                },
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        if missing {
            continue;
        }
        row.for_each_task_mut(&mut |task| {
            let Entry::Occupied(mut entry) = contents.entry(task.id.clone()) else {
                return;
            };
            entry.get_mut().1 -= 1;
            // Group representatives also occur among tree members; only those copies clone.
            let content = if entry.get().1 == 0 {
                entry.remove().0
            } else {
                entry.get().0.clone()
            };
            *task = ListedTask {
                blocked: task.blocked,
                group: task.group.take(),
                fold_choice: task.fold_choice,
                ..content
            };
        });
        loaded.push(row);
    }
    Ok(loaded)
}

fn load_content(
    task: &ListedTask,
    query: &ResolvedListTasks,
    store: &impl TaskVault,
    projects: &[Project],
) -> Result<Option<ListedTask>, ListTasksError> {
    let project = query
        .project
        .as_ref()
        .or_else(|| {
            projects
                .iter()
                .find(|project| &project.id == task.id.project_id())
        })
        .ok_or_else(|| {
            ListTasksError::QueryProject(anyhow::anyhow!("No project for task {}", task.id))
        })?;
    let Some(record) = store
        .get_task_record_at(project, &task.id, &task.file_path)
        .map_err(|error| ListTasksError::ReadStore(anyhow::Error::new(error)))?
    else {
        return Ok(None);
    };
    if !query.status_filter.includes(record.status) {
        return Ok(None);
    }
    let project_path = project
        .source
        .as_ref()
        .map(pwf_models::project::ProjectSource::value);
    let mut content = if query.detail == ListDetail::Detailed {
        task_projection::detailed(record, project.title.clone(), project_path)
    } else {
        task_projection::preview(record, project.title.clone(), project_path)
    }
    .map_err(|error| ListTasksError::InvalidTaskProjection(anyhow::Error::new(error)))?;
    content.priority = Some(content.priority.unwrap_or(query.default_priority));
    if !metadata_matches(&content, query) || !tags_match(&content, query.tags.as_ref())? {
        return Ok(None);
    }
    Ok(Some(content))
}

fn materialize_tasks(
    query: &ResolvedListTasks,
    store: &impl TaskVault,
    projects: &[Project],
    running: &BTreeSet<TaskId>,
) -> Result<Vec<ListedTask>, ListTasksError> {
    let mut tasks = collect_list_tasks(query, store, projects)?;
    for task in &mut tasks {
        task.priority = Some(task.priority.unwrap_or(query.default_priority));
    }
    tasks.retain(|task| metadata_matches(task, query));
    tasks = retain_matching_tags(tasks, query.tags.as_ref())?;
    if query.default_order {
        sort_by_default_order(&mut tasks, query.order, running);
    } else {
        sort_by_order(&mut tasks, query.order);
    }
    Ok(tasks)
}

fn populate_relationship_statuses(
    rows: &mut [TaskListRow],
    store: &impl TaskVault,
    selected_project: Option<&Project>,
    projects: &[Project],
) {
    for row in rows {
        row.for_each_task_mut(&mut |task| {
            let Some(details) = task.details.as_mut() else {
                return;
            };
            details.blocked_by_statuses =
                details.blocked_by.as_ref().map_or_else(Vec::new, |value| {
                    blocked_by::statuses(value, store, selected_project, projects)
                });
        });
    }
}

fn retain_matching_tags(
    tasks: Vec<ListedTask>,
    requested: Option<&TaskTags>,
) -> Result<Vec<ListedTask>, ListTasksError> {
    let Some(requested) = requested else {
        return Ok(tasks);
    };
    let mut matched = Vec::with_capacity(tasks.len());
    for task in tasks {
        if tags_match(&task, Some(requested))? {
            matched.push(task);
        }
    }
    Ok(matched)
}

fn tags_match(task: &ListedTask, requested: Option<&TaskTags>) -> Result<bool, ListTasksError> {
    let Some(requested) = requested else {
        return Ok(true);
    };
    let Some(raw) = task.tags.as_ref() else {
        return Ok(false);
    };
    let stored = TaskTags::parse_frontmatter(raw.as_ref()).map_err(|source| {
        ListTasksError::InvalidTags {
            id: task.id.clone(),
            source: source.into(),
        }
    })?;
    Ok(requested
        .iter()
        .all(|requested| stored.iter().any(|stored| stored == requested)))
}

fn resolve_query(
    query: &ListTasks,
    project: Option<Project>,
    settings: &UserSettings,
) -> ResolvedListTasks {
    let all = query.all;
    let cap = query
        .number
        .map(pwf_wire::task::TaskListLimit::get)
        .or((!all).then_some(settings.default_list_page_size().get()));
    let order = query.order.unwrap_or(settings.default_sort_order());
    let status_filter = query.status.unwrap_or(if all {
        StatusFilter::All
    } else {
        StatusFilter::default()
    });

    ResolvedListTasks {
        include_paused_projects: query.include_paused_projects,
        project,
        project_scope: query.project_scope.clone(),
        all,
        cap,
        effort: query.effort,
        priority: query.priority,
        tags: query.tags.clone(),
        order,
        default_order: query.order.is_none(),
        default_priority: settings.default_priority(),
        status_filter,
        detail: query.detail,
        page_size: query.page_size,
        page_token: query.page_token.clone(),
        task_ids: query.task_ids.clone(),
        folding: query.folding,
        group: query.group.clone(),
    }
}

#[derive(Debug)]
struct PageCursor {
    binding: String,
    after: TaskId,
    snapshot: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct EncodedPageCursor {
    version: u8,
    binding: String,
    after: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    snapshot: Option<String>,
}

fn validate_page_cursor(cursor: &PageCursor, binding: &str) -> Result<(), ListTasksError> {
    if cursor.binding != binding {
        return Err(ListTasksError::InvalidPageToken {
            reason: "filters or ordering changed",
        });
    }
    Ok(())
}

fn page_binding(query: &ResolvedListTasks) -> String {
    let mut hasher = blake3::Hasher::new();
    let project = query
        .project
        .as_ref()
        .map_or("<all>", |project| project.id.as_ref());
    digest_field(&mut hasher, "project", project);
    digest_field(
        &mut hasher,
        "include_paused_projects",
        if query.include_paused_projects {
            "true"
        } else {
            "false"
        },
    );
    if let Some(scope) = &query.project_scope {
        let mut ids: Vec<&str> = scope.iter().map(AsRef::as_ref).collect();
        ids.sort_unstable();
        for id in ids {
            digest_field(&mut hasher, "project_scope", id);
        }
    }
    digest_field(&mut hasher, "all", if query.all { "true" } else { "false" });
    digest_field(
        &mut hasher,
        "cap",
        &query
            .cap
            .map_or_else(|| "all".to_string(), |cap| cap.to_string()),
    );
    digest_optional_field(
        &mut hasher,
        "effort",
        query.effort.as_ref().map(AsRef::as_ref),
    );
    digest_field(
        &mut hasher,
        "default_priority",
        query.default_priority.as_ref(),
    );
    digest_optional_field(
        &mut hasher,
        "priority",
        query.priority.as_ref().map(AsRef::as_ref),
    );
    if let Some(tags) = &query.tags {
        for tag in tags.iter() {
            digest_field(&mut hasher, "tag", tag.as_ref());
        }
    }
    if let Some(task_ids) = &query.task_ids {
        digest_field(&mut hasher, "task_ids", "restricted");
        for task_id in task_ids {
            digest_field(&mut hasher, "task_id", task_id.as_ref());
        }
    }
    digest_field(&mut hasher, "order_field", query.order.field.as_ref());
    digest_field(
        &mut hasher,
        "default_order",
        if query.default_order { "true" } else { "false" },
    );
    digest_field(
        &mut hasher,
        "order_direction",
        query.order.direction.as_ref(),
    );
    digest_field(
        &mut hasher,
        "status",
        status_filter_name(query.status_filter),
    );
    digest_field(&mut hasher, "detail", list_detail_name(query.detail));
    digest_field(&mut hasher, "folding", list_folding_name(query.folding));
    digest_optional_field(
        &mut hasher,
        "group",
        query.group.as_ref().map(ToString::to_string).as_deref(),
    );
    digest_field(
        &mut hasher,
        "page_size",
        &query
            .page_size
            .map_or_else(|| "unpaged".to_string(), |size| size.get().to_string()),
    );
    hasher.finalize().to_hex().to_string()
}

fn digest_optional_field(hasher: &mut blake3::Hasher, name: &str, value: Option<&str>) {
    digest_field(hasher, name, value.unwrap_or("<absent>"));
}

fn digest_field(hasher: &mut blake3::Hasher, name: &str, value: &str) {
    hasher.update(&digest_length(name.len()));
    hasher.update(name.as_bytes());
    hasher.update(&digest_length(value.len()));
    hasher.update(value.as_bytes());
}

fn digest_length(length: usize) -> [u8; 8] {
    u64::try_from(length).unwrap_or(u64::MAX).to_le_bytes()
}

fn apply_page(
    rows: Vec<TaskListRow>,
    page_size: Option<TaskPageSize>,
    after: Option<&TaskId>,
    binding: &str,
) -> Result<CursorPage<TaskListRow, TaskPageToken>, ListTasksError> {
    let Some(page_size) = page_size else {
        return Ok(CursorPage {
            items: rows,
            next_key: None,
        });
    };
    let start = after.map_or(Ok(0), |after| {
        rows.iter()
            .position(|row| row.key() == after)
            .map(|index| index + 1)
            .ok_or(ListTasksError::InvalidPageToken {
                reason: "cursor task is no longer present",
            })
    })?;
    let end = start.saturating_add(page_size.get()).min(rows.len());
    let next_page_token = if end < rows.len() {
        rows.get(end - 1)
            .map(|row| encode_page_token(binding, row.key(), None))
            .transpose()?
    } else {
        None
    };
    Ok(CursorPage {
        items: rows.into_iter().skip(start).take(end - start).collect(),
        next_key: next_page_token,
    })
}

fn encode_page_token(
    binding: &str,
    after: &TaskId,
    snapshot: Option<&str>,
) -> Result<TaskPageToken, ListTasksError> {
    let payload = serde_json::to_vec(&EncodedPageCursor {
        version: if snapshot.is_some() { 2 } else { 1 },
        binding: binding.to_string(),
        after: after.to_string(),
        snapshot: snapshot.map(str::to_string),
    })
    .map_err(|error| ListTasksError::EncodePageToken(anyhow::Error::new(error)))?;
    TaskPageToken::try_new(URL_SAFE_NO_PAD.encode(payload))
        .map_err(|error| ListTasksError::EncodePageToken(anyhow::Error::new(error)))
}

fn decode_page_token(token: &TaskPageToken) -> Result<PageCursor, ListTasksError> {
    let payload =
        URL_SAFE_NO_PAD
            .decode(token.as_ref())
            .map_err(|_| ListTasksError::InvalidPageToken {
                reason: "malformed encoding",
            })?;
    let cursor: EncodedPageCursor =
        serde_json::from_slice(&payload).map_err(|_| ListTasksError::InvalidPageToken {
            reason: "malformed payload",
        })?;
    if !matches!((cursor.version, &cursor.snapshot), (1, None) | (2, Some(_))) {
        return Err(ListTasksError::InvalidPageToken {
            reason: "unsupported version",
        });
    }
    let after = TaskId::try_new(cursor.after).map_err(|_| ListTasksError::InvalidPageToken {
        reason: "invalid cursor task",
    })?;
    Ok(PageCursor {
        binding: cursor.binding,
        after,
        snapshot: cursor.snapshot,
    })
}

fn status_filter_name(status: StatusFilter) -> &'static str {
    match status {
        StatusFilter::Exact(status) => status.as_str(),
        StatusFilter::All => "all",
    }
}

fn list_folding_name(folding: TaskListFolding) -> &'static str {
    match folding {
        TaskListFolding::Folded => "folded",
        TaskListFolding::Tree => "tree",
        TaskListFolding::Flat => "flat",
    }
}

fn list_detail_name(detail: ListDetail) -> &'static str {
    match detail {
        ListDetail::Summary => "summary",
        ListDetail::Detailed => "detailed",
        ListDetail::Preview => "preview",
    }
}

/// Reads and enriches listable lifecycle records from one project or every project in name order.
fn collect_list_tasks(
    query: &ResolvedListTasks,
    store: &impl TaskVault,
    projects: &[Project],
) -> Result<Vec<ListedTask>, ListTasksError> {
    let scan = query
        .project
        .as_ref()
        .map_or(projects, std::slice::from_ref);

    let mut tasks = Vec::new();
    for project in scan {
        tasks.extend(collect_project_tasks(query, store, project)?);
    }
    Ok(tasks)
}

fn collect_project_tasks(
    query: &ResolvedListTasks,
    store: &impl TaskVault,
    project: &Project,
) -> Result<Vec<ListedTask>, ListTasksError> {
    store
        .list_task_summaries(project)
        .map_err(|error| ListTasksError::ReadStore(anyhow::Error::new(error)))?
        .into_iter()
        .filter(|record| query.status_filter.includes(record.status))
        .map(|record| {
            task_projection::summarize(record, project.title.clone())
                .map_err(|error| ListTasksError::InvalidTaskProjection(anyhow::Error::new(error)))
        })
        .collect()
}

fn metadata_matches(task: &ListedTask, query: &ResolvedListTasks) -> bool {
    query.status_filter.includes(task.status)
        && effort_matches(task, query.effort)
        && priority_matches(task, query.priority)
        && query
            .task_ids
            .as_ref()
            .is_none_or(|task_ids| task_ids.contains(&task.id))
}

fn effort_matches(task: &ListedTask, wanted: Option<EffortTier>) -> bool {
    wanted.is_none_or(|wanted| task.effort == Some(wanted))
}

fn priority_matches(task: &ListedTask, wanted: Option<PriorityTier>) -> bool {
    wanted.is_none_or(|wanted| task.priority == Some(wanted))
}

fn sort_by_default_order(tasks: &mut [ListedTask], order: OrderSpec, running: &BTreeSet<TaskId>) {
    let mut running_count = 0;
    let mut active_count = 0;
    for index in 0..tasks.len() {
        if tasks[index].status != TaskStatus::Active {
            continue;
        }
        tasks.swap(active_count, index);
        if running.contains(&tasks[active_count].id) {
            tasks.swap(running_count, active_count);
            running_count += 1;
        }
        active_count += 1;
    }
    let (running, remaining) = tasks.split_at_mut(running_count);
    let (active, remaining) = remaining.split_at_mut(active_count - running_count);
    for group in [running, active, remaining] {
        sort_by_order(group, order);
    }
}

fn sort_by_order(tasks: &mut [ListedTask], order: OrderSpec) {
    match order.field {
        OrderField::Created => tasks.sort_by(|a, b| {
            let ascending = a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id));
            match order.direction {
                OrderDirection::Asc => ascending,
                OrderDirection::Desc => ascending.reverse(),
            }
        }),
        OrderField::Id => tasks.sort_by(|a, b| {
            let ascending =
                a.id.number()
                    .cmp(&b.id.number())
                    .then_with(|| a.id.cmp(&b.id));
            match order.direction {
                OrderDirection::Asc => ascending,
                OrderDirection::Desc => ascending.reverse(),
            }
        }),
        OrderField::Priority => tasks.sort_by(|a, b| {
            directed_cmp(order.direction, a.priority.cmp(&b.priority))
                .then_with(|| id_desc_cmp(a, b))
        }),
        OrderField::Title => {
            // Stable title sorting preserves descending IDs for equal keys.
            tasks.sort_unstable_by(id_desc_cmp);
            match order.direction {
                OrderDirection::Asc => {
                    tasks.sort_by_cached_key(|task| task.heading.as_ref().to_lowercase());
                }
                OrderDirection::Desc => tasks.sort_by_cached_key(|task| {
                    std::cmp::Reverse(task.heading.as_ref().to_lowercase())
                }),
            }
        }
        OrderField::Effort => tasks.sort_by(|a, b| {
            let effort = match (a.effort, b.effort) {
                (Some(a), Some(b)) => directed_cmp(order.direction, a.cmp(&b)),
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, None) => std::cmp::Ordering::Equal,
            };
            effort.then_with(|| id_desc_cmp(a, b))
        }),
        OrderField::ProjectId => tasks.sort_by(|a, b| {
            let project_cmp = match order.direction {
                OrderDirection::Asc => a.project.cmp(&b.project),
                OrderDirection::Desc => b.project.cmp(&a.project),
            };
            project_cmp
                .then_with(|| b.id.number().cmp(&a.id.number()))
                .then_with(|| b.id.cmp(&a.id))
        }),
    }
}

/// Each sorted task's order rank: the position of the first task it ties with on the list
/// order's keys, so tasks that only the ID tie-break separates share a rank.
fn order_ranks(
    tasks: &[ListedTask],
    order: OrderSpec,
    default_order: bool,
    running: &BTreeSet<TaskId>,
) -> Vec<usize> {
    let tier = |task: &ListedTask| default_order.then(|| default_order_tier(task, running));
    let mut ranks: Vec<usize> = Vec::with_capacity(tasks.len());
    for (position, task) in tasks.iter().enumerate() {
        let rank = match position.checked_sub(1) {
            Some(previous)
                if tier(&tasks[previous]) == tier(task)
                    && order_keys_tie(order, &tasks[previous], task) =>
            {
                ranks[previous]
            }
            _ => position,
        };
        ranks.push(rank);
    }
    ranks
}

/// The default order's precedence: running tasks, then other active tasks, then the rest.
fn default_order_tier(task: &ListedTask, running: &BTreeSet<TaskId>) -> u8 {
    match task.status {
        TaskStatus::Active if running.contains(&task.id) => 0,
        TaskStatus::Active => 1,
        _ => 2,
    }
}

/// Whether [`sort_by_order`] compares two tasks equal before its ID tie-break.
fn order_keys_tie(order: OrderSpec, a: &ListedTask, b: &ListedTask) -> bool {
    match order.field {
        OrderField::Created => a.created == b.created,
        OrderField::Id => a.id == b.id,
        OrderField::Priority => a.priority == b.priority,
        OrderField::Title => a.heading.as_ref().to_lowercase() == b.heading.as_ref().to_lowercase(),
        OrderField::Effort => a.effort == b.effort,
        OrderField::ProjectId => a.project == b.project,
    }
}

fn id_desc_cmp(a: &ListedTask, b: &ListedTask) -> std::cmp::Ordering {
    b.id.number()
        .cmp(&a.id.number())
        .then_with(|| b.id.cmp(&a.id))
}

fn directed_cmp(direction: OrderDirection, ascending: std::cmp::Ordering) -> std::cmp::Ordering {
    match direction {
        OrderDirection::Asc => ascending,
        OrderDirection::Desc => ascending.reverse(),
    }
}

fn apply_cap(rows: Vec<TaskListRow>, cap: Option<usize>) -> (Vec<TaskListRow>, usize) {
    let Some(cap) = cap else {
        return (rows, 0);
    };
    if rows.len() <= cap {
        return (rows, 0);
    }

    let hidden = rows.len() - cap;
    let mut kept = rows;
    kept.truncate(cap);
    (kept, hidden)
}

fn project_status(include_paused: bool) -> ProjectStatusFilter {
    if include_paused {
        ProjectStatusFilter::IncludingPaused
    } else {
        ProjectStatusFilter::ActiveOnly
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn order_ranks_are_shared_only_by_tasks_the_id_tie_break_separates() {
        let listed = |id: &str, status: TaskStatus, priority: PriorityTier| {
            let mut task = task_projection::summarize(
                crate::ports::task_vault::TaskSummaryRecord::from(crate::testing::task_record(id)),
                pwf_models::project::ProjectName::try_new("foo").unwrap(),
            )
            .unwrap();
            task.status = status;
            task.priority = Some(priority);
            task
        };
        let tasks = [
            listed("FOO-0009", TaskStatus::Active, PriorityTier::Medium),
            listed("FOO-0008", TaskStatus::Active, PriorityTier::Medium),
            listed("FOO-0007", TaskStatus::Active, PriorityTier::Medium),
            listed("FOO-0006", TaskStatus::Active, PriorityTier::Low),
            listed("FOO-0005", TaskStatus::Backlog, PriorityTier::Low),
        ];
        let running = BTreeSet::from([TaskId::try_new("FOO-0009").unwrap()]);
        let priority: OrderSpec = "priority:desc".parse().unwrap();
        assert_eq!(
            order_ranks(&tasks, priority, true, &running),
            [0, 1, 1, 3, 4]
        );
        assert_eq!(
            order_ranks(&tasks, priority, false, &running),
            [0, 0, 0, 3, 3]
        );
        assert_eq!(
            order_ranks(&tasks, "title".parse().unwrap(), false, &running),
            [0, 0, 0, 0, 0]
        );
        assert_eq!(
            order_ranks(&tasks, "id".parse().unwrap(), false, &running),
            [0, 1, 2, 3, 4]
        );
    }
    #[test]
    fn cursor_decoding_rejects_invalid_versions_and_task_ids() {
        use base64::Engine as _;
        for payload in [
            r#"{"version":1,"binding":"query","after":"FOO-0001","snapshot":"id"}"#,
            r#"{"version":2,"binding":"query","after":"FOO-0001"}"#,
            r#"{"version":1,"binding":"query","after":"invalid"}"#,
        ] {
            let token =
                pwf_wire::task::TaskPageToken::try_new(super::URL_SAFE_NO_PAD.encode(payload))
                    .unwrap();
            assert!(matches!(
                super::decode_page_token(&token),
                Err(ListTasksError::InvalidPageToken { .. })
            ));
        }
    }
}
