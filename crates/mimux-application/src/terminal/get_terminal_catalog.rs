use std::sync::Arc;

use anyhow::Context as _;
use mimux_models::{MachineName, ProfileId, RemoteHostSessions, terminal_catalog::TerminalCatalog};
use thiserror::Error;

use crate::{
    ports::{TerminalClient, app_db::AppDb},
    profile_terminal_tabs::get_profile_terminal_tabs::{
        self, GetProfileTerminalTabs, GetProfileTerminalTabsError,
    },
    profiles::list_profiles::{self, ListProfiles},
    projects::list_projects::{self, ListProjects},
    terminal::list_terminal_sessions::{self, ListTerminalSessions, ListTerminalSessionsError},
};

#[derive(Debug, Error)]
pub enum GetTerminalCatalogError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("inspecting terminal sessions")]
    Inspection(#[source] ListTerminalSessionsError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Reads the profile's terminal choices from persisted intent and current host observations.
/// These sources are sampled independently; opening a session still checks its current state.
#[cqrsy::query]
pub async fn execute(
    profile_id: ProfileId,
    local_machine: &MachineName,
    database: &sqlx::SqlitePool,
    db: &impl AppDb,
    terminal: Arc<dyn TerminalClient>,
    remote_hosts: &[RemoteHostSessions],
) -> Result<TerminalCatalog, GetTerminalCatalogError> {
    let mut connection = database
        .acquire()
        .await
        .context("connecting to terminal catalog")?;
    let profiles = list_profiles::execute(ListProfiles, &mut connection)
        .await
        .context("reading terminal catalog profiles")?;
    let tabs = get_profile_terminal_tabs::execute(
        GetProfileTerminalTabs { profile_id },
        &mut connection,
        local_machine,
    )
    .await
    .map_err(|error| match error {
        GetProfileTerminalTabsError::ProfileNotFound(id) => {
            GetTerminalCatalogError::ProfileNotFound(id)
        }
        GetProfileTerminalTabsError::Unexpected(error) => {
            GetTerminalCatalogError::Unexpected(error)
        }
    })?;
    drop(connection);
    let (projects, live) = tokio::join!(
        list_projects::execute(ListProjects, db),
        list_terminal_sessions::execute(ListTerminalSessions, terminal),
    );
    let projects = projects.context("reading terminal catalog projects")?;
    let live = live.map_err(GetTerminalCatalogError::Inspection)?;
    Ok(TerminalCatalog::from_sources(
        profile_id,
        profiles,
        &projects,
        &live,
        remote_hosts.to_vec(),
        tabs.tabs(),
    ))
}
