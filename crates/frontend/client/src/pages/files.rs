//! Read-only file browser and viewer.

mod api;
mod files_navigation;
mod files_page_state;
mod files_view;
mod ui;

pub(crate) use files_navigation::FilesNavigation;
pub(crate) use files_page_state::provide_files_state;
use files_page_state::{FileAccessScope, FilesPageState, active_file_access_scope};
pub(crate) use files_view::FilesView;
