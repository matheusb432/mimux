use anyhow::Context as _;
use gtl_models::{
    projects::{
        catalogue::{
            PROJECTS_MAX, Project, ProjectDirectorySource, ProjectId, ProjectStatus,
            ProjectStatusFilter,
        },
        scope::ProjectScope,
    },
    settings::ProjectsSort,
};
use gtl_wire::viewer::projects::{
    ListViewerProjects, ViewerProject, ViewerProjectPage, ViewerProjectsCursor,
};
use sqlx::{Connection as _, QueryBuilder, Sqlite, SqliteConnection};

use super::catalogue::{ProjectCatalogueError, paused_filter, with_catalogue};

/// One managed project row as stored, before its fields become domain values.
#[derive(sqlx::FromRow)]
struct ViewerProjectRow {
    id: String,
    title: String,
    source_value: String,
    comparison_branch: String,
    paused: bool,
    favorite: bool,
}

/// A page row: the project and its 1-based position in the requested order.
#[derive(sqlx::FromRow)]
struct ViewerProjectPageRow {
    #[sqlx(flatten)]
    project: ViewerProjectRow,
    position: i64,
}

const fn status_predicate(filter: ProjectStatusFilter) -> &'static str {
    match filter {
        ProjectStatusFilter::Active => "p.paused = 0",
        ProjectStatusFilter::Paused => "p.paused = 1",
        ProjectStatusFilter::All => "TRUE",
    }
}

/// Restricts `p.id` to `scope`, when one is given, with one bound parameter per ID.
fn push_scope_predicate(builder: &mut QueryBuilder<Sqlite>, scope: Option<&ProjectScope>) {
    let Some(scope) = scope else {
        return;
    };
    builder.push(" AND p.id IN (");
    let mut ids = builder.separated(", ");
    for id in scope.as_slice() {
        ids.push_bind(id.as_ref().to_owned());
    }
    ids.push_unseparated(")");
}

async fn count_projects(
    filter: ProjectStatusFilter,
    scope: Option<&ProjectScope>,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<u32> {
    let mut builder = with_catalogue(catalogue);
    builder.push(
        " SELECT count(*) FROM catalogue p JOIN git_project_settings s ON s.project_id = p.id WHERE ",
    );
    builder.push(status_predicate(filter));
    push_scope_predicate(&mut builder, scope);
    let count = builder
        .build_query_scalar::<i64>()
        .fetch_one(&mut *connection)
        .await?;
    Ok(u32::try_from(count)?)
}

/// The git projects' rows, joined to their settings and, when `stale_only`, only those whose
/// indexed status is missing or stale, in the order the status index wants them refreshed.
async fn project_rows(
    catalogue: &[Project],
    stale_only: bool,
    connection: &mut SqliteConnection,
) -> Result<Vec<ViewerProjectRow>, sqlx::Error> {
    let mut builder = with_catalogue(catalogue);
    builder.push(
        " SELECT p.id, p.title, p.source_value, s.comparison_branch, p.paused, s.favorite
        FROM catalogue p JOIN git_project_settings s ON s.project_id = p.id",
    );
    if stale_only {
        builder.push(
            " LEFT JOIN git_project_status_index i ON i.project_id = p.id
            WHERE i.project_id IS NULL OR i.source_value != p.source_value
               OR i.comparison_branch != s.comparison_branch OR i.checked_at < unixepoch() - 60
            ORDER BY i.checked_at, p.id",
        );
    } else {
        builder.push(" ORDER BY p.id");
    }
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(PROJECTS_MAX) + 1)
        .build_query_as::<ViewerProjectRow>()
        .fetch_all(connection)
        .await
}

fn select_projects(
    rows: Vec<ViewerProjectRow>,
    filter: ProjectStatusFilter,
    scope: Option<&ProjectScope>,
) -> anyhow::Result<Vec<ViewerProject>> {
    let paused = paused_filter(filter);
    let mut projects = rows
        .into_iter()
        .filter(|row| paused.is_none_or(|paused| row.paused == paused))
        .map(read_project)
        .collect::<anyhow::Result<Vec<_>>>()?;
    projects.retain(|project| scope.is_none_or(|scope| scope.contains(&project.id)));
    Ok(projects)
}

