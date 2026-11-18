use gtl_wire::viewer::push::{CreateViewerPush, ViewerPushId};

use super::{
    PushError, PushPlan, ViewerPushGit, ViewerPushOperations, ViewerPushProject, plan::prepare,
};
use crate::{ports::UserSettingsReader, viewer::ViewerState};

#[cqrsy::command]
pub fn execute(
    request: &CreateViewerPush,
    operations: &ViewerPushOperations,
    viewer: &ViewerState,
    settings: &impl UserSettingsReader,
    git: &impl ViewerPushGit,
    projects: &impl ViewerPushProject,
) -> Result<ViewerPushId, PushError> {
    operations.insert(
        prepare(request, viewer, settings, git).and_then(|mut plan| {
            plan.project = projects
                .project_name(&plan.path)
                .map_err(PushError::ProjectLookup)?;
            plan.uncommitted_paths = git.count_uncommitted_paths(&plan.path)?;
            plan.no_confirmation = !confirmation_required(request, &plan, settings)?;
            Ok(plan)
        }),
    )
}

fn confirmation_required(
    request: &CreateViewerPush,
    plan: &PushPlan,
    settings: &impl UserSettingsReader,
) -> Result<bool, PushError> {
    let preferences = settings
        .load()
        .map_err(crate::viewer::source::ViewerSourceError::from)?;
    Ok(match request {
        CreateViewerPush::Terminal { .. } | CreateViewerPush::TerminalProject { .. } => {
            preferences.tui_push_confirmation_required()
        }
        CreateViewerPush::Project { .. } | CreateViewerPush::View { .. } => {
            preferences.viewer_push_confirmation_required()
                && !plan.project.as_ref().is_some_and(|project| {
                    preferences
                        .viewer_push_no_confirmation_projects()
                        .contains(project)
                })
        }
    })
}
