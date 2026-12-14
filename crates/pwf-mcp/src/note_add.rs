use pwf_client::{PwfClient, pb};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, project};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Project ID or name. Default: the project containing the working directory.
    project: Option<String>,
    title: String,
    /// Markdown body.
    content: Option<String>,
    tags: Option<Vec<String>>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    directory: Option<&std::path::Path>,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let project_id = project::require(client, parameters.project.as_deref(), directory).await?;
    let created = client
        .note()
        .add_note(pb::AddNoteRequest {
            project_id: project_id.to_string(),
            title: parameters.title,
            content: parameters.content.unwrap_or_default(),
            tags: parameters.tags.unwrap_or_default(),
            ..Default::default()
        })
        .await?;
    let project = client
        .project()
        .get_project(pb::GetProjectRequest {
            project: project_id.to_string(),
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    let path = pwf_client::project::expand_home(&project.tasks_path)
        .map(|tasks_path| tasks_path.join(format!("{}.md", created.id)));
    Ok(match path {
        Some(path) => format!("{} created: {}\n", created.id, path.display()),
        None => format!("{} created\n", created.id),
    })
}
