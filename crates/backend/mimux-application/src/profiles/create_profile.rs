use anyhow::Context;
use mimux_models::ProfileName;
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::ports::AppDbStore;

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

/// Creates an empty profile at the end of the ordered collection.
#[cqrsy::command]
pub async fn execute(
    command: CreateProfile,
    database: &impl AppDbStore,
) -> Result<(), CreateProfileError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile create transaction")?;
    let insert = sqlx::query!(
        r#"
        INSERT INTO profile (name, position)
        SELECT $1, COALESCE(MAX(position), -1) + 1
        FROM profile
        "#,
        command.profile_name.as_str(),
    )
    .execute(&mut *transaction)
    .await;
    if let Err(error) = insert {
        if error
            .as_database_error()
            .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation)
        {
            return Err(CreateProfileError::AlreadyExists(command.profile_name));
        }
        return Err(anyhow::Error::new(error)
            .context("inserting profile")
            .into());
    }

    transaction
        .commit()
        .await
        .context("committing profile create transaction")?;
    Ok(())
}
