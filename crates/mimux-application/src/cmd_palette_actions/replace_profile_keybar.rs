use anyhow::Context;
use mimux_models::{
    CmdPaletteActionId, ProfileId, ProfileKeybarConfiguration, TerminalActionTarget,
};
use thiserror::Error;

use super::{find_missing_cmd_palette_action, terminal_action_target_storage};
use crate::database;

#[derive(Debug)]
pub struct ReplaceProfileKeybar {
    pub profile_id: ProfileId,
    pub configuration: ProfileKeybarConfiguration,
}

#[derive(Debug, Error)]
pub enum ReplaceProfileKeybarError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("command palette action not found: {0}")]
    CmdPaletteActionNotFound(CmdPaletteActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceProfileKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceProfileKeybarError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile keybar replacement transaction")?;
    let profile_id = *command.profile_id.as_ref();
    let profile_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1) AS `exists!: bool`",
        profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("resolving profile keybar")?;
    if !profile_exists {
        return Err(ReplaceProfileKeybarError::ProfileNotFound(
            command.profile_id,
        ));
    }
    let referenced_action_ids = command
        .configuration
        .placements()
        .iter()
        .filter_map(|target| match target {
            TerminalActionTarget::Custom(action_id) => Some(*action_id),
            TerminalActionTarget::BuiltIn(_) => None,
        });
    if let Some(action_id) =
        find_missing_cmd_palette_action(&mut transaction, referenced_action_ids).await?
    {
        return Err(ReplaceProfileKeybarError::CmdPaletteActionNotFound(
            action_id,
        ));
    }

    sqlx::query!(
        "DELETE FROM profile_keybar_action WHERE profile_id = ?1",
        profile_id,
    )
    .execute(&mut *transaction)
    .await
    .context("deleting replaced profile keybar actions")?;
    for (position, target) in command.configuration.placements().iter().enumerate() {
        let position = i64::try_from(position).context("positioning profile keybar action")?;
        let target = terminal_action_target_storage(*target);
        sqlx::query!(
            r#"
            INSERT INTO profile_keybar_action (
                profile_id,
                position,
                cmd_palette_action_id,
                built_in_action
            )
            VALUES (?1, ?2, ?3, ?4)
            "#,
            profile_id,
            position,
            target.cmd_palette_action_id,
            target.built_in_action,
        )
        .execute(&mut *transaction)
        .await
        .context("inserting profile keybar action")?;
    }

    transaction
        .commit()
        .await
        .context("committing profile keybar replacement transaction")?;
    Ok(())
}
