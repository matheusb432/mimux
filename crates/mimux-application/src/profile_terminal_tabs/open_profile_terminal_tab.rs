use anyhow::Context as _;
use mimux_models::{
    HostSession, MachineName, PROFILE_TERMINAL_TABS_MAX, ProfileId, ProfileTerminalTabs, RemoteHost,
};
use thiserror::Error;

use super::persistence;
use crate::database;

#[derive(Debug)]
pub struct OpenProfileTerminalTab {
    pub profile_id: ProfileId,
    pub session: HostSession,
    /// A tab of the session's project that a new tab follows. Without one, or once it is no
    /// longer one of the project's tabs, a new tab goes after the project's others; an open
    /// tab keeps its place.
    pub insert_after: Option<HostSession>,
}

#[derive(Debug, Error)]
pub enum OpenProfileTerminalTabError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("terminal session is not managed by profile {profile_id}: {session}")]
    SessionNotManaged {
        profile_id: ProfileId,
        session: HostSession,
    },
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("profile terminal tabs are at capacity: {0}")]
    Capacity(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Saves one managed project session, on this machine or a configured host, as an open tab.
#[cqrsy::command]
pub async fn execute(
    command: OpenProfileTerminalTab,
    connection: &mut sqlx::SqliteConnection,
    local_machine: &MachineName,
    configured_hosts: &[RemoteHost],
) -> Result<ProfileTerminalTabs, OpenProfileTerminalTabError> {
    if let Some(host) = command.session.host()
        && !configured_hosts.contains(host)
    {
        return Err(OpenProfileTerminalTabError::UnknownHost(host.clone()));
    }
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile terminal tab open transaction")?;
    if !persistence::profile_exists(&mut transaction, command.profile_id).await? {
        return Err(OpenProfileTerminalTabError::ProfileNotFound(
            command.profile_id,
        ));
    }
    let owner = persistence::resolve_managed_project_session(
        &mut transaction,
        command.profile_id,
        command.session.name(),
    )
    .await?
    .ok_or_else(|| OpenProfileTerminalTabError::SessionNotManaged {
        profile_id: command.profile_id,
        session: command.session.clone(),
    })?;

    let machine = command.session.machine(local_machine).as_ref();
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM project_terminal_tab \
         WHERE project_id = ?1 AND host = ?2 AND session_name = ?3)",
    )
    .bind(owner.project_id.as_ref())
    .bind(machine)
    .bind(command.session.name().as_ref())
    .fetch_one(&mut *transaction)
    .await
    .context("checking existing profile terminal tab")?;
    if !exists {
        ensure_capacity(&mut transaction, &owner.project_id).await?;
        let mut sessions = persistence::load_project_tab_sessions(
            &mut transaction,
            &owner.project_id,
            local_machine,
        )
        .await?;
        sqlx::query(
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             SELECT ?1, ?2, ?3, ifnull(max(position) + 1, 0) \
             FROM project_terminal_tab WHERE project_id = ?1",
        )
        .bind(owner.project_id.as_ref())
        .bind(machine)
        .bind(command.session.name().as_ref())
        .execute(&mut *transaction)
        .await
        .context("opening profile terminal tab")?;
        let anchor_index = command
            .insert_after
            .as_ref()
            .and_then(|anchor| sessions.iter().position(|session| session == anchor));
        if let Some(anchor_index) = anchor_index
            && anchor_index + 1 < sessions.len()
        {
            sessions.insert(anchor_index + 1, command.session);
            persistence::store_project_tab_order(
                &mut transaction,
                &owner.project_id,
                &sessions,
                local_machine,
            )
            .await?;
        }
    }

    let tabs = persistence::load_tabs(&mut transaction, command.profile_id, local_machine)
        .await?
        .context("profile disappeared during terminal tab open")?;
    transaction
        .commit()
        .await
        .context("committing profile terminal tab open transaction")?;
    Ok(tabs)
}

async fn ensure_capacity(
    connection: &mut sqlx::SqliteConnection,
    project_id: &mimux_models::ProjectId,
) -> Result<(), OpenProfileTerminalTabError> {
    let profile_tab_counts = sqlx::query_as::<_, (i64, i64)>(
        "SELECT profile_project.profile_id, count(project_terminal_tab.session_name) \
         FROM profile_project \
         JOIN project ON project.project_id = profile_project.project_id \
         LEFT JOIN project_terminal_tab \
           ON project_terminal_tab.project_id = profile_project.project_id \
         WHERE profile_project.profile_id IN ( \
             SELECT profile_id FROM profile_project \
             WHERE project_id = ?1 AND position IS NOT NULL \
         ) \
           AND profile_project.position IS NOT NULL \
           AND project.paused_at IS NULL AND project.unmanaged_at IS NULL \
         GROUP BY profile_project.profile_id",
    )
    .bind(project_id.as_ref())
    .fetch_all(connection)
    .await
    .context("counting open terminal tabs for project profiles")?;
    for (profile_id, tab_count) in profile_tab_counts {
        if usize::try_from(tab_count).unwrap_or(usize::MAX) >= PROFILE_TERMINAL_TABS_MAX {
            return Err(OpenProfileTerminalTabError::Capacity(
                ProfileId::try_new(profile_id).context("validating terminal profile ID")?,
            ));
        }
    }
    Ok(())
}
