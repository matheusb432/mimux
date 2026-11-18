//! Terminal UI over `gtl-server`: managed projects, comparison overviews and diffs, and settings.

mod app;
mod backend;
#[cfg(feature = "benchmark-support")]
pub mod benchmark;
mod browser;
mod chrome;
mod clipboard;
mod code;
mod dialog;
mod document;
mod editor_process;
mod gutter;
mod help;
mod input;
mod keys;
mod layout;
mod motion;
mod overview;
mod pager;
mod paging;
mod projects;
mod push;
mod render;
mod runtime;
mod screen;
mod search;
mod selection;
mod settings;
mod status;
#[cfg(test)]
mod tests;
mod text_input;
mod theme;
mod views;
mod wrap;

pub use dialog::{Confirmation, ConfirmationDetail};
use gtl_models::projects::scope::ProjectScopeFilter;
use gtl_wire::{terminal_diff::ReadTerminalDiff, viewer::push::ViewerPushPreview};

/// Text the terminal UI shares with the CLI.
#[derive(Clone, Copy)]
pub struct Presentation {
    pub describe_failure: fn(&anyhow::Error) -> String,
    pub push_confirmation: fn(&ViewerPushPreview) -> Confirmation,
}

/// What the terminal UI opens its Overview with.
pub enum Launch {
    /// The requested comparison as the only section; failing to read it ends the session.
    Comparison(ReadTerminalDiff),
    /// A section per managed project with pending work, after the repository containing
    /// `pinned` when that directory is inside one.
    Pending { pinned: Option<std::path::PathBuf> },
}

/// Runs until the user quits, restoring the terminal on normal and error exits.
/// Projects and the pending Overview start with `scope`, which the user can toggle in each.
/// The caller must verify that stdin and stdout are interactive terminals first.
pub async fn run(
    launch: Launch,
    scope: ProjectScopeFilter,
    presentation: Presentation,
) -> anyhow::Result<()> {
    runtime::run(launch, scope, presentation).await
}
