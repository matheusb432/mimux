use std::sync::Arc;

use anyhow::Context as _;
use mimux_application::projects::{
    project_store::{ProjectReadStore, ProjectWriteError, ProjectWriteStore},
    set_project_appearance::SetProjectAppearance,
};
use mimux_models::{
    NewProject, PatchField, Project, ProjectAffiliation, ProjectBuildDelivery, ProjectChanges,
    ProjectFileIgnoreMode, ProjectGitRemote, ProjectId, ProjectStatus,
    project::upload_directory::ProjectUploadDirectory,
};

use super::{
    project_cache::before_project_write,
    project_encoding::{
        decode_project_status, encode_project_status, encode_viewable_extensions,
        replace_project_groups,
    },
};
use crate::app_db::{SqliteAppDb, SqliteAppDbTransaction};

pub struct SqliteProjectStore;

impl ProjectReadStore<SqliteAppDb> for SqliteProjectStore {
    async fn get(&self, id: &ProjectId, db: &SqliteAppDb) -> anyhow::Result<Option<Project>> {
        db.state
            .project_cache
            .get(id, &db.state.pool, &db.state.writer)
            .await
    }
    async fn list(&self, db: &SqliteAppDb) -> anyhow::Result<Arc<[Project]>> {
        db.state
            .project_cache
            .list(&db.state.pool, &db.state.writer)
            .await
    }
}

