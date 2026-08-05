use anyhow::Context;
use mimux_wire::{MoveProfileProjectRequest, ProjectMoveDirection};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug, PartialEq, Eq)]
enum MoveState {
    Apply {
        target_position: i64,
        adjacent_position: i64,
    },
    Applied,
}

#[derive(Debug)]
pub struct MoveProfileProject {
    pub request: MoveProfileProjectRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("project not found: {profile_name}/{project_session_name}")]
    ProjectNotFound {
        profile_name: String,
        project_session_name: String,
    },
    #[error("project ordering changed")]
    Conflict,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Moves one project by one position when the persisted ordering matches the request.
#[cqrsy::command]
pub async fn execute(command: MoveProfileProject, database: &impl AppDbStore) -> Result<(), Error> {
    if command.request.adjacent_project_session_name == command.request.project_session_name {
        return Err(Error::Conflict);
    }

    let mut transaction = database
        .begin_write()
        .await
        .context("starting project move transaction")?;
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            target.position AS "target_position?",
            adjacent.position AS "adjacent_position?"
        FROM profile
        LEFT JOIN profile_project AS target
          ON target.profile_id = profile.profile_id
         AND target.project_session_name = ?1
        LEFT JOIN profile_project AS adjacent
          ON adjacent.profile_id = profile.profile_id
         AND adjacent.project_session_name = ?2
        WHERE profile.name = ?3
        "#,
        command.request.project_session_name,
        command.request.adjacent_project_session_name,
        command.request.profile_name,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project move rows")?;
    let Some(rows) = rows else {
        return Err(project_not_found(&command.request));
    };
    let (Some(target_position_actual), Some(adjacent_position_actual)) =
        (rows.target_position, rows.adjacent_position)
    else {
        return Err(project_not_found(&command.request));
    };

    match classify_move(
        &command.request,
        target_position_actual,
        adjacent_position_actual,
    )? {
        MoveState::Applied => {}
        MoveState::Apply {
            target_position,
            adjacent_position,
        } => {
            swap_project_positions(
                &mut transaction,
                rows.profile_id,
                &command.request.project_session_name,
                &command.request.adjacent_project_session_name,
                target_position,
                adjacent_position,
            )
            .await
            .context("swapping project positions")?;
        }
    }

    transaction
        .commit()
        .await
        .context("committing project move transaction")?;
    Ok(())
}

async fn swap_project_positions(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
    target_project_session_name: &str,
    adjacent_project_session_name: &str,
    target_position: i64,
    adjacent_position: i64,
) -> anyhow::Result<()> {
    let temporary_position = sqlx::query_scalar!(
        r#"
        SELECT COALESCE(MAX(position), -1) + 1 AS "temporary_position!"
        FROM profile_project
        WHERE profile_id = ?1
        "#,
        profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("selecting temporary project position")?;

    sqlx::query!(
        "UPDATE profile_project \
         SET position = ?1 \
         WHERE profile_id = ?2 AND project_session_name = ?3",
        temporary_position,
        profile_id,
        target_project_session_name,
    )
    .execute(&mut **transaction)
    .await
    .context("moving target project to temporary position")?;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = ?1 \
         WHERE profile_id = ?2 AND project_session_name = ?3",
        target_position,
        profile_id,
        adjacent_project_session_name,
    )
    .execute(&mut **transaction)
    .await
    .context("moving adjacent project to target position")?;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = ?1 \
         WHERE profile_id = ?2 AND project_session_name = ?3",
        adjacent_position,
        profile_id,
        target_project_session_name,
    )
    .execute(&mut **transaction)
    .await
    .context("moving target project to adjacent position")?;
    Ok(())
}

fn classify_move(
    command: &MoveProfileProjectRequest,
    target_position_actual: i64,
    adjacent_position_actual: i64,
) -> Result<MoveState, Error> {
    let target_position_observed = i64::from(command.position);
    let adjacent_position_observed = match command.direction {
        ProjectMoveDirection::Up => command
            .position
            .checked_sub(1)
            .map(i64::from)
            .ok_or(Error::Conflict)?,
        ProjectMoveDirection::Down => command
            .position
            .checked_add(1)
            .map(i64::from)
            .ok_or(Error::Conflict)?,
    };

    if (target_position_actual, adjacent_position_actual)
        == (target_position_observed, adjacent_position_observed)
    {
        return Ok(MoveState::Apply {
            target_position: target_position_actual,
            adjacent_position: adjacent_position_actual,
        });
    }
    if (target_position_actual, adjacent_position_actual)
        == (adjacent_position_observed, target_position_observed)
    {
        return Ok(MoveState::Applied);
    }
    Err(Error::Conflict)
}

fn project_not_found(command: &MoveProfileProjectRequest) -> Error {
    Error::ProjectNotFound {
        profile_name: command.profile_name.clone(),
        project_session_name: command.project_session_name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_the_exact_post_state_as_already_applied() {
        let request = MoveProfileProjectRequest {
            profile_name: "work".into(),
            project_session_name: "two".into(),
            position: 1,
            direction: ProjectMoveDirection::Up,
            adjacent_project_session_name: "one".into(),
        };

        assert_eq!(classify_move(&request, 0, 1).unwrap(), MoveState::Applied);
    }
}
