use anyhow::Context;
use mimux_models::{ProfileId, ProfileName, profiles::appearance::ProfileAppearance};
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct UpdateProfileAppearance {
    pub profile_id: ProfileId,
    pub appearance: ProfileAppearance,
    pub appearance_observed: ProfileAppearance,
}

#[derive(Debug, Error)]
pub enum UpdateProfileAppearanceError {
    #[error("profile not found: {0}")]
    NotFound(ProfileId),
    #[error("profile appearance changed")]
    Conflict,
    #[error("profile appearance is used by {0}")]
    InUse(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: UpdateProfileAppearance,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProfileAppearanceError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile appearance transaction")?;
    let row = sqlx::query!(
        "SELECT appearance_icon, appearance_color FROM profile WHERE profile_id = ?1",
        command.profile_id.as_ref()
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading profile appearance")?
    .ok_or(UpdateProfileAppearanceError::NotFound(command.profile_id))?;
    let current = ProfileAppearance::try_new(&row.appearance_icon, &row.appearance_color)
        .context("validating stored profile appearance")?;
    if current != command.appearance && current != command.appearance_observed {
        return Err(UpdateProfileAppearanceError::Conflict);
    }
    let color = command.appearance.color().rgb().to_string();
    let update = sqlx::query!(
        "UPDATE profile SET appearance_icon = ?1, appearance_color = ?2 WHERE profile_id = ?3",
        command.appearance.icon().as_str(),
        color,
        command.profile_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await;
    if let Err(error) = update {
        if error
            .as_database_error()
            .is_some_and(|error| error.kind() == ErrorKind::UniqueViolation)
        {
            let name = sqlx::query_scalar!(
                "SELECT name FROM profile WHERE appearance_icon = ?1 AND appearance_color = ?2",
                command.appearance.icon().as_str(),
                color,
            )
            .fetch_one(&mut *transaction)
            .await
            .context("reading conflicting profile")?;
            return Err(UpdateProfileAppearanceError::InUse(
                ProfileName::try_new(name).context("validating conflicting profile name")?,
            ));
        }
        return Err(anyhow::Error::new(error)
            .context("updating profile appearance")
            .into());
    }
    transaction
        .commit()
        .await
        .context("committing profile appearance")?;
    Ok(())
}