/// Lists every git project among `catalogue` matching `filter`, and `scope` when one is given,
/// in project-ID order.
pub async fn by_status(
    filter: ProjectStatusFilter,
    scope: Option<&ProjectScope>,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> Result<Vec<ViewerProject>, ProjectCatalogueError> {
    let rows = project_rows(catalogue, false, connection).await?;
    if rows.len() > usize::from(PROJECTS_MAX) {
        return Err(ProjectCatalogueError::LimitExceeded);
    }
    select_projects(rows, filter, scope).map_err(ProjectCatalogueError::InvalidData)
}

/// Lists the projects matching `filter` and `scope` whose indexed status is missing or stale.
pub async fn status_refresh_candidates(
    filter: ProjectStatusFilter,
    scope: Option<&ProjectScope>,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<Vec<ViewerProject>> {
    let rows = project_rows(catalogue, true, connection).await?;
    select_projects(rows, filter, scope)
}

/// Pages through `request`, narrowed to `scope` when one is given.
#[derive(Debug, Clone)]
pub struct ScopedViewerProjects {
    pub request: ListViewerProjects,
    pub scope: Option<ProjectScope>,
}

/// The `ordered` window's sort keys after favorites, for `sort`.
const fn sort_order(sort: Option<ProjectsSort>) -> &'static str {
    match sort {
        None => "id",
        Some(ProjectsSort::Changes) => {
            "changes_priority DESC, commits_ahead DESC, title COLLATE NOCASE, id"
        }
        Some(ProjectsSort::ChangesAscending) => {
            "changes_priority = -1, changes_priority, commits_ahead, title COLLATE NOCASE, id"
        }
        Some(ProjectsSort::Name) => "title COLLATE NOCASE, id",
        Some(ProjectsSort::NameDescending) => "title COLLATE NOCASE DESC, id",
        Some(ProjectsSort::Branch) => {
            "branch IS NULL, branch COLLATE NOCASE, title COLLATE NOCASE, id"
        }
        Some(ProjectsSort::BranchDescending) => {
            "branch IS NULL, branch COLLATE NOCASE DESC, title COLLATE NOCASE, id"
        }
    }
}

#[cqrsy::query]
pub async fn execute(
    query: &ScopedViewerProjects,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<ViewerProjectPage> {
    let (request, scope) = (&query.request, query.scope.as_ref());
    let mut transaction = connection.begin().await?;
    let total = count_projects(request.status, scope, catalogue, &mut transaction).await?;
    let page_size = request.page_size.into_inner();
    let (cursor, reverse, limit) = match &request.cursor {
        ViewerProjectsCursor::First => (None, false, page_size),
        ViewerProjectsCursor::After(id) => (Some((">", id)), false, page_size),
        ViewerProjectsCursor::Before(id) => (Some(("<", id)), true, page_size),
        ViewerProjectsCursor::Last => (None, true, (total.saturating_sub(1) % page_size) + 1),
    };
    let mut builder = with_catalogue(catalogue);
    builder.push(
        ", indexed AS (
            SELECT p.id, p.title, p.source_value, s.comparison_branch,
                p.paused, s.favorite, i.branch, i.commits_ahead,
                CASE WHEN i.commits_ahead > 0 OR i.tracked_changes = 1 OR i.untracked_changes = 1
                     THEN 4 * coalesce(i.commits_ahead > 0, 0) + 2 * coalesce(i.tracked_changes, 0) + coalesce(i.untracked_changes, 0)
                     WHEN i.commits_ahead IS NOT NULL AND i.tracked_changes IS NOT NULL THEN 0
                     ELSE -1 END AS changes_priority
            FROM catalogue p JOIN git_project_settings s ON s.project_id = p.id
            LEFT JOIN git_project_status_index i ON i.project_id = p.id
                AND i.source_value = p.source_value AND i.comparison_branch = s.comparison_branch
            WHERE ",
    );
    builder.push(status_predicate(request.status));
    push_scope_predicate(&mut builder, scope);
    builder
        .push(
            "), ordered AS (SELECT *, row_number() OVER (ORDER BY favorite DESC, ",
        )
        .push(sort_order(request.sort))
        .push(
            ") AS position FROM indexed)
         SELECT id, title, source_value, comparison_branch, paused, favorite, position FROM ordered",
        );
    if let Some((comparison, id)) = cursor {
        let id = id.as_ref();
        if request.sort.is_none() {
            builder
                .push(" WHERE (-favorite, id) ")
                .push(comparison)
                .push(" (-coalesce((SELECT favorite FROM git_project_settings WHERE project_id = ")
                .push_bind(id.to_owned())
                .push("), 0), ")
                .push_bind(id.to_owned())
                .push(")");
        } else {
            builder
                .push(" WHERE position ")
                .push(comparison)
                .push(" (SELECT position FROM ordered WHERE id = ")
                .push_bind(id.to_owned())
                .push(")");
        }
    }
    builder
        .push(if reverse {
            " ORDER BY position DESC LIMIT "
        } else {
            " ORDER BY position ASC LIMIT "
        })
        .push_bind(i64::from(limit));
    let rows = builder
        .build_query_as::<ViewerProjectPageRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;
    let mut projects = Vec::with_capacity(rows.len());
    let mut count_before = total;
    for row in rows {
        let position = u32::try_from(row.position)?;
        count_before = count_before.min(position - 1);
        projects.push(read_project(row.project)?);
    }
    if reverse {
        projects.reverse();
        if projects.is_empty() {
            count_before = 0;
        }
    }
    ViewerProjectPage::try_new(projects, total, count_before)
        .map(|page| page.with_scoped(scope.is_some()))
        .context("invalid sorted project page")
}

/// The git project `id` among `catalogue`, active or paused.
pub async fn get_project(
    id: &ProjectId,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ViewerProject>> {
    let Some(project) = catalogue.iter().find(|project| project.id == *id) else {
        return Ok(None);
    };
    let settings = sqlx::query!(
        r#"SELECT comparison_branch, favorite AS "favorite!: bool"
        FROM git_project_settings WHERE project_id = ?1"#,
        id.as_ref(),
    )
    .fetch_optional(&mut *connection)
    .await?;
    settings
        .map(|settings| {
            read_project(ViewerProjectRow {
                id: project.id.to_string(),
                title: project.metadata.title.to_string(),
                source_value: project.metadata.source.to_string(),
                comparison_branch: settings.comparison_branch,
                paused: project.status == ProjectStatus::Paused,
                favorite: settings.favorite,
            })
        })
        .transpose()
}

fn read_project(row: ViewerProjectRow) -> anyhow::Result<ViewerProject> {
    let source: ProjectDirectorySource = row.source_value.try_into()?;
    let path = source.resolve()?;
    Ok(ViewerProject {
        id: row.id.try_into()?,
        name: row.title.try_into()?,
        path,
        comparison_branch: row.comparison_branch.try_into()?,
        favorite: row.favorite,
        status: if row.paused {
            ProjectStatus::Paused
        } else {
            ProjectStatus::Active
        },
    })
}
