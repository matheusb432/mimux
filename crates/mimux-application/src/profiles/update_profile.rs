use std::collections::HashSet;

use anyhow::Context;
use mimux_models::{ProfileId, ProfileName, ProjectId, profiles::update::ObservedChange};
use sqlx::{QueryBuilder, Sqlite, error::ErrorKind};
use thiserror::Error;

use crate::{
    database,
    profiles::{profile_project_limit_reached_after_addition, profile_terminal_tab_limit_reached},
};

const PROFILE_PROJECT_IDS_PER_UPDATE_MAX: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjectsUpdate {
    project_ids_observed: Vec<ProjectId>,
    project_ids_replacement: Vec<ProjectId>,
}

impl ProfileProjectsUpdate {
    pub fn try_new(
        project_ids_observed: Vec<ProjectId>,
        project_ids_replacement: Vec<ProjectId>,
    ) -> Result<Self, ProfileProjectsUpdateError> {
        validate_project_ids(&project_ids_observed)?;
        validate_project_ids(&project_ids_replacement)?;
        Ok(Self {
            project_ids_observed,
            project_ids_replacement,
        })
    }

    #[must_use]
    pub fn project_ids_observed(&self) -> &[ProjectId] {
        &self.project_ids_observed
    }

    #[must_use]
    pub fn project_ids_replacement(&self) -> &[ProjectId] {
        &self.project_ids_replacement
    }
}

#[derive(Debug, Error)]
pub enum ProfileProjectsUpdateError {
    #[error("profile project update exceeds {PROFILE_PROJECT_IDS_PER_UPDATE_MAX} projects")]
    TooManyProjects,
    #[error("duplicate project in profile update: {0}")]
    DuplicateProject(ProjectId),
}

#[derive(Debug)]
pub struct UpdateProfile {
    pub profile_id: ProfileId,
    pub name: Option<ObservedChange<ProfileName>>,
    pub projects: Option<ProfileProjectsUpdate>,
}

#[derive(Debug, Error)]
pub enum UpdateProfileError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("project not found: {0}")]
    ProjectNotFound(ProjectId),
    #[error("profile name changed")]
    NameConflict,
    #[error("profile already exists: {0}")]
    NameInUse(ProfileName),
    #[error("profile projects changed")]
    ProjectsConflict,
    #[error("profile project limit reached")]
    ProjectLimitReached,
    #[error("profile terminal tab limit reached")]
    TerminalTabLimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UpdateState {
    Apply,
    Applied,
}

