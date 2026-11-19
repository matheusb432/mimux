//! The `history/record_render` vertical slice: record one render in the app history log.

use std::error::Error;

use anyhow::Context as _;
use gtl_models::{paths::ProjectName, timestamps::MachineTimestamp, viewer::RenderHistoryId};
use sqlx::{Connection as _, SqliteConnection, error::ErrorKind};

use crate::{
    history::persistence::{LabelPartColumns, RecipeColumns},
    ports::Clock,
    recipes::{Recipe, RecipeLabelParts},
};

const RECENT_RENDERS_CAP: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderStatus {
    Pending,
    Success,
    Error,
}

impl RenderStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Success => "success",
            Self::Error => "error",
        }
    }
}

impl TryFrom<String> for RenderStatus {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self, anyhow::Error> {
        match value.as_str() {
            "pending" => Ok(Self::Pending),
            "success" => Ok(Self::Success),
            "error" => Ok(Self::Error),
            _ => anyhow::bail!("unknown render status '{value}'"),
        }
    }
}

/// Classifies persisted render diagnostics without parsing their detail text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderErrorCode {
    RepositoryDirectoryNotFound,
    RepositoryDirectoryNotGitRepository,
    SourceUnavailable,
    RenderFailed,
    PublicationFailed,
}

impl RenderErrorCode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::RepositoryDirectoryNotFound => "repository_directory_not_found",
            Self::RepositoryDirectoryNotGitRepository => "repository_directory_not_git_repository",
            Self::SourceUnavailable => "source_unavailable",
            Self::RenderFailed => "render_failed",
            Self::PublicationFailed => "publication_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderError {
    code: RenderErrorCode,
    detail: String,
}

/// A non-empty collection of detailed errors for one failed render attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFailure {
    primary: RenderError,
    related: Vec<RenderError>,
}

impl RenderFailure {
    /// Creates a failure with one classified diagnostic.
    #[must_use]
    pub fn new(code: RenderErrorCode, detail: impl Into<String>) -> Self {
        Self {
            primary: RenderError {
                code,
                detail: error_detail(detail.into()),
            },
            related: Vec::new(),
        }
    }

    /// Creates a failure from an error and each source in its causal chain.
    #[must_use]
    pub fn from_error(code: RenderErrorCode, error: &(dyn Error + 'static)) -> Self {
        let mut failure = Self::new(code, error.to_string());
        let mut source = error.source();
        while let Some(error) = source {
            failure.related.push(RenderError {
                code,
                detail: error_detail(error.to_string()),
            });
            source = error.source();
        }
        failure
    }

    fn errors(&self) -> impl Iterator<Item = &RenderError> {
        std::iter::once(&self.primary).chain(&self.related)
    }
}

fn error_detail(detail: String) -> String {
    if detail.is_empty() {
        "no additional error detail".to_owned()
    } else {
        detail
    }
}

/// Starts a render attempt before its background computation begins.
#[derive(Debug, Clone, PartialEq)]
pub struct StartRender {
    recipe: Recipe,
}

impl StartRender {
    /// Creates a request for a new pending attempt.
    #[must_use]
    pub fn new(recipe: Recipe) -> Self {
        Self { recipe }
    }
}

/// Record one render in the app history.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordRender {
    pub comparison_name: Option<gtl_models::git::GitRevision>,
    pub recipe: Recipe,
    pub repo_name: ProjectName,
    /// The Git range the render compared, as Git spells it.
    pub range_label: String,
    pub label_parts: RecipeLabelParts,
}

/// Error when recording a render fails.
#[derive(Debug, thiserror::Error)]
pub enum RecordRenderError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

impl From<sqlx::Error> for RecordRenderError {
    fn from(error: sqlx::Error) -> Self {
        Self::Unexpected(error.into())
    }
}

