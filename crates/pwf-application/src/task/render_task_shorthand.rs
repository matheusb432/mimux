use pwf_models::task::TaskBody;
use pwf_wire::task::{RenderTaskShorthand, RenderedTaskShorthand};

use super::{TaskBodyTitleError, render_creation_shorthand};
use crate::{
    ports::{
        project_store::ProjectStore,
        user_settings::{TaskBodyPresetReader, UserSettingsLoadError},
    },
    project::{get_active_project, get_project::GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum RenderTaskShorthandError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    InvalidTitle(#[from] TaskBodyTitleError),
    #[error(transparent)]
    TaskBodyPresets(#[from] UserSettingsLoadError),
}

/// Renders shorthand as task creation would for the same active project, without creating it.
#[cqrsy::query]
pub async fn execute(
    query: RenderTaskShorthand,
    project_store: &impl ProjectStore,
    preset_reader: &impl TaskBodyPresetReader,
) -> Result<RenderedTaskShorthand, RenderTaskShorthandError> {
    let project = get_active_project::execute(query.project_id.clone(), project_store).await?;
    let presets = preset_reader.load_task_body_presets()?;
    let (title, body) =
        render_creation_shorthand(query.shorthand(), presets.for_project(&project.id))?;
    Ok(RenderedTaskShorthand {
        title,
        body: TaskBody::new(body),
    })
}
