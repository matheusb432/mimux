use mimux_models::{ProjectId, apps::items::AppProjectPaths};

use crate::{
    ports::app_db::AppDb,
    profiles::get_active_profile::{self, GetActiveProfile, GetActiveProfileError},
    projects::project_store::ProjectReadStore as _,
};

#[derive(Debug)]
pub struct GetAppProjectPaths;

/// The active projects' paths that apps' items are filed under, the shared active profile's
/// projects first in the order Home lists them.
#[cqrsy::query]
pub async fn execute(
    _: GetAppProjectPaths,
    db: &impl AppDb,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<AppProjectPaths> {
    let catalog = db.projects().list(db).await?;
    let home_order = home_project_order(connection).await?;
    Ok(AppProjectPaths::new(&catalog, &home_order))
}

/// The shared active profile's projects in the order Home lists them, which decides between
/// projects at equal paths; none without an active profile.
pub(crate) async fn home_project_order(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Vec<ProjectId>> {
    match get_active_profile::execute(GetActiveProfile, connection).await {
        Ok(profile) => Ok(profile
            .projects()
            .iter()
            .map(|project| project.id().clone())
            .collect()),
        Err(GetActiveProfileError::NoActiveProfile) => Ok(Vec::new()),
        Err(GetActiveProfileError::Unexpected(error)) => Err(error),
    }
}