/// Creates a pending render attempt through the application database connection.
///
/// # Errors
///
/// Returns an error when the clock, database write, or generated identity fails.
pub async fn start(
    request: &StartRender,
    connection: &mut SqliteConnection,
    clock: &impl Clock,
) -> Result<RenderHistoryId, RecordRenderError> {
    let rendered_at = clock.now().map_err(anyhow::Error::from)?;
    start_render(connection, request, &rendered_at)
        .await
        .map_err(Into::into)
}

async fn start_render(
    connection: &mut SqliteConnection,
    request: &StartRender,
    rendered_at: &MachineTimestamp,
) -> anyhow::Result<RenderHistoryId> {
    let columns = RecipeColumns::from_recipe(&request.recipe);
    let pinned_base = columns.pinned_base();
    let pinned_head = columns.pinned_head();
    let recipe_name = columns.recipe_name.as_ref().map(|name| name.as_str());
    let repo_name = request.recipe.source_name();
    let repo_name = repo_name.as_str();
    let rendered_at_text = rendered_at.as_ref();
    let render_status = RenderStatus::Pending.as_str();
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let source_id = touch_render_source(&mut transaction, &columns, rendered_at).await?;
    let render_id = sqlx::query_scalar!(
        r#"INSERT INTO git_recent_renders
             (source_id, operation_id, target_id, argument,
              pinned_base, pinned_head, recipe_name,
              repo_name, rendered_at, render_status)
           VALUES
             (?1,
              (SELECT id FROM git_render_operations WHERE name = ?2),
              (SELECT id FROM git_render_targets WHERE name = ?3),
              ?4, ?5, ?6, ?7, ?8, ?9, ?10)
           RETURNING id AS "id!: i64""#,
        source_id,
        columns.operation,
        columns.target,
        columns.argument,
        pinned_base,
        pinned_head,
        recipe_name,
        repo_name,
        rendered_at_text,
        render_status,
    )
    .fetch_one(&mut *transaction)
    .await?;
    let render_id = RenderHistoryId::try_new(render_id).map_err(anyhow::Error::from)?;
    prune_recent_renders(&mut transaction).await?;
    transaction.commit().await?;
    Ok(render_id)
}

