use std::collections::HashMap;

use pwf_models::{project::ProjectId, task::TaskGroupName};
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::group::ListedTaskGroup,
};

use super::{ReadTaskGroupingError, read_project_grouping};
use crate::{
    ports::{project_store::ProjectStore, task_groups::TaskGroupStore, task_vault::TaskVault},
    project::get_project::{self, GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum ListTaskGroupsError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("task read failed: {0}")]
    ReadStore(#[source] anyhow::Error),
}

/// Lists a project's groups in tree order with the open tasks directly in each.
#[cqrsy::query]
pub async fn execute(
    project_id: ProjectId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<Vec<ListedTaskGroup>, ListTaskGroupsError> {
    let project = get_project::execute(
        GetProject::new(project_id, ProjectStatusFilter::IncludingPaused),
        project_store,
    )
    .await?;
    let grouping = read_project_grouping(groups, &project.id).await?;
    let tree = grouping.groups();
    if tree.is_empty() {
        return Ok(Vec::new());
    }
    let mut open_members: HashMap<&TaskGroupName, usize> = HashMap::new();
    let summaries = store
        .list_task_summaries(&project)
        .map_err(|error| ListTaskGroupsError::ReadStore(anyhow::Error::new(error)))?;
    for summary in summaries
        .iter()
        .filter(|summary| !summary.status.is_closed())
    {
        if let Some(group) = grouping.group_of(&summary.id) {
            *open_members.entry(group).or_default() += 1;
        }
    }
    let mut listed = Vec::new();
    let mut pending: Vec<&TaskGroupName> = tree.children(None).collect();
    pending.reverse();
    while let Some(name) = pending.pop() {
        if let Some(path) = tree.path(name) {
            listed.push(ListedTaskGroup {
                path,
                open_member_count: open_members.get(name).copied().unwrap_or(0),
            });
        }
        let mut children: Vec<&TaskGroupName> = tree.children(Some(name)).collect();
        children.reverse();
        pending.extend(children);
    }
    Ok(listed)
}
