use std::path::Path;

use gtl_models::repository::worktree_status::{WorktreeStatus, WorktreeStatuses};
use gtl_wire::{proto::worktree_status::decode_statuses, v1};

use super::{StatusColorPalette, format_bracketed_status};
use crate::{
    commands::managed::{ManagedOptions, ManagedRun},
    failure::CommandFailure,
    server_client::ServerClient,
};

pub(crate) fn run_status_worktrees(
    directory: &Path,
    all: bool,
    options: &ManagedOptions,
) -> ManagedRun<WorktreeStatus> {
    let result = (|| {
        let response =
            ServerClient::connect()?.get_worktree_statuses(v1::GetWorktreeStatusesRequest {
                repository_path: directory.to_string_lossy().into_owned(),
                include_inactive: all,
            })?;
        let statuses = decode_statuses(response)?;
        let stdout = format_statuses(&statuses, options)?;
        Ok::<_, anyhow::Error>(ManagedRun {
            exit: crate::ExitCode::Ok,
            results: statuses.into_worktrees(),
            stdout,
            stderr: String::new(),
        })
    })();
    result.unwrap_or_else(|error| {
        ManagedRun::failed(&CommandFailure::from_error(&error), Some("status"))
    })
}

fn format_statuses(
    statuses: &WorktreeStatuses,
    options: &ManagedOptions,
) -> anyhow::Result<String> {
    if options.output.is_json() {
        return serde_json::to_string_pretty(statuses).map_err(Into::into);
    }
    let palette = options
        .output
        .color_enabled()
        .then(StatusColorPalette::from_embedded_toml)
        .transpose()?;
    let mut lines = vec![format!("Compared with local {}", statuses.comparison())];
    lines.extend(statuses.worktrees().iter().map(|status| {
        let (badge, width) = format_bracketed_status(&status.detail(), palette.as_ref());
        let gap = " ".repeat(
            super::STATUS_NAME_GAP_SPACES + super::STATUS_BADGE_WIDTH_CHARS.saturating_sub(width),
        );
        format!(
            "{badge}{gap}{} {}",
            status.path.project_name(),
            status.branch_label()
        )
    }));
    Ok(lines.join("\n"))
}
