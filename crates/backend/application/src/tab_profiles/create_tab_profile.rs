use anyhow::Context;
use models::{TabProfileError, TabProfileName, TabProfiles};
use sqlx::error::ErrorKind;
use thiserror::Error;
use wire::CreateTabProfileRequest;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct CreateTabProfile {
    pub request: CreateTabProfileRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    InvalidProfileName(#[from] TabProfileError),
    #[error("profile already exists: {name}")]
    AlreadyExists { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an empty tab profile at the end of the ordered collection.
#[cqrsy::command]
pub async fn execute(
    command: CreateTabProfile,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let name = TabProfileName::try_new(command.request.name)?;
    let name_string = name.as_str().to_string();

    let mut transaction = database
        .begin_write()
        .await
        .context("starting tab profile create transaction")?;
    let insert = sqlx::query!(
        r#"
        INSERT INTO tab_profile (name, position)
        SELECT $1, COALESCE(MAX(position), -1) + 1
        FROM tab_profile
        "#,
        name_string,
    )
    .execute(&mut *transaction)
    .await;
    if let Err(error) = insert {
        if error
            .as_database_error()
            .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation)
        {
            return Err(Error::AlreadyExists { name: name_string });
        }
        return Err(anyhow::Error::new(error)
            .context("inserting tab profile")
            .into());
    }

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab profile create transaction")?;
    Ok(config)
}
