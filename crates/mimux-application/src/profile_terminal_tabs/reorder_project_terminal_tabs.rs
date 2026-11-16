use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{HostSession, MachineName, PROFILE_TERMINAL_TABS_MAX, ProjectId};
use thiserror::Error;

use super::persistence;
use crate::database;

/// A project's tabs in a new order, with the order the client observed before reordering them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectTerminalTabsReorder {
    sessions_observed: Vec<HostSession>,
    sessions_replacement: Vec<HostSession>,
}

impl ProjectTerminalTabsReorder {
    pub fn try_new(
        sessions_observed: Vec<HostSession>,
        sessions_replacement: Vec<HostSession>,
    ) -> Result<Self, ProjectTerminalTabsReorderError> {
        let observed = unique_sessions(&sessions_observed)?;
        let replacement = unique_sessions(&sessions_replacement)?;
        if observed != replacement {
            return Err(ProjectTerminalTabsReorderError::SessionsDiffer);
        }
        Ok(Self {
            sessions_observed,
            sessions_replacement,
        })
    }

    #[must_use]
    pub fn sessions_observed(&self) -> &[HostSession] {
        &self.sessions_observed
    }

    #[must_use]
    pub fn sessions_replacement(&self) -> &[HostSession] {
        &self.sessions_replacement
    }
}

fn unique_sessions(
    sessions: &[HostSession],
) -> Result<HashSet<&HostSession>, ProjectTerminalTabsReorderError> {
    if sessions.len() > PROFILE_TERMINAL_TABS_MAX {
        return Err(ProjectTerminalTabsReorderError::TooManySessions);
    }
    let mut unique = HashSet::with_capacity(sessions.len());
    if let Some(session) = sessions.iter().find(|session| !unique.insert(*session)) {
        return Err(ProjectTerminalTabsReorderError::DuplicateSession(
            session.clone(),
        ));
    }
    Ok(unique)
}

#[derive(Debug, Error)]
pub enum ProjectTerminalTabsReorderError {
    #[error("terminal tab order exceeds {PROFILE_TERMINAL_TABS_MAX} sessions")]
    TooManySessions,
    #[error("duplicate session in terminal tab order: {0}")]
    DuplicateSession(HostSession),
    #[error("reordered terminal tabs differ from the observed tabs")]
    SessionsDiffer,
}

#[derive(Debug)]
pub struct ReorderProjectTerminalTabs {
    pub project_id: ProjectId,
    pub reorder: ProjectTerminalTabsReorder,
}

#[derive(Debug, Error)]
pub enum ReorderProjectTerminalTabsError {
    #[error("project not found: {0}")]
    ProjectNotFound(ProjectId),
    #[error("project terminal tabs changed")]
    Conflict,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReorderState {
    Apply,
    Applied,
}

/// Stores a project's tabs in a new order for every profile that shows the project, unless its
/// tabs or their order changed since the client observed them.
#[cqrsy::command]
pub async fn execute(
    command: ReorderProjectTerminalTabs,
    connection: &mut sqlx::SqliteConnection,
    local_machine: &MachineName,
) -> Result<(), ReorderProjectTerminalTabsError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project terminal tab reorder transaction")?;
    let project_exists =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM project WHERE project_id = ?1)")
            .bind(command.project_id.as_ref())
            .fetch_one(&mut *transaction)
            .await
            .context("checking project for terminal tab reorder")?;
    if !project_exists {
        return Err(ReorderProjectTerminalTabsError::ProjectNotFound(
            command.project_id,
        ));
    }

    let sessions_current = persistence::load_project_tab_sessions(
        &mut transaction,
        &command.project_id,
        local_machine,
    )
    .await?;
    if classify_reorder(&sessions_current, &command.reorder)? == ReorderState::Apply {
        persistence::store_project_tab_order(
            &mut transaction,
            &command.project_id,
            command.reorder.sessions_replacement(),
            local_machine,
        )
        .await?;
    }
    transaction
        .commit()
        .await
        .context("committing project terminal tab reorder transaction")?;
    Ok(())
}

fn classify_reorder(
    sessions_current: &[HostSession],
    reorder: &ProjectTerminalTabsReorder,
) -> Result<ReorderState, ReorderProjectTerminalTabsError> {
    if sessions_current == reorder.sessions_replacement() {
        return Ok(ReorderState::Applied);
    }
    if sessions_current == reorder.sessions_observed() {
        return Ok(ReorderState::Apply);
    }
    Err(ReorderProjectTerminalTabsError::Conflict)
}

#[cfg(test)]
mod tests {
    use mimux_models::SessionName;

    use super::*;

    fn session(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

    fn sessions(names: &[&str]) -> Vec<HostSession> {
        names.iter().map(|name| session(name)).collect()
    }

    fn reorder(observed: &[&str], replacement: &[&str]) -> ProjectTerminalTabsReorder {
        ProjectTerminalTabsReorder::try_new(sessions(observed), sessions(replacement)).unwrap()
    }

    #[test]
    fn classifies_applied_retries_and_concurrent_changes() {
        let reorder = reorder(&["alpha", "alpha-1"], &["alpha-1", "alpha"]);

        assert_eq!(
            classify_reorder(&sessions(&["alpha", "alpha-1"]), &reorder).unwrap(),
            ReorderState::Apply
        );
        assert_eq!(
            classify_reorder(&sessions(&["alpha-1", "alpha"]), &reorder).unwrap(),
            ReorderState::Applied
        );
        assert!(matches!(
            classify_reorder(&sessions(&["alpha", "alpha-1", "alpha-2"]), &reorder),
            Err(ReorderProjectTerminalTabsError::Conflict)
        ));
    }

    #[test]
    fn rejects_duplicates_and_orders_of_other_sessions() {
        assert!(matches!(
            ProjectTerminalTabsReorder::try_new(
                sessions(&["alpha", "alpha"]),
                sessions(&["alpha", "alpha"]),
            ),
            Err(ProjectTerminalTabsReorderError::DuplicateSession(duplicate))
                if duplicate == session("alpha")
        ));
        assert!(matches!(
            ProjectTerminalTabsReorder::try_new(
                sessions(&["alpha", "alpha-1"]),
                sessions(&["alpha-1", "alpha-2"]),
            ),
            Err(ProjectTerminalTabsReorderError::SessionsDiffer)
        ));
        assert!(matches!(
            ProjectTerminalTabsReorder::try_new(sessions(&["alpha"]), Vec::new()),
            Err(ProjectTerminalTabsReorderError::SessionsDiffer)
        ));
    }

    #[test]
    fn accepts_the_tab_limit_and_rejects_longer_orders() {
        let names = |count: usize| {
            (0..count)
                .map(|index| session(&format!("alpha-{}", index + 1)))
                .collect::<Vec<_>>()
        };
        let maximum = names(PROFILE_TERMINAL_TABS_MAX);
        assert!(ProjectTerminalTabsReorder::try_new(maximum.clone(), maximum).is_ok());
        let too_many = names(PROFILE_TERMINAL_TABS_MAX + 1);
        assert!(matches!(
            ProjectTerminalTabsReorder::try_new(too_many.clone(), too_many),
            Err(ProjectTerminalTabsReorderError::TooManySessions)
        ));
    }
}