async fn touch_render_source(
    connection: &mut SqliteConnection,
    columns: &RecipeColumns,
    rendered_at: &MachineTimestamp,
) -> anyhow::Result<i64> {
    let rendered_at = rendered_at.as_ref();
    // The upsert touches updated_at so a source row tracks when a render last
    // used it; created_at keeps the first sighting.
    sqlx::query_scalar!(
        r#"INSERT INTO git_render_sources (kind, value, created_at)
           VALUES (?1, ?2, ?3)
           ON CONFLICT (kind, value) DO UPDATE SET updated_at = excluded.created_at
           RETURNING id AS "id!: i64""#,
        columns.source_kind,
        columns.source_value,
        rendered_at,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(Into::into)
}

async fn prune_recent_renders(connection: &mut SqliteConnection) -> anyhow::Result<()> {
    let recent_renders_cap = i64::try_from(RECENT_RENDERS_CAP)?;
    sqlx::query!(
        "DELETE FROM git_recent_renders WHERE id NOT IN
         (SELECT id FROM git_recent_renders ORDER BY id DESC LIMIT ?1)",
        recent_renders_cap,
    )
    .execute(&mut *connection)
    .await?;
    // Pruning can orphan a source; collect it in the same transaction so
    // render_sources never grows past what recent_renders references.
    collect_orphaned_render_sources(connection).await?;
    Ok(())
}

async fn collect_orphaned_render_sources(connection: &mut SqliteConnection) -> anyhow::Result<()> {
    sqlx::query!(
        "DELETE FROM git_render_sources WHERE id NOT IN
         (SELECT source_id FROM git_recent_renders)"
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}

fn is_constraint_violation(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .is_some_and(|error| !matches!(error.kind(), ErrorKind::Other))
}

/// Changes a pending attempt to success and writes its computed metadata.
///
/// # Errors
///
/// Returns an error when the attempt is absent, no longer pending, or cannot be persisted.
pub async fn succeed(
    render_id: RenderHistoryId,
    request: &RecordRender,
    connection: &mut SqliteConnection,
) -> Result<RenderHistoryId, RecordRenderError> {
    let columns = RecipeColumns::from_recipe(&request.recipe);
    let label_parts = LabelPartColumns::from_parts(&request.label_parts)?;
    let render_id_value = i64::from(render_id);
    let pinned_base = columns.pinned_base();
    let pinned_head = columns.pinned_head();
    let recipe_name = columns.recipe_name.as_ref().map(|name| name.as_str());
    let repo_name = request.repo_name.as_str();
    let render_status = RenderStatus::Success.as_str();
    let comparison_name = request.comparison_name.as_ref().map(AsRef::<str>::as_ref);
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let rendered_at = pending_rendered_at(&mut transaction, render_id).await?;
    let source_id = touch_render_source(&mut transaction, &columns, &rendered_at).await?;
    let updated = sqlx::query_scalar!(
        r#"UPDATE git_recent_renders
           SET source_id = ?2,
               operation_id = (SELECT id FROM git_render_operations WHERE name = ?3),
               target_id = (SELECT id FROM git_render_targets WHERE name = ?4),
               argument = ?5,
               pinned_base = ?6,
               pinned_head = ?7,
               recipe_name = ?8,
               repo_name = ?9,
               range_label = ?10,
               commit_count = ?11,
               merge_branch = ?12,
               merge_upstream = ?13,
               render_status = ?14,
               comparison_name = ?15
           WHERE id = ?1 AND render_status = 'pending'
           RETURNING id AS "id!: i64""#,
        render_id_value,
        source_id,
        columns.operation,
        columns.target,
        columns.argument,
        pinned_base,
        pinned_head,
        recipe_name,
        repo_name,
        request.range_label,
        label_parts.commit_count,
        label_parts.merge_branch,
        label_parts.merge_upstream,
        render_status,
        comparison_name,
    )
    .fetch_optional(&mut *transaction)
    .await;
    let completed_id = match updated {
        Ok(Some(id)) => id,
        Ok(None) => {
            return Err(anyhow::anyhow!("pending render {render_id} was not updated").into());
        }
        Err(error) if is_constraint_violation(&error) => {
            // A duplicate keeps its original metadata, including when the new metadata is invalid.
            let id = sqlx::query_scalar!(
                r#"SELECT id AS "id!: i64" FROM git_recent_renders
                   WHERE id != ?1 AND render_status = 'success'
                     AND source_id = ?2 AND repo_name = ?3
                     AND pinned_base IS ?4 AND pinned_head IS ?5"#,
                render_id_value,
                source_id,
                repo_name,
                pinned_base,
                pinned_head,
            )
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(error)?;
            sqlx::query!(
                "DELETE FROM git_recent_renders WHERE id = ?1 AND render_status = 'pending'",
                render_id_value,
            )
            .execute(&mut *transaction)
            .await?;
            id
        }
        Err(error) => return Err(error.into()),
    };
    let completed_id = RenderHistoryId::try_new(completed_id).map_err(anyhow::Error::from)?;
    transaction.commit().await?;
    Ok(completed_id)
}

async fn pending_rendered_at(
    connection: &mut SqliteConnection,
    render_id: RenderHistoryId,
) -> anyhow::Result<MachineTimestamp> {
    let render_id_value = i64::from(render_id);
    let row = sqlx::query!(
        "SELECT render_status, rendered_at FROM git_recent_renders WHERE id = ?1",
        render_id_value,
    )
    .fetch_optional(&mut *connection)
    .await?
    .with_context(|| format!("recent render {render_id} is unavailable"))?;
    let status = RenderStatus::try_from(row.render_status)?;
    anyhow::ensure!(
        status == RenderStatus::Pending,
        "recent render {render_id} is {} instead of pending",
        status.as_str()
    );
    MachineTimestamp::try_from(row.rendered_at).map_err(anyhow::Error::from)
}

/// Changes a pending attempt to error and stores its non-empty diagnostic chain.
///
/// # Errors
///
/// Returns an error when the attempt is absent, no longer pending, or cannot be persisted.
pub async fn fail(
    render_id: RenderHistoryId,
    failure: &RenderFailure,
    connection: &mut SqliteConnection,
) -> Result<(), RecordRenderError> {
    let render_id_value = i64::from(render_id);
    let render_status = RenderStatus::Error.as_str();
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let rendered_at = sqlx::query_scalar!(
        r#"UPDATE git_recent_renders SET render_status = ?2
           WHERE id = ?1 AND render_status = 'pending'
           RETURNING rendered_at AS "rendered_at!""#,
        render_id_value,
        render_status,
    )
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(rendered_at) = rendered_at else {
        pending_rendered_at(&mut transaction, render_id).await?;
        return Err(anyhow::anyhow!("pending render {render_id} was not updated").into());
    };
    MachineTimestamp::try_from(rendered_at).map_err(anyhow::Error::from)?;
    for error in failure.errors() {
        let error_code = error.code.as_str();
        sqlx::query!(
            "INSERT INTO git_render_errors (recent_render_id, error_code, error_detail)
             VALUES (?1, ?2, ?3)",
            render_id_value,
            error_code,
            error.detail,
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Removes a pending attempt that became stale or intentionally produced no render.
///
/// # Errors
///
/// Returns an error when the attempt is absent, no longer pending, or cannot be removed.
pub async fn discard(
    render_id: RenderHistoryId,
    connection: &mut SqliteConnection,
) -> Result<(), RecordRenderError> {
    let render_id_value = i64::from(render_id);
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let deleted = sqlx::query!(
        "DELETE FROM git_recent_renders WHERE id = ?1 AND render_status = 'pending'",
        render_id_value,
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if deleted != 1 {
        return Err(anyhow::anyhow!("pending render {render_id} was not removed").into());
    }
    collect_orphaned_render_sources(&mut transaction).await?;
    transaction.commit().await?;
    Ok(())
}

/// Records an already-computed successful render through the full lifecycle.
///
/// # Errors
///
/// Returns an error when starting or completing the render attempt fails.
pub async fn execute(
    request: &RecordRender,
    connection: &mut SqliteConnection,
    clock: &impl Clock,
) -> Result<(), RecordRenderError> {
    let render_id = start(&StartRender::new(request.recipe.clone()), connection, clock).await?;
    succeed(render_id, request, connection).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::{RecentRenderRecord, list_recent_render_page, record_render},
        ports::InMemoryProjectCatalogue,
        recipes::{RecipeOp, RecipeSource, RecipeTarget},
        utils::{FixedClock, database::git_catalog_connection},
    };

    fn recipe(repo: &str) -> Recipe {
        Recipe {
            source: RecipeSource::LocalRepo {
                root: crate::utils::repository_root(repo),
                op: RecipeOp::Diff {
                    target: RecipeTarget::Unpushed { pinned: None },
                },
            },
            name: None,
        }
    }

    fn pinned_recipe(repo: &str, base: &str, head: &str) -> Recipe {
        Recipe {
            source: RecipeSource::LocalRepo {
                root: crate::utils::repository_root(repo),
                op: RecipeOp::Diff {
                    target: RecipeTarget::Unpushed {
                        pinned: Some(crate::utils::pinned_range(base, head)),
                    },
                },
            },
            name: None,
        }
    }

    fn unpushed_commits(count: u64) -> RecipeLabelParts {
        RecipeLabelParts::UnpushedCommits {
            count: gtl_models::git::CommitCount::new(count),
        }
    }

    fn command(commit_count: u64) -> RecordRender {
        command_for_repo(commit_count, "//fixture.invalid/repositories/repos/gt")
    }

    fn command_for_repo(commit_count: u64, repo: &str) -> RecordRender {
        command_for_recipe(commit_count, "gt", recipe(repo))
    }

    fn command_for_recipe(commit_count: u64, repo_name: &str, recipe: Recipe) -> RecordRender {
        RecordRender {
            comparison_name: None,
            recipe,
            repo_name: crate::utils::project_name(repo_name),
            range_label: "origin/main..HEAD".into(),
            label_parts: unpushed_commits(commit_count),
        }
    }

    async fn list_recent(connection: &mut SqliteConnection) -> Vec<RecentRenderRecord> {
        list_recent_render_page::execute(
            &list_recent_render_page::ListRecentRenderPage::default(),
            &InMemoryProjectCatalogue::default(),
            connection,
        )
        .await
        .unwrap()
        .entries
    }

    async fn render_sources(connection: &mut SqliteConnection) -> Vec<(String, Option<String>)> {
        sqlx::query_as("SELECT value, updated_at FROM git_render_sources ORDER BY value")
            .fetch_all(connection)
            .await
            .unwrap()
    }

    async fn render_status(connection: &mut SqliteConnection, id: RenderHistoryId) -> String {
        sqlx::query_scalar("SELECT render_status FROM git_recent_renders WHERE id = ?1")
            .bind(i64::from(id))
            .fetch_one(connection)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn invalid_generated_render_identity_rolls_back_the_insert() {
        let mut connection = git_catalog_connection().await;
        crate::history::persistence::seed_recent_render(&mut connection, -2, "legacy").await;
        let result = record_render::start(
            &StartRender::new(recipe("//fixture.invalid/repositories/repos/other")),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await;
        assert!(result.is_err());
        let renders: i64 = sqlx::query_scalar("SELECT count(*) FROM git_recent_renders")
            .fetch_one(&mut connection)
            .await
            .unwrap();
        assert_eq!(renders, 1);
        assert_eq!(
            render_sources(&mut connection).await,
            [("//fixture.invalid/repositories/repos/gt".to_owned(), None)]
        );
    }

    #[tokio::test]
    async fn pending_render_transitions_to_success_without_changing_identity() {
        let mut connection = git_catalog_connection().await;
        let command = command(4);
        let render_id = record_render::start(
            &StartRender::new(command.recipe.clone()),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();

        assert_eq!(render_status(&mut connection, render_id).await, "pending");
        let computed_columns: (Option<String>, Option<i64>) = sqlx::query_as(
            "SELECT range_label, commit_count FROM git_recent_renders WHERE id = ?1",
        )
        .bind(i64::from(render_id))
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(computed_columns, (None, None));
        assert_eq!(
            list_recent(&mut connection).await,
            Vec::<crate::history::persistence::RecentRenderRecord>::new()
        );

        record_render::succeed(render_id, &command, &mut connection)
            .await
            .unwrap();

        assert_eq!(render_status(&mut connection, render_id).await, "success");
        let renders = list_recent(&mut connection).await;
        assert_eq!(renders.len(), 1);
        assert_eq!(renders[0].id, render_id);
        assert_eq!(renders[0].label_parts, unpushed_commits(4));
        assert_eq!(renders[0].range_label, "origin/main..HEAD");
    }

    #[derive(Debug, thiserror::Error)]
    #[error("render preparation failed")]
    struct RenderTestError {
        #[source]
        source: std::io::Error,
    }

    #[tokio::test]
    async fn pending_render_transitions_to_error_with_classified_source_details() {
        let mut connection = git_catalog_connection().await;
        let render_id = record_render::start(
            &StartRender::new(recipe("//fixture.invalid/repositories/repos/gt")),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();
        let error = RenderTestError {
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "repository disappeared"),
        };
        let failure = RenderFailure::from_error(RenderErrorCode::RenderFailed, &error);

        record_render::fail(render_id, &failure, &mut connection)
            .await
            .unwrap();

        assert!(
            record_render::fail(render_id, &failure, &mut connection)
                .await
                .is_err()
        );
        assert_eq!(render_status(&mut connection, render_id).await, "error");
        let errors: Vec<(String, String)> = sqlx::query_as(
            "SELECT error_code, error_detail FROM git_render_errors
             WHERE recent_render_id = ?1 ORDER BY id",
        )
        .bind(i64::from(render_id))
        .fetch_all(&mut connection)
        .await
        .unwrap();
        assert_eq!(
            errors,
            [
                (
                    "render_failed".to_owned(),
                    "render preparation failed".to_owned()
                ),
                (
                    "render_failed".to_owned(),
                    "repository disappeared".to_owned()
                ),
            ]
        );
        assert_eq!(
            list_recent(&mut connection).await,
            Vec::<crate::history::persistence::RecentRenderRecord>::new()
        );
    }

    #[tokio::test]
    async fn render_failure_rejects_missing_or_completed_attempts() {
        let mut connection = git_catalog_connection().await;
        let failure = RenderFailure::new(RenderErrorCode::RenderFailed, "render failed");
        let missing_id = RenderHistoryId::try_new(1).unwrap();
        assert!(
            record_render::fail(missing_id, &failure, &mut connection)
                .await
                .is_err()
        );
        let request = command(1);
        let render_id = record_render::start(
            &StartRender::new(request.recipe.clone()),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();
        record_render::succeed(render_id, &request, &mut connection)
            .await
            .unwrap();
        assert!(
            record_render::fail(render_id, &failure, &mut connection)
                .await
                .is_err()
        );
        assert_eq!(render_status(&mut connection, render_id).await, "success");
        let errors: i64 = sqlx::query_scalar("SELECT count(*) FROM git_render_errors")
            .fetch_one(&mut connection)
            .await
            .unwrap();
        assert_eq!(errors, 0);
    }

    #[tokio::test]
    async fn render_failure_rolls_back_invalid_timestamp_or_diagnostic_insert() {
        let invalid_timestamp = "UPDATE git_recent_renders SET rendered_at = 'invalid'";
        let failing_diagnostic_insert =
            "CREATE TRIGGER reject_render_error BEFORE INSERT ON git_render_errors
             BEGIN SELECT RAISE(ABORT, 'test diagnostic failure'); END;";
        for sabotage in [invalid_timestamp, failing_diagnostic_insert] {
            let mut connection = git_catalog_connection().await;
            let render_id = record_render::start(
                &StartRender::new(recipe("//fixture.invalid/repositories/repos/gt")),
                &mut connection,
                &FixedClock::from_raw("2026-07-07T00:00:00Z"),
            )
            .await
            .unwrap();
            sqlx::raw_sql(sabotage)
                .execute(&mut connection)
                .await
                .unwrap();
            let failure = RenderFailure::new(RenderErrorCode::RenderFailed, "render failed");
            assert!(
                record_render::fail(render_id, &failure, &mut connection)
                    .await
                    .is_err()
            );
            assert_eq!(render_status(&mut connection, render_id).await, "pending");
            let errors: i64 = sqlx::query_scalar("SELECT count(*) FROM git_render_errors")
                .fetch_one(&mut connection)
                .await
                .unwrap();
            assert_eq!(errors, 0);
        }
    }

    #[tokio::test]
    async fn discarding_pending_render_collects_its_orphaned_source() {
        let mut connection = git_catalog_connection().await;
        let render_id = record_render::start(
            &StartRender::new(recipe("//fixture.invalid/repositories/repos/abandoned")),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();

        record_render::discard(render_id, &mut connection)
            .await
            .unwrap();

        let render_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM git_recent_renders")
            .fetch_one(&mut connection)
            .await
            .unwrap();
        let source_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM git_render_sources")
            .fetch_one(&mut connection)
            .await
            .unwrap();
        assert_eq!((render_count, source_count), (0, 0));
    }

    #[tokio::test]
    async fn records_a_render_stamped_by_the_clock() {
        let mut connection = git_catalog_connection().await;
        let clock = FixedClock::from_raw("2026-07-07T00:00:00Z");
        record_render::execute(&command(2), &mut connection, &clock)
            .await
            .unwrap();

        let renders = list_recent(&mut connection).await;
        assert_eq!(renders.len(), 1);
        assert_eq!(
            renders[0],
            RecentRenderRecord {
                comparison_name: None,
                project_id: None,
                id: gtl_models::viewer::RenderHistoryId::try_new(1).unwrap(),
                recipe: recipe("//fixture.invalid/repositories/repos/gt"),
                repo_name: crate::utils::project_name("gt"),
                label_parts: unpushed_commits(2),
                range_label: "origin/main..HEAD".into(),
                rendered_at: gtl_models::timestamps::MachineTimestamp::try_from(
                    "2026-07-07T00:00:00Z",
                )
                .unwrap(),
            }
        );
    }

    #[tokio::test]
    async fn repeated_renders_share_one_touched_project_source() {
        let mut connection = git_catalog_connection().await;
        record_render::execute(
            &command(1),
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();
        record_render::execute(
            &command(2),
            &mut connection,
            &FixedClock::from_raw("2026-07-08T00:00:00Z"),
        )
        .await
        .unwrap();

        assert_eq!(
            render_sources(&mut connection).await,
            vec![(
                "//fixture.invalid/repositories/repos/gt".into(),
                Some("2026-07-08T00:00:00Z".into())
            )]
        );
    }

    #[tokio::test]
    async fn repeated_fingerprint_preserves_the_original_render() {
        let mut connection = git_catalog_connection().await;
        let first = command_for_recipe(
            1,
            "gt",
            pinned_recipe("//fixture.invalid/repositories/repos/gt", "base", "head"),
        );
        let mut repeated = first.clone();
        repeated.label_parts = unpushed_commits(2);

        record_render::execute(
            &first,
            &mut connection,
            &FixedClock::from_raw("2026-07-07T00:00:00Z"),
        )
        .await
        .unwrap();
        let original_id = list_recent(&mut connection).await[0].id;
        let pending_id = record_render::start(
            &StartRender::new(repeated.recipe.clone()),
            &mut connection,
            &FixedClock::from_raw("2026-07-08T00:00:00Z"),
        )
        .await
        .unwrap();
        let completed_id = record_render::succeed(pending_id, &repeated, &mut connection)
            .await
            .unwrap();
        assert_eq!(completed_id, original_id);

        let renders = list_recent(&mut connection).await;
        assert_eq!(renders.len(), 1);
        assert_eq!(renders[0].label_parts, unpushed_commits(1));
        assert_eq!(renders[0].rendered_at.as_ref(), "2026-07-07T00:00:00Z");
    }

    #[tokio::test]
    async fn render_success_propagates_unrelated_unique_constraints() {
        let mut connection = git_catalog_connection().await;
        sqlx::raw_sql(
            "CREATE UNIQUE INDEX test_unique_success_name ON git_recent_renders (repo_name)
             WHERE render_status = 'success';",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        let first = command_for_recipe(
            1,
            "gt",
            pinned_recipe("//fixture.invalid/repositories/repos/gt", "base", "head"),
        );
        let second = command_for_recipe(
            2,
            "gt",
            pinned_recipe(
                "//fixture.invalid/repositories/repos/gt",
                "base",
                "other-head",
            ),
        );
        let clock = FixedClock::from_raw("2026-07-07T00:00:00Z");
        record_render::execute(&first, &mut connection, &clock)
            .await
            .unwrap();
        let pending_id = record_render::start(
            &StartRender::new(second.recipe.clone()),
            &mut connection,
            &clock,
        )
        .await
        .unwrap();
        let RecordRenderError::Unexpected(error) =
            record_render::succeed(pending_id, &second, &mut connection)
                .await
                .unwrap_err();
        assert!(
            error
                .downcast_ref::<sqlx::Error>()
                .and_then(sqlx::Error::as_database_error)
                .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
        );
        assert_eq!(render_status(&mut connection, pending_id).await, "pending");
        let renders = list_recent(&mut connection).await;
        assert_eq!(renders.len(), 1);
        assert_eq!(renders[0].label_parts, unpushed_commits(1));
    }

    #[tokio::test]
    async fn duplicate_render_keeps_original_metadata_when_replacement_is_invalid() {
        let mut connection = git_catalog_connection().await;
        let first = command(1);
        let clock = FixedClock::from_raw("2026-07-07T00:00:00Z");
        record_render::execute(&first, &mut connection, &clock)
            .await
            .unwrap();
        let original = list_recent(&mut connection).await.remove(0);
        let mut repeated = first.clone();
        repeated.label_parts = RecipeLabelParts::Merge {
            branch: gtl_models::git::GitHead::Detached,
            upstream: "main".try_into().unwrap(),
        };
        let pending_id = record_render::start(
            &StartRender::new(repeated.recipe.clone()),
            &mut connection,
            &clock,
        )
        .await
        .unwrap();
        let completed_id = record_render::succeed(pending_id, &repeated, &mut connection)
            .await
            .unwrap();
        assert_eq!(completed_id, original.id);
        assert_eq!(list_recent(&mut connection).await, [original]);
    }

    #[tokio::test]
    async fn every_fingerprint_field_distinguishes_a_render() {
        let mut connection = git_catalog_connection().await;
        let clock = FixedClock::from_raw("2026-07-07T00:00:00Z");
        let commands = [
            command_for_recipe(
                1,
                "gt",
                pinned_recipe("//fixture.invalid/repositories/repos/gt", "base", "head"),
            ),
            command_for_recipe(
                1,
                "gt",
                pinned_recipe("//fixture.invalid/repositories/repos/other", "base", "head"),
            ),
            command_for_recipe(
                1,
                "other",
                pinned_recipe("//fixture.invalid/repositories/repos/gt", "base", "head"),
            ),
            command_for_recipe(
                1,
                "gt",
                pinned_recipe(
                    "//fixture.invalid/repositories/repos/gt",
                    "other-base",
                    "head",
                ),
            ),
            command_for_recipe(
                1,
                "gt",
                pinned_recipe(
                    "//fixture.invalid/repositories/repos/gt",
                    "base",
                    "other-head",
                ),
            ),
        ];

        for command in commands {
            record_render::execute(&command, &mut connection, &clock)
                .await
                .unwrap();
        }

        assert_eq!(list_recent(&mut connection).await.len(), 5);
    }

    #[tokio::test]
    async fn recording_past_the_cap_prunes_oldest_rows_and_orphaned_sources() {
        let mut connection = git_catalog_connection().await;
        let clock = FixedClock::from_raw("2026-07-07T00:00:00Z");

        // The first five renders come from a repo no later render references,
        // so pruning them must also collect its render_sources row.
        for index in 0..5 {
            record_render::execute(
                &command_for_recipe(
                    index,
                    "gt",
                    pinned_recipe(
                        "//fixture.invalid/repositories/repos/old",
                        &format!("base-{index}"),
                        &format!("head-{index}"),
                    ),
                ),
                &mut connection,
                &clock,
            )
            .await
            .unwrap();
        }
        for index in 5..(RECENT_RENDERS_CAP + 5) {
            record_render::execute(
                &command_for_recipe(
                    u64::try_from(index).unwrap(),
                    "gt",
                    pinned_recipe(
                        "//fixture.invalid/repositories/repos/gt",
                        &format!("base-{index}"),
                        &format!("head-{index}"),
                    ),
                ),
                &mut connection,
                &clock,
            )
            .await
            .unwrap();
        }

        let (render_count, newest_count, oldest_count): (i64, i64, i64) = sqlx::query_as(
            "SELECT COUNT(*),
                    (SELECT commit_count FROM git_recent_renders ORDER BY id DESC LIMIT 1),
                    (SELECT commit_count FROM git_recent_renders ORDER BY id ASC LIMIT 1)
             FROM git_recent_renders",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(render_count, i64::try_from(RECENT_RENDERS_CAP).unwrap());
        assert_eq!(newest_count, 504);
        assert_eq!(oldest_count, 5);
        assert_eq!(
            render_sources(&mut connection)
                .await
                .into_iter()
                .map(|(value, _)| value)
                .collect::<Vec<_>>(),
            vec!["//fixture.invalid/repositories/repos/gt".to_owned()]
        );
    }
}
