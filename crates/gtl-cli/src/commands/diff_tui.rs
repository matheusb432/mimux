use std::path::Path;

use gtl_models::diffs::DiffTextId;
use gtl_wire::{
    terminal_diff::{ReadTerminalDiff, TerminalChanges},
    v1,
    viewer::push::ViewerPushPreview,
};

use crate::cli::DiffTarget;

pub(crate) fn repository_request(root: &Path, target: &DiffTarget) -> ReadTerminalDiff {
    ReadTerminalDiff::Repository {
        working_directory: root.to_path_buf(),
        target: super::diff::wire_target(target),
        changes: TerminalChanges::Comparison,
    }
}

/// Every project with pending work, pinning the working directory's repository; a working
/// directory that cannot be resolved pins nothing.
pub(crate) fn pending_launch() -> gtl_tui::Launch {
    gtl_tui::Launch::Pending {
        pinned: super::canonical_working_directory().ok(),
    }
}

/// Uploads the diff text at `path` and requests it instead of a repository.
pub(crate) fn text_request(path: &Path) -> anyhow::Result<ReadTerminalDiff> {
    let input = super::text_diff::read(&crate::cli::PatchSource::File(path.to_path_buf()))?;
    let stored = crate::server_client::ServerClient::connect()?.store_diff_text(&input.text)?;
    stored_text_request(stored.text_id, input.label)
}

/// Resolves a remote diff and requests it instead of a repository.
pub(crate) fn remote_request(
    request: &v1::ResolveRemoteDiffRequest,
) -> anyhow::Result<ReadTerminalDiff> {
    let client = crate::server_client::ServerClient::connect()?;
    let stored = super::remote_diff::resolve(&client, request)?;
    stored_text_request(stored.text_id, stored.label)
}

fn stored_text_request(text_id: String, label: String) -> anyhow::Result<ReadTerminalDiff> {
    Ok(ReadTerminalDiff::Text {
        text_id: DiffTextId::try_new(text_id)?,
        label,
    })
}

pub(crate) fn run(
    launch: gtl_tui::Launch,
    scope: gtl_models::projects::scope::ProjectScopeFilter,
) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(gtl_tui::run(
            launch,
            scope,
            gtl_tui::Presentation {
                describe_failure,
                push_confirmation,
            },
        ))
}

fn describe_failure(error: &anyhow::Error) -> String {
    crate::failure::CommandFailure::from_error(error).text(None)
}

fn push_confirmation(preview: &ViewerPushPreview) -> gtl_tui::Confirmation {
    super::sync::pager_push_confirmation(preview).into_pager_confirmation()
}
