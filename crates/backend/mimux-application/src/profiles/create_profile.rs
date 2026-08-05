use anyhow::Context;
use mimux_models::{ProfileError, ProfileName};
use mimux_wire::CreateProfileRequest;
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct CreateProfile {
    pub request: CreateProfileRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    InvalidProfileName(#[from] ProfileError),
    #[error("profile already exists: {profile_name}")]
    AlreadyExists { profile_name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an empty profile at the end of the ordered collection.
#[cqrsy::command]
pub async fn execute(command: CreateProfile, database: &impl AppDbStore) -> Result<(), Error> {
    let profile_name = ProfileName::try_new(command.request.profile_name)?;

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
        profile_name.as_str(),
    )
    .execute(&mut *transaction)
    .await;
    if let Err(error) = insert {
        if error
            .as_database_error()
            .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation)
        {
            return Err(Error::AlreadyExists {
                profile_name: profile_name.as_str().to_owned(),
            });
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
