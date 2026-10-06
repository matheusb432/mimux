use mimux_models::{ProjectQuickReadPolicy, SessionName};

use crate::{ports::app_db::AppDb, projects::project_store::ProjectReadStore};

#[derive(Debug)]
pub struct GetTerminalQuickReadPolicy {
    pub session_name: SessionName,
}

/// Reads the committed project catalog only when a terminal opens or that catalog changes.
/// Canonical names take precedence over another project's numbered slot.
#[cqrsy::query]
pub async fn execute(
    query: GetTerminalQuickReadPolicy,
    db: &impl AppDb,
) -> anyhow::Result<ProjectQuickReadPolicy> {
    let projects = db.projects().list(db).await?;
    let project = projects
        .iter()
        .find(|project| project.mux_session_name().as_ref() == query.session_name.as_ref())
        .or_else(|| {
            projects
                .iter()
                .find(|project| project.mux_session_name().owns_session(&query.session_name))
        });
    Ok(
        project.map_or_else(ProjectQuickReadPolicy::default, |project| {
            ProjectQuickReadPolicy::new(
                project.quick_read_mode(),
                project.viewable_extensions().clone(),
            )
        }),
    )
}
