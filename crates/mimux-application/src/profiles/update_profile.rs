use std::collections::HashSet;

use anyhow::Context;
use mimux_models::{ProfileId, ProjectId};
use sqlx::{QueryBuilder, Sqlite};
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
    pub projects: ProfileProjectsUpdate,
}

#[derive(Debug, Error)]
pub enum UpdateProfileError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("project not found: {0}")]
    ProjectNotFound(ProjectId),
    #[error("profile projects changed")]
    Conflict,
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

#[cqrsy::command]
pub async fn execute(
    command: UpdateProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile update transaction")?;
    let profile_id = *command.profile_id.as_ref();
    let profile_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1) AS `exists!: bool`",
        profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("checking profile for update")?;
    if !profile_exists {
        return Err(UpdateProfileError::ProfileNotFound(command.profile_id));
    }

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
    .fetch_all(&mut *transaction)
    .await
    .context("reading profile projects before update")?
    .into_iter()
    .map(ProjectId::try_new)
    .collect::<Result<Vec<_>, _>>()
    .context("validating stored profile projects before update")?;

    match classify_update(&project_ids_current, &command.projects)? {
        UpdateState::Applied => {
            transaction
                .commit()
                .await
                .context("committing idempotent profile update")?;
            return Ok(());
        }
        UpdateState::Apply => {}
    }

    let project_added = command
        .projects
        .project_ids_replacement()
        .iter()
        .any(|project_id| !project_ids_current.contains(project_id));
    replace_profile_projects(
        &mut transaction,
        profile_id,
        &project_ids_current,
        command.projects.project_ids_replacement(),
    )
    .await?;
    let profile_project_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1",
        profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting profile projects after update")?;
    if profile_project_limit_reached_after_addition(project_added, profile_project_count) {
        return Err(UpdateProfileError::ProjectLimitReached);
    }
    if profile_terminal_tab_limit_reached(&mut transaction, profile_id).await? {
        return Err(UpdateProfileError::TerminalTabLimitReached);
    }

    transaction
        .commit()
        .await
        .context("committing profile update transaction")?;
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

fn classify_update(
    project_ids_current: &[ProjectId],
    update: &ProfileProjectsUpdate,
) -> Result<UpdateState, UpdateProfileError> {
    if project_ids_current == update.project_ids_replacement() {
        return Ok(UpdateState::Applied);
    }
    if project_ids_current == update.project_ids_observed() {
        return Ok(UpdateState::Apply);
    }
    Err(UpdateProfileError::Conflict)
}

async fn validate_projects_available(
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
    project_ids: &[ProjectId],
) -> Result<(), UpdateProfileError> {
    if project_ids.is_empty() {
        return Ok(());
    }

    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT project_id FROM project WHERE paused_at IS NULL AND project_id IN (",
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

    fn update(observed: &[&str], replacement: &[&str]) -> ProfileProjectsUpdate {
        ProfileProjectsUpdate::try_new(
            observed.iter().map(|value| project_id(value)).collect(),
            replacement.iter().map(|value| project_id(value)).collect(),
        )
        .unwrap()
    }

    #[test]
    fn classifies_applied_retries_and_concurrent_changes() {
        let update = update(&["ONE", "TWO"], &["TWO", "ONE"]);

        assert_eq!(
            classify_update(&[project_id("ONE"), project_id("TWO")], &update).unwrap(),
            UpdateState::Apply
        );
        assert_eq!(
            classify_update(&[project_id("TWO"), project_id("ONE")], &update).unwrap(),
            UpdateState::Applied
        );
        assert!(matches!(
            classify_update(&[project_id("ONE")], &update),
            Err(UpdateProfileError::Conflict)
        ));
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