/// Applies the selected changes together, each while its field still is what the caller observed.
/// A change already in place counts as applied, so repeating an update succeeds.
#[cqrsy::command]
pub async fn execute(
    command: UpdateProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile update transaction")?;
    let name_current = sqlx::query_scalar!(
        "SELECT name FROM profile WHERE profile_id = ?1",
        command.profile_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading profile for update")?
    .ok_or(UpdateProfileError::ProfileNotFound(command.profile_id))?;
    if let Some(name) = command.name {
        let name_current =
            ProfileName::try_new(name_current).context("validating stored profile name")?;
        update_name(&mut transaction, command.profile_id, &name_current, name).await?;
    }
    if let Some(projects) = command.projects {
        update_projects(&mut transaction, command.profile_id, &projects).await?;
    }
    transaction
        .commit()
        .await
        .context("committing profile update transaction")?;
    Ok(())
}

async fn update_name(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    profile_id: ProfileId,
    name_current: &ProfileName,
    name: ObservedChange<ProfileName>,
) -> Result<(), UpdateProfileError> {
    match classify_update(name_current, &name.observed, &name.replacement)
        .ok_or(UpdateProfileError::NameConflict)?
    {
        UpdateState::Applied => return Ok(()),
        UpdateState::Apply => {}
    }
    let update = sqlx::query!(
        "UPDATE profile SET name = ?1 WHERE profile_id = ?2",
        name.replacement.as_str(),
        profile_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await;
    match update {
        Ok(_) => Ok(()),
        // The name is the only unique column this statement writes.
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            Err(UpdateProfileError::NameInUse(name.replacement))
        }
        Err(error) => Err(anyhow::Error::new(error).context("renaming profile").into()),
    }
}

async fn update_projects(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    profile_id: ProfileId,
    projects: &ProfileProjectsUpdate,
) -> Result<(), UpdateProfileError> {
    let profile_id = *profile_id.as_ref();
    let project_ids_current = sqlx::query_scalar!(
        r#"
        SELECT project.project_id AS "project_id!"
        FROM profile_project
        JOIN project
          ON project.project_id = profile_project.project_id
         AND project.paused_at IS NULL AND project.unmanaged_at IS NULL
        WHERE profile_project.profile_id = ?1
          AND profile_project.position IS NOT NULL
        ORDER BY profile_project.position
        "#,
        profile_id,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading profile projects before update")?
    .into_iter()
    .map(ProjectId::try_new)
    .collect::<Result<Vec<_>, _>>()
    .context("validating stored profile projects before update")?;

    match classify_update(
        project_ids_current.as_slice(),
        projects.project_ids_observed(),
        projects.project_ids_replacement(),
    )
    .ok_or(UpdateProfileError::ProjectsConflict)?
    {
        UpdateState::Applied => return Ok(()),
        UpdateState::Apply => {}
    }

    let project_added = projects
        .project_ids_replacement()
        .iter()
        .any(|project_id| !project_ids_current.contains(project_id));
    replace_profile_projects(
        transaction,
        profile_id,
        &project_ids_current,
        projects.project_ids_replacement(),
    )
    .await?;
    let profile_project_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1",
        profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("counting profile projects after update")?;
    if profile_project_limit_reached_after_addition(project_added, profile_project_count) {
        return Err(UpdateProfileError::ProjectLimitReached);
    }
    if profile_terminal_tab_limit_reached(transaction, profile_id).await? {
        return Err(UpdateProfileError::TerminalTabLimitReached);
    }
    Ok(())
}

async fn replace_profile_projects(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    profile_id: i64,
    project_ids_current: &[ProjectId],
    project_ids_replacement: &[ProjectId],
) -> Result<(), UpdateProfileError> {
    validate_projects_available(transaction, project_ids_replacement).await?;

    for project_id in project_ids_current
        .iter()
        .filter(|project_id| !project_ids_replacement.contains(project_id))
    {
        sqlx::query!(
            "DELETE FROM profile_project WHERE profile_id = ?1 AND project_id = ?2",
            profile_id,
            project_id.as_ref(),
        )
        .execute(&mut **transaction)
        .await
        .context("removing a project from the profile update")?;
    }

    let temporary_position_offset = i64::try_from(
        project_ids_current
            .len()
            .saturating_add(project_ids_replacement.len())
            .saturating_add(1),
    )
    .context("calculating temporary profile project positions")?;
    sqlx::query!(
        r#"
        UPDATE profile_project
        SET position = position + ?1
        WHERE profile_id = ?2
          AND position IS NOT NULL
        "#,
        temporary_position_offset,
        profile_id,
    )
    .execute(&mut **transaction)
    .await
    .context("moving profile projects to temporary positions")?;

    for (position, project_id) in project_ids_replacement.iter().enumerate() {
        let position = i64::try_from(position).context("converting profile project position")?;
        sqlx::query!(
            r#"
            INSERT INTO profile_project (profile_id, project_id, position)
            VALUES (?1, ?2, ?3)
            ON CONFLICT (profile_id, project_id) DO UPDATE SET position = excluded.position
            "#,
            profile_id,
            project_id.as_ref(),
            position,
        )
        .execute(&mut **transaction)
        .await
        .context("writing an ordered profile project")?;
    }
    Ok(())
}

fn validate_project_ids(project_ids: &[ProjectId]) -> Result<(), ProfileProjectsUpdateError> {
    if project_ids.len() > PROFILE_PROJECT_IDS_PER_UPDATE_MAX {
        return Err(ProfileProjectsUpdateError::TooManyProjects);
    }
    let mut unique = HashSet::with_capacity(project_ids.len());
    if let Some(project_id) = project_ids
        .iter()
        .find(|project_id| !unique.insert(*project_id))
    {
        return Err(ProfileProjectsUpdateError::DuplicateProject(
            (*project_id).clone(),
        ));
    }
    Ok(())
}

/// What is left to do, or none when the field is neither what was observed nor the replacement.
fn classify_update<T: PartialEq + ?Sized>(
    current: &T,
    observed: &T,
    replacement: &T,
) -> Option<UpdateState> {
    if current == replacement {
        Some(UpdateState::Applied)
    } else if current == observed {
        Some(UpdateState::Apply)
    } else {
        None
    }
}

async fn validate_projects_available(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    project_ids: &[ProjectId],
) -> Result<(), UpdateProfileError> {
    if project_ids.is_empty() {
        return Ok(());
    }

    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT project_id FROM project \
         WHERE paused_at IS NULL AND unmanaged_at IS NULL AND project_id IN (",
    );
    let mut separated = query.separated(", ");
    for project_id in project_ids {
        separated.push_bind(project_id.as_ref());
    }
    separated.push_unseparated(")");
    let project_ids_available = query
        .build_query_scalar::<String>()
        .fetch_all(&mut **transaction)
        .await
        .context("checking projects for profile update")?
        .into_iter()
        .collect::<HashSet<_>>();

    if let Some(project_id) = project_ids
        .iter()
        .find(|project_id| !project_ids_available.contains(project_id.as_ref()))
    {
        return Err(UpdateProfileError::ProjectNotFound(project_id.clone()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn project_ids(count: usize) -> Vec<ProjectId> {
        (0..count)
            .map(|index| {
                let first = char::from(b'A' + u8::try_from(index / 26).unwrap());
                let second = char::from(b'A' + u8::try_from(index % 26).unwrap());
                project_id(&format!("P{first}{second}"))
            })
            .collect()
    }

    #[test]
    fn classifies_applied_retries_and_concurrent_changes() {
        let classify = |current| classify_update(current, "observed", "replacement");

        assert_eq!(classify("observed"), Some(UpdateState::Apply));
        assert_eq!(classify("replacement"), Some(UpdateState::Applied));
        assert_eq!(classify("another"), None);
    }

    #[test]
    fn rejects_duplicate_project_identities() {
        assert!(matches!(
            ProfileProjectsUpdate::try_new(
                Vec::new(),
                vec![project_id("ONE"), project_id("one")],
            ),
            Err(ProfileProjectsUpdateError::DuplicateProject(project_id))
                if project_id.as_ref() == "ONE"
        ));
    }

    #[test]
    fn accepts_the_project_limit_and_rejects_larger_collections() {
        let maximum = project_ids(PROFILE_PROJECT_IDS_PER_UPDATE_MAX);
        assert!(ProfileProjectsUpdate::try_new(maximum.clone(), maximum.clone()).is_ok());

        let too_many = project_ids(PROFILE_PROJECT_IDS_PER_UPDATE_MAX + 1);
        assert!(matches!(
            ProfileProjectsUpdate::try_new(too_many.clone(), Vec::new()),
            Err(ProfileProjectsUpdateError::TooManyProjects)
        ));
        assert!(matches!(
            ProfileProjectsUpdate::try_new(Vec::new(), too_many),
            Err(ProfileProjectsUpdateError::TooManyProjects)
        ));
    }
}
