use std::collections::HashSet;

use anyhow::Context;
use mimux_models::{ProfileId, ProfileName, profiles::appearance::ProfileAppearance};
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
    #[error("all profile appearances are in use")]
    AppearancesExhausted,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an empty profile at the end of the ordered collection.
#[cqrsy::command]
pub async fn execute(
    command: CreateProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProfileId, CreateProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile create transaction")?;
    let appearances = sqlx::query!("SELECT appearance_icon, appearance_color FROM profile")
        .fetch_all(&mut *transaction)
        .await
        .context("reading assigned profile appearances")?
        .into_iter()
        .map(|row| ProfileAppearance::try_new(&row.appearance_icon, &row.appearance_color))
        .collect::<Result<HashSet<_>, _>>()
        .context("validating assigned profile appearances")?;
    let appearance = ProfileAppearance::candidates()
        .find(|candidate| !appearances.contains(candidate))
        .ok_or(CreateProfileError::AppearancesExhausted)?;
    let color = appearance.color().rgb().to_string();
    let insert = sqlx::query_scalar!(
        r#"
        INSERT INTO profile (name, position, appearance_icon, appearance_color)
        SELECT $1, COALESCE(MAX(position), -1) + 1, $2, $3
        FROM profile
        RETURNING profile_id AS "profile_id!: i64"
        "#,
        command.profile_name.as_str(),
        appearance.icon().as_str(),
        color,
    )
    .fetch_all(&mut *transaction)
    .await;
    let profile_id = match insert {
        Ok(mut rows) => rows.pop().context("created profile row is missing")?,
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
    let profile_id =
        ProfileId::try_new(profile_id).context("validating created profile identity")?;
    transaction
        .commit()
        .await
        .context("committing profile create transaction")?;
    Ok(profile_id)
}
