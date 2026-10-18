//! File browsing, previews, uploads, and browser preferences.

pub(crate) mod api;
mod audio_playback;
mod directory_pages;
pub(crate) mod files_route;
pub(crate) mod files_tour;
pub(crate) mod files_view;
pub(crate) mod files_view_state;
mod markdown_html;
pub(crate) mod open_file_preview;
pub(crate) mod read_file;
pub(crate) mod sort_order;
pub(crate) mod sort_order_storage;
mod source_document;
mod source_layout;
mod source_preferences;
mod syntax_tokens;
pub(crate) mod ui;
pub(crate) mod upload_file;

#[derive(Clone, Copy)]
pub(crate) struct FileUploadCompleted(pub(crate) leptos::prelude::Callback<()>);
