use mimux_models::{ProjectQuickReadPolicy, SessionName, find_project_session_owner};

use crate::{ports::app_db::AppDb, projects::project_store::ProjectReadStore};

#[derive(Debug)]
pub struct GetTerminalQuickReadPolicy {
    pub session_name: SessionName,
}

/// Reads the committed project catalog only when a terminal opens or that catalog changes.
/// Canonical names take precedence over another project's indexed session.
#[cqrsy::query]
pub async fn execute(
    query: GetTerminalQuickReadPolicy,
    db: &impl AppDb,
) -> anyhow::Result<ProjectQuickReadPolicy> {
    let projects = db.projects().list(db).await?;
    let project = find_project_session_owner(&projects, &query.session_name, |project| {
        project.mux_session_name()
    })
    .map(|(project, _)| project);
    Ok(
        project.map_or_else(ProjectQuickReadPolicy::default, |project| {
            ProjectQuickReadPolicy::new(
                project.quick_read_mode(),
                project.viewable_extensions().clone(),
            )
        }),
    )
}
