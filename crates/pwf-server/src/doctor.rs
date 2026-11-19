//! The tasks module's own checks, which `pwf doctor` reads through `SettingsService.Diagnose`.

use pwf_application::ports::{
    project_store::ProjectStore as _, task_conflict_copies::TaskConflictCopies as _,
    user_settings::UserSettingsReader as _,
};
use pwf_infra::obsidian::ObsidianStore;
use pwf_wire::{doctor::Check, project::ProjectStatusFilter};

use crate::AppState;

/// Lists at most this many conflict copies; the count covers the rest.
const CONFLICT_COPIES_LISTED_MAX: usize = 10;

/// Checks the user settings, reports the boxes the module replicates with, and lists conflict
/// copies left in the registered task directories.
pub(crate) async fn inspect(state: &AppState) -> Vec<Check> {
    let mut checks = Vec::new();
    checks.push(match state.user_settings.load() {
        Ok(_) => Check::pass("settings", "User settings are valid"),
        Err(error) => Check::fail(
            "settings",
            error.to_string(),
            "Correct the setting named in the detail. Colors belong under [colors.task], [colors.project], and [colors.note].",
        ),
    });
    let fleet = state.fleet.borrow().clone();
    checks.push(Check::pass(
        "replication",
        if fleet.peers().is_empty() {
            format!("Box {} replicates with no peer", fleet.box_name())
        } else {
            let peers = fleet
                .peers()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Box {} replicates with {peers} through mimux",
                fleet.box_name()
            )
        },
    ));
    checks.push(inspect_conflict_copies(state).await);
    checks
}

async fn inspect_conflict_copies(state: &AppState) -> Check {
    let projects = match state
        .projects
        .list_projects(ProjectStatusFilter::IncludingPaused)
        .await
    {
        Ok(projects) => projects,
        Err(error) => {
            return Check::fail(
                "conflict copies",
                error.to_string(),
                "Check the database; the registry lists the task directories to inspect.",
            );
        }
    };
    let store = ObsidianStore::new(state.home.clone());
    let mut copies = Vec::new();
    for project in &projects {
        // Unreadable directories are reported by task commands; this check only finds copies.
        if let Ok(found) = store.list_task_conflict_copies(project) {
            copies.extend(
                found
                    .into_iter()
                    .map(|copy| copy.locator.as_path().display().to_string()),
            );
        }
    }
    if copies.is_empty() {
        return Check::pass("conflict copies", "No task conflict copies");
    }
    let total = copies.len();
    copies.truncate(CONFLICT_COPIES_LISTED_MAX);
    let more = total - copies.len();
    let listed = copies.join(", ");
    Check::warning(
        "conflict copies",
        if more == 0 {
            format!("{total} task conflict copies: {listed}")
        } else {
            format!("{total} task conflict copies: {listed}, and {more} more")
        },
        "Copies holding a different task are renumbered automatically; merge the edits of the others into their task file by hand, then delete the copy.",
    )
}
