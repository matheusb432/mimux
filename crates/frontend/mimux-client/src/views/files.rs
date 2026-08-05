//! Read-only file browser and viewer.

mod api;
mod files_view;
mod files_view_state;
mod ui;

pub(crate) use files_view::FilesView;
pub(crate) use files_view_state::provide_files_state;
use files_view_state::{FileAccessScope, FilesViewState, active_file_access_scope};