impl ProjectWriteStore<SqliteAppDbTransaction> for SqliteProjectStore {
    async fn status(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<ProjectStatus>> {
        let row = sqlx::query!(
            r#"SELECT paused_by, unmanaged_at IS NOT NULL AS "unmanaged!: bool"
               FROM project
               WHERE project_id = ?1"#,
            id.as_ref(),
        )
        .fetch_optional(tx.connection())
        .await
        .context("reading project status")?;
        row.map(|row| decode_project_status(row.paused_by.as_deref(), row.unmanaged))
            .transpose()
    }

    async fn managed_statuses_by_affiliation(
        &self,
        affiliation: ProjectAffiliation,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Vec<(ProjectId, ProjectStatus)>> {
        let affiliation = affiliation.as_str();
        sqlx::query!(
            r#"SELECT project_id AS "project_id!", paused_by
               FROM project
               WHERE affiliation = ?1 AND unmanaged_at IS NULL
               ORDER BY project_id"#,
            affiliation,
        )
        .fetch_all(tx.connection())
        .await
        .context("reading the statuses of an affiliation's projects")?
        .into_iter()
        .map(|row| {
            Ok((
                ProjectId::try_new(row.project_id).context("validating stored project ID")?,
                decode_project_status(row.paused_by.as_deref(), false)?,
            ))
        })
        .collect()
    }

    async fn insert(
        &self,
        project: &NewProject,
        tx: &mut SqliteAppDbTransaction,
    ) -> Result<(), ProjectWriteError> {
        before_project_write(tx).await;
        let connection = tx.connection();
        let color = project.color.map(|color| color.to_string());
        let viewable_extensions = encode_viewable_extensions(&project.viewable_extensions)
            .context("preparing project viewable file extensions")?;
        let file_ignore_mode = project.file_ignore_mode.as_str();
        let quick_read_mode = project.quick_read_mode.as_str();
        let upload_directory_kind = project.upload_directory.kind().as_str();
        let upload_directory = project.upload_directory.as_str();
        let terminal_layout_id = project.terminal_layout.selection().map(|id| *id.as_ref());
        let push_notifications_enabled = Option::<bool>::from(project.push_notifications);
        let git_remote = project.git_remote.as_ref().map(ProjectGitRemote::as_str);
        let affiliation = project.affiliation.as_str();
        let build_delivery = project.build_delivery.as_str();
        let result = sqlx::query!(
            r#"
        INSERT INTO project (
            project_id,
            display_name,
            directory,
            mux_session_name,
            color,
            viewable_extensions,
            file_ignore_mode,
            upload_directory_kind,
            upload_directory,
            push_notifications_enabled,
            terminal_layout_id,
            quick_read_mode,
            git_remote,
            affiliation,
            include_in_full_export,
            build_delivery
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
        "#,
            project.id.as_ref(),
            project.display_name.as_ref(),
            project.directory.to_string(),
            project.mux_session_name.as_ref(),
            color,
            viewable_extensions,
            file_ignore_mode,
            upload_directory_kind,
            upload_directory,
            push_notifications_enabled,
            terminal_layout_id,
            quick_read_mode,
            git_remote,
            affiliation,
            project.include_in_full_export,
            build_delivery,
        )
        .execute(&mut *connection)
        .await;

        result.map_err(project_write_error)?;
        replace_project_groups(connection, project.id.as_ref(), &project.groups)
            .await
            .map_err(project_write_error)?;
        Ok(())
    }
    async fn update(
        &self,
        id: &ProjectId,
        changes: &ProjectChanges,
        tx: &mut SqliteAppDbTransaction,
    ) -> Result<bool, ProjectWriteError> {
        before_project_write(tx).await;
        let connection = tx.connection();
        let columns = ColumnUpdates::encode(changes)?;
        let git_remote = match columns.git_remote {
            PatchField::Set(remote) => Some(remote),
            PatchField::NoAction | PatchField::Clear => None,
        };
        let result = sqlx::query!(
            r#"
        UPDATE project
        SET
            display_name = CASE WHEN ?2 THEN ?3 ELSE display_name END,
            directory = CASE WHEN ?4 THEN ?5 ELSE directory END,
            mux_session_name = CASE WHEN ?6 THEN ?7 ELSE mux_session_name END,
            color = CASE WHEN ?8 THEN ?9 ELSE color END,
            viewable_extensions = CASE WHEN ?10 THEN ?11 ELSE viewable_extensions END,
            file_ignore_mode = CASE WHEN ?12 THEN ?13 ELSE file_ignore_mode END,
            upload_directory_kind = CASE WHEN ?14 THEN ?15 ELSE upload_directory_kind END,
            upload_directory = CASE WHEN ?14 THEN ?16 ELSE upload_directory END,
            push_notifications_enabled = CASE WHEN ?17 THEN ?18 ELSE push_notifications_enabled END,
            terminal_layout_id = CASE WHEN ?19 THEN ?20 ELSE terminal_layout_id END,
            quick_read_mode = CASE WHEN ?21 THEN ?22 ELSE quick_read_mode END,
            git_remote = CASE WHEN ?23 THEN ?24 ELSE git_remote END,
            affiliation = CASE WHEN ?25 THEN ?26 ELSE affiliation END,
            include_in_full_export = CASE WHEN ?27 THEN ?28 ELSE include_in_full_export END,
            build_delivery = CASE WHEN ?29 THEN ?30 ELSE build_delivery END
        WHERE project_id = ?1
        "#,
            id.as_ref(),
            columns.display_name.is_some(),
            columns.display_name,
            columns.directory.is_some(),
            columns.directory,
            columns.mux_session_name.is_some(),
            columns.mux_session_name,
            columns.update_color,
            columns.color,
            columns.viewable_extensions.is_some(),
            columns.viewable_extensions,
            columns.file_ignore_mode.is_some(),
            columns.file_ignore_mode,
            columns.upload_directory.is_some(),
            columns.upload_directory_kind,
            columns.upload_directory,
            columns.update_push_notifications,
            columns.push_notifications_enabled,
            columns.update_terminal_layout,
            columns.terminal_layout_id,
            columns.quick_read_mode.is_some(),
            columns.quick_read_mode,
            !columns.git_remote.is_unchanged(),
            git_remote,
            columns.affiliation.is_some(),
            columns.affiliation,
            columns.include_in_full_export.is_some(),
            columns.include_in_full_export,
            columns.build_delivery.is_some(),
            columns.build_delivery,
        )
        .execute(&mut *connection)
        .await;

        let updated = result.map_err(project_write_error)?.rows_affected() != 0;
        if updated && let Some(groups) = changes.groups.as_ref().into_option() {
            replace_project_groups(connection, id.as_ref(), groups)
                .await
                .map_err(project_write_error)?;
        }
        Ok(updated)
    }
    async fn set_appearance(
        &self,
        command: &SetProjectAppearance,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<bool> {
        before_project_write(tx).await;
        let connection = tx.connection();
        let color_override = command.color_override.map(|color| color.to_string());
        let result = sqlx::query!(
            r#"
        UPDATE project
        SET appearance_icon = ?2, appearance_color_override = ?3, terminal_tab_title = ?4
        WHERE project_id = ?1
          AND paused_at IS NULL AND unmanaged_at IS NULL
        "#,
            command.project_id.as_ref(),
            command.icon.as_str(),
            color_override,
            command.terminal_tab_title.as_str(),
        )
        .execute(connection)
        .await
        .context("setting project appearance")?;
        Ok(result.rows_affected() != 0)
    }
    async fn set_status(
        &self,
        id: &ProjectId,
        status: ProjectStatus,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        before_project_write(tx).await;
        let (paused_by, unmanaged) = encode_project_status(status);
        sqlx::query!(
            r#"
        UPDATE project
        SET
            paused_at = CASE
                WHEN ?2 IS NULL THEN NULL
                ELSE coalesce(paused_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
            END,
            paused_by = ?2,
            unmanaged_at = CASE
                WHEN ?3 THEN coalesce(unmanaged_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                ELSE NULL
            END
        WHERE project_id = ?1
        "#,
            id.as_ref(),
            paused_by,
            unmanaged,
        )
        .execute(tx.connection())
        .await
        .context("setting project status")?;
        Ok(())
    }
    async fn delete(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<bool> {
        before_project_write(tx).await;
        let result = sqlx::query!("DELETE FROM project WHERE project_id = ?1", id.as_ref())
            .execute(tx.connection())
            .await
            .context("deleting project")?;
        Ok(result.rows_affected() != 0)
    }
}

fn project_write_error(error: sqlx::Error) -> ProjectWriteError {
    match error
        .as_database_error()
        .map(sqlx::error::DatabaseError::kind)
    {
        Some(sqlx::error::ErrorKind::UniqueViolation) => ProjectWriteError::Conflict,
        Some(sqlx::error::ErrorKind::ForeignKeyViolation) => {
            ProjectWriteError::TerminalLayoutNotFound
        }
        _ => ProjectWriteError::Unexpected(anyhow::Error::new(error).context("writing project")),
    }
}

/// Column values for the selected fields; an absent value leaves its column untouched.
struct ColumnUpdates<'a> {
    display_name: Option<&'a str>,
    directory: Option<String>,
    mux_session_name: Option<&'a str>,
    update_color: bool,
    color: Option<String>,
    viewable_extensions: Option<String>,
    quick_read_mode: Option<&'static str>,
    file_ignore_mode: Option<&'static str>,
    upload_directory_kind: Option<&'static str>,
    upload_directory: Option<&'a str>,
    update_terminal_layout: bool,
    terminal_layout_id: Option<i64>,
    update_push_notifications: bool,
    push_notifications_enabled: Option<bool>,
    git_remote: PatchField<&'a str>,
    affiliation: Option<&'static str>,
    include_in_full_export: Option<bool>,
    build_delivery: Option<&'static str>,
}

impl<'a> ColumnUpdates<'a> {
    fn encode(changes: &'a ProjectChanges) -> anyhow::Result<Self> {
        let (update_color, color) = match changes.color.as_ref() {
            PatchField::NoAction => (false, None),
            PatchField::Set(color) => (true, Some(color.to_string())),
            PatchField::Clear => (true, None),
        };
        let upload_directory = changes.upload_directory.as_ref().into_option();
        let push_notifications = changes
            .push_notifications
            .map(Option::<bool>::from)
            .into_option();
        Ok(Self {
            display_name: changes
                .display_name
                .as_ref()
                .map(AsRef::<str>::as_ref)
                .into_option(),
            directory: changes
                .directory
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            mux_session_name: changes
                .mux_session_name
                .as_ref()
                .map(AsRef::<str>::as_ref)
                .into_option(),
            update_color,
            color,
            viewable_extensions: changes
                .viewable_extensions
                .as_ref()
                .into_option()
                .map(encode_viewable_extensions)
                .transpose()
                .context("preparing project viewable file extensions")?,
            file_ignore_mode: changes
                .file_ignore_mode
                .map(ProjectFileIgnoreMode::as_str)
                .into_option(),
            quick_read_mode: changes
                .quick_read_mode
                .map(mimux_models::ProjectQuickReadMode::as_str)
                .into_option(),
            upload_directory_kind: upload_directory.map(|directory| directory.kind().as_str()),
            upload_directory: upload_directory.map(ProjectUploadDirectory::as_str),
            update_terminal_layout: !changes.terminal_layout.is_unchanged(),
            terminal_layout_id: changes
                .terminal_layout
                .into_option()
                .and_then(mimux_models::terminal_layout::ProjectTerminalLayout::selection)
                .map(|id| *id.as_ref()),
            update_push_notifications: push_notifications.is_some(),
            push_notifications_enabled: push_notifications.flatten(),
            git_remote: changes.git_remote.as_ref().map(ProjectGitRemote::as_str),
            affiliation: changes
                .affiliation
                .map(ProjectAffiliation::as_str)
                .into_option(),
            include_in_full_export: changes.include_in_full_export.into_option(),
            build_delivery: changes
                .build_delivery
                .map(ProjectBuildDelivery::as_str)
                .into_option(),
        })
    }
}
