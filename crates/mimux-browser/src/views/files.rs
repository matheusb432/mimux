//! File browsing, previews, uploads, and browser preferences.

pub(crate) mod api;
mod directory_pages;
pub(crate) mod files_route;
pub(crate) mod files_view;
pub(crate) mod files_view_state;
pub(crate) mod read_file;
pub(crate) mod sort_order;
pub(crate) mod sort_order_storage;
pub(crate) mod ui;
pub(crate) mod upload_file;

#[derive(Clone, Copy)]
pub(crate) struct FileUploadCompleted(pub(crate) leptos::prelude::Callback<()>);
