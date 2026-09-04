pub mod create_project;
pub mod create_project_terminal_sessions;
pub mod delete_project;
pub mod disable_project;
pub mod enable_project;
pub mod get_project;
pub mod list_projects;
pub mod set_project_appearance;
pub mod update_project;

use anyhow::Context as _;
use mimux_models::{ProjectFileIgnoreMode, ViewableFileExtension, ViewableFileExtensions};

pub(crate) fn encode_viewable_extensions(
    extensions: &ViewableFileExtensions,
) -> anyhow::Result<String> {
    let values = extensions
        .as_slice()
        .iter()
        .map(ViewableFileExtension::as_str)
        .collect::<Vec<_>>();
    serde_json::to_string(&values).context("encoding viewable file extensions")
}

pub(crate) fn decode_viewable_extensions(raw: &str) -> anyhow::Result<ViewableFileExtensions> {
    let values = serde_json::from_str::<Vec<String>>(raw)
        .context("decoding stored viewable file extensions")?;
    ViewableFileExtensions::try_new(values).context("validating stored viewable file extensions")
}

pub(crate) fn decode_file_ignore_mode(raw: &str) -> anyhow::Result<ProjectFileIgnoreMode> {
    ProjectFileIgnoreMode::try_from(raw).context("validating stored project file ignore mode")
}
