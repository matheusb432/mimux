//! The tasks module's own checks, which `pwf doctor` reads through `SettingsService.Diagnose`.

use pwf_application::ports::{
    project_store::ProjectStore as _, task_conflict_copies::TaskConflictCopies as _,
    user_settings::UserSettingsReader as _,
};
use pwf_infra::obsidian::{DuplicateTaskFiles, ObsidianStore};
use pwf_models::project::Project;
use pwf_wire::{doctor::Check, project::ProjectStatusFilter};

use crate::AppState;

/// Lists at most this many conflict copies; the count covers the rest.
const CONFLICT_COPIES_LISTED_MAX: usize = 10;
/// Lists at most this many duplicated task IDs; the count covers the rest.
const DUPLICATE_TASK_IDS_LISTED_MAX: usize = 10;

/// Checks the user settings, reports the boxes the module replicates with, and lists conflict
/// copies and task IDs that several files hold in the registered task directories.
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
    match state
        .projects
        .list_projects(ProjectStatusFilter::IncludingPaused)
        .await
    {
        Ok(projects) => {
            let store = ObsidianStore::new(state.home.clone());
            checks.push(inspect_conflict_copies(&store, &projects));
            checks.push(inspect_duplicate_task_ids(&store, &projects));
        }
        Err(error) => checks.push(Check::fail(
            "task directories",
            error.to_string(),
            "Check the database; the registry lists the task directories to inspect.",
        )),
    }
    checks
}

fn inspect_conflict_copies(store: &ObsidianStore, projects: &[Project]) -> Check {
    let mut copies = Vec::new();
    for project in projects {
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

fn inspect_duplicate_task_ids(store: &ObsidianStore, projects: &[Project]) -> Check {
    // Unreadable directories are reported by task commands; this check only finds duplicates.
    let duplicates: Vec<DuplicateTaskFiles> = projects
        .iter()
        .filter_map(|project| store.list_duplicate_task_ids(project).ok())
        .flatten()
        .collect();
    if duplicates.is_empty() {
        return Check::pass(
            "duplicate task IDs",
            "No task ID is held by more than one file",
        );
    }
    let total = duplicates.len();
    let listed = duplicates
        .iter()
        .take(DUPLICATE_TASK_IDS_LISTED_MAX)
        .map(|duplicate| {
            let paths = duplicate
                .paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            format!("{} ({paths})", duplicate.id)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let more = total.saturating_sub(DUPLICATE_TASK_IDS_LISTED_MAX);
    Check::warning(
        "duplicate task IDs",
        if more == 0 {
            format!("{total} task IDs held by more than one file: {listed}")
        } else {
            format!("{total} task IDs held by more than one file: {listed}; and {more} more")
        },
        "Task reads leave these IDs out until one file holds each: keep the file that holds the task and delete the others or give them a free ID.",
    )
}
