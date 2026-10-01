use anyhow::Context as _;
use mimux_models::{
    ProjectFileIgnoreMode, ProjectStatus, ViewableFileExtension, ViewableFileExtensions,
};

/// Decodes the `paused_at IS NOT NULL` flag; the timestamp itself carries no status.
pub(super) const fn decode_project_status(paused: bool) -> ProjectStatus {
    if paused {
        ProjectStatus::Paused
    } else {
        ProjectStatus::Active
    }
}

pub(super) fn encode_viewable_extensions(
    extensions: &ViewableFileExtensions,
) -> anyhow::Result<String> {
    let values = extensions
        .as_slice()
        .iter()
        .map(ViewableFileExtension::as_str)
        .collect::<Vec<_>>();
    serde_json::to_string(&values).context("encoding viewable file extensions")
}

pub(super) fn decode_viewable_extensions(raw: &str) -> anyhow::Result<ViewableFileExtensions> {
    let values = serde_json::from_str::<Vec<String>>(raw)
        .context("decoding stored viewable file extensions")?;
    ViewableFileExtensions::try_new(values).context("validating stored viewable file extensions")
}

pub(super) fn decode_file_ignore_mode(raw: &str) -> anyhow::Result<ProjectFileIgnoreMode> {
    ProjectFileIgnoreMode::try_from(raw).context("validating stored project file ignore mode")
}
