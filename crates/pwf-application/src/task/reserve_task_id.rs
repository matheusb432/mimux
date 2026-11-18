use pwf_models::{project::Project, task::TaskId};

use crate::ports::{project_store::ProjectStore, task_vault::TaskVault};

/// Reserves the project's next task ID: one past both its allocation counter and every ID that
/// names an entry in its task directory, so that an ID another box created is never reused.
#[cqrsy::command]
pub async fn execute(
    project: &Project,
    tasks: &impl TaskVault,
    projects: &impl ProjectStore,
) -> Result<TaskId, anyhow::Error> {
    let named = tasks.highest_named_task_id(project)?;
    if let Some(id) = projects
        .reserve_task_id(&project.id, named.as_ref())
        .await?
    {
        return Ok(id);
    }
    let highest = tasks.highest_task_id(project)?;
    projects
        .advance_task_sequence(&project.id, highest.as_ref())
        .await?;
    projects
        .reserve_task_id(&project.id, named.as_ref())
        .await?
        .ok_or_else(|| anyhow::anyhow!("task sequence was not initialized for {}", project.id))
}
