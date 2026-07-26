use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;
use wire::{MoveTabProfileTabRequest, TabMoveDirection};

use super::persistence::load_tab_profiles;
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
pub struct MoveTabProfileTab {
    pub request: MoveTabProfileTabRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("tab not found: {profile}/{tab}")]
    TabNotFound { profile: String, tab: String },
    #[error("tab ordering changed")]
    Conflict,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Moves one tab by one position when the persisted ordering matches the request.
#[cqrsy::command]
pub async fn execute(
    command: MoveTabProfileTab,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    if command.request.adjacent_tab == command.request.tab {
        return Err(Error::Conflict);
    }

    let mut transaction = database
        .begin_write()
        .await
        .context("starting tab move transaction")?;
    let rows = sqlx::query!(
        r#"
        SELECT
            tab_profile.tab_profile_id AS "tab_profile_id!",
            target.position AS "target_position?",
            adjacent.position AS "adjacent_position?"
        FROM tab_profile
        LEFT JOIN tab_profile_tab AS target
          ON target.tab_profile_id = tab_profile.tab_profile_id
         AND target.session_name = ?1
        LEFT JOIN tab_profile_tab AS adjacent
          ON adjacent.tab_profile_id = tab_profile.tab_profile_id
         AND adjacent.session_name = ?2
        WHERE tab_profile.name = ?3
        "#,
        command.request.tab,
        command.request.adjacent_tab,
        command.request.profile,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving tab move rows")?;
    let Some(rows) = rows else {
        return Err(tab_not_found(&command.request));
    };
    let (Some(target_position_actual), Some(adjacent_position_actual)) =
        (rows.target_position, rows.adjacent_position)
    else {
        return Err(tab_not_found(&command.request));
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
            swap_tab_positions(
                &mut transaction,
                rows.tab_profile_id,
                &command.request.tab,
                &command.request.adjacent_tab,
                target_position,
                adjacent_position,
            )
            .await
            .context("swapping tab positions")?;
        }
    }

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab move transaction")?;
    Ok(config)
}

async fn swap_tab_positions(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    tab_profile_id: i64,
    target_tab: &str,
    adjacent_tab: &str,
    target_position: i64,
    adjacent_position: i64,
) -> anyhow::Result<()> {
    let temporary_position = sqlx::query_scalar!(
        r#"
        SELECT COALESCE(MAX(position), -1) + 1 AS "temporary_position!"
        FROM tab_profile_tab
        WHERE tab_profile_id = ?1
        "#,
        tab_profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("selecting temporary tab position")?;

    sqlx::query!(
        "UPDATE tab_profile_tab \
         SET position = ?1 \
         WHERE tab_profile_id = ?2 AND session_name = ?3",
        temporary_position,
        tab_profile_id,
        target_tab,
    )
    .execute(&mut **transaction)
    .await
    .context("moving target tab to temporary position")?;
    sqlx::query!(
        "UPDATE tab_profile_tab \
         SET position = ?1 \
         WHERE tab_profile_id = ?2 AND session_name = ?3",
        target_position,
        tab_profile_id,
        adjacent_tab,
    )
    .execute(&mut **transaction)
    .await
    .context("moving adjacent tab to target position")?;
    sqlx::query!(
        "UPDATE tab_profile_tab \
         SET position = ?1 \
         WHERE tab_profile_id = ?2 AND session_name = ?3",
        adjacent_position,
        tab_profile_id,
        target_tab,
    )
    .execute(&mut **transaction)
    .await
    .context("moving target tab to adjacent position")?;
    Ok(())
}

fn classify_move(
    command: &MoveTabProfileTabRequest,
    target_position_actual: i64,
    adjacent_position_actual: i64,
) -> Result<MoveState, Error> {
    let target_position_observed = i64::from(command.position);
    let adjacent_position_observed = match command.direction {
        TabMoveDirection::Up => command
            .position
            .checked_sub(1)
            .map(i64::from)
            .ok_or(Error::Conflict)?,
        TabMoveDirection::Down => command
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

fn tab_not_found(command: &MoveTabProfileTabRequest) -> Error {
    Error::TabNotFound {
        profile: command.profile.clone(),
        tab: command.tab.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_the_exact_post_state_as_already_applied() {
        let request = MoveTabProfileTabRequest {
            profile: "work".into(),
            tab: "two".into(),
            position: 1,
            direction: TabMoveDirection::Up,
            adjacent_tab: "one".into(),
        };

        assert_eq!(classify_move(&request, 0, 1).unwrap(), MoveState::Applied);
    }
}
