use anyhow::Context;
use mimux_models::{ProfileId, ProfileName, TerminalBuiltInAction};
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct CreateProfile {
    pub profile_name: ProfileName,
}

#[derive(Debug, Error)]
pub enum CreateProfileError {
    #[error("profile already exists: {0}")]
    AlreadyExists(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

// TODO: add integration tests for this and other query/commands @
// crates/mimux-application/tests
/// Creates an empty profile at the end of the ordered collection.
#[cqrsy::command]
pub async fn execute(
    command: CreateProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProfileId, CreateProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile create transaction")?;
    let insert = sqlx::query_scalar!(
        r#"
        INSERT INTO profile (name, position)
        SELECT $1, COALESCE(MAX(position), -1) + 1
        FROM profile
        RETURNING profile_id AS "profile_id!: i64"
        "#,
        command.profile_name.as_str(),
    )
    .fetch_one(&mut *transaction)
    .await;
    let profile_id = match insert {
        Ok(profile_id) => profile_id,
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            return Err(CreateProfileError::AlreadyExists(command.profile_name));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("inserting profile")
                .into());
        }
    };
    insert_default_profile_cmd_palette(&mut transaction, profile_id)
        .await
        .context("creating default profile command palette")?;
    insert_default_profile_keybar(&mut transaction, profile_id)
        .await
        .context("creating default profile keybar")?;

    transaction
        .commit()
        .await
        .context("committing profile create transaction")?;
    ProfileId::try_new(profile_id)
        .context("validating created profile identity")
        .map_err(Into::into)
}

async fn insert_default_profile_cmd_palette(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
) -> anyhow::Result<()> {
    let cmd_palette_menu_id = sqlx::query_scalar!(
        r#"
        INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id)
        VALUES (?1, 'Main', 'circle-dot')
        RETURNING cmd_palette_menu_id AS "cmd_palette_menu_id!: i64"
        "#,
        profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("creating default profile command palette menu")?;
    sqlx::query!(
        r#"
        INSERT INTO profile_cmd_palette (profile_id, cmd_palette_menu_id)
        VALUES (?1, ?2)
        "#,
        profile_id,
        cmd_palette_menu_id,
    )
    .execute(&mut **transaction)
    .await
    .context("setting default profile command palette menu")?;
    for (position, built_in_action) in TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS
        .into_iter()
        .enumerate()
    {
        let position =
            i64::try_from(position).context("positioning default command palette action")?;
        sqlx::query!(
            r#"
            INSERT INTO cmd_palette_menu_entry (
                profile_id,
                cmd_palette_menu_id,
                position,
                built_in_action
            )
            VALUES (?1, ?2, ?3, ?4)
            "#,
            profile_id,
            cmd_palette_menu_id,
            position,
            built_in_action.as_str(),
        )
        .execute(&mut **transaction)
        .await
        .context("adding default profile command palette action")?;
    }
    Ok(())
}

async fn insert_default_profile_keybar(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
) -> anyhow::Result<()> {
    for (position, built_in_action) in TerminalBuiltInAction::KEYBAR_DEFAULTS
        .into_iter()
        .enumerate()
    {
        let position = i64::try_from(position).context("positioning default keybar action")?;
        sqlx::query!(
            r#"
            INSERT INTO profile_keybar_action (profile_id, position, built_in_action)
            VALUES (?1, ?2, ?3)
            "#,
            profile_id,
            position,
            built_in_action.as_str(),
        )
        .execute(&mut **transaction)
        .await
        .context("adding default profile keybar action")?;
    }
    Ok(())
}
