use std::error::Error;

use pwf_application::project::update_project::UpdateProjectError;
use pwf_wire::{patch_field::PatchField, project::UpdateProject, set_field::SetField};
use sqlx::Connection as _;

use super::source_record;
pub(super) async fn execute(
    command: UpdateProject,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProjectError> {
    if let PatchField::Set(source) = &command.source {
        let mut transaction = connection
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|error| unexpected("starting project update transaction", error))?;
        let source_id = source_record::get_or_insert(&mut transaction, source)
            .await
            .map_err(|error| unexpected("resolving project source", error))?;
        match execute_update(command, Some(source_id), &mut transaction).await {
            Err(error @ UpdateProjectError::ProjectNotFound { .. }) => {
                transaction
                    .rollback()
                    .await
                    .map_err(|error| unexpected("rolling back missing project update", error))?;
                Err(error)
            }
            result => {
                result?;
                transaction
                    .commit()
                    .await
                    .map_err(|error| unexpected("committing project update", error))
            }
        }
    } else {
        execute_update(command, None, connection).await
    }
}

async fn execute_update(
    command: UpdateProject,
    source_id: Option<i64>,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProjectError> {
    let update_source = !matches!(command.source, PatchField::NoAction);
    let project_id = command.id.as_ref();
    let (update_vault, obsidian_vault) = match &command.obsidian_vault {
        PatchField::NoAction => (false, None),
        PatchField::Clear => (true, None),
        PatchField::Set(value) => (true, Some(value.as_ref())),
    };
    let snapshot_enabled = match command.snapshot_enabled {
        SetField::NoAction => None,
        SetField::Set(value) => Some(value),
    };
    let (update_landing, (landing_mode, landing_command)) = match &command.landing {
        SetField::NoAction => (false, (None, None)),
        SetField::Set(landing) => {
            let (mode, command) = super::landing_columns(landing);
            (true, (Some(mode), command))
        }
    };
    let update = sqlx::query!(
        "UPDATE tasks_projects SET project_source_id = CASE WHEN ? THEN ? ELSE project_source_id END, obsidian_vault = CASE WHEN ? THEN ? ELSE obsidian_vault END, snapshot_enabled = COALESCE(?, snapshot_enabled), landing_mode = CASE WHEN ? THEN ? ELSE landing_mode END, landing_command = CASE WHEN ? THEN ? ELSE landing_command END WHERE id = ?",
        update_source,
        source_id,
        update_vault,
        obsidian_vault,
        snapshot_enabled,
        update_landing,
        landing_mode,
        update_landing,
        landing_command,
        project_id,
    )
    .execute(connection)
    .await
    .map_err(|error| unexpected("updating project", error))?;
    match update.rows_affected() {
        1 => Ok(()),
        0 => Err(UpdateProjectError::ProjectNotFound { id: command.id }),
        count => Err(unexpected(
            "updating project",
            std::io::Error::other(format!(
                "project update changed {count} rows; expected exactly one"
            )),
        )),
    }
}

fn unexpected(
    context: &'static str,
    source: impl Error + Send + Sync + 'static,
) -> UpdateProjectError {
    UpdateProjectError::Unexpected {
        context,
        source: anyhow::Error::new(source),
    }
}
