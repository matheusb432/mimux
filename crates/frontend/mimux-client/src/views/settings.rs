//! Application and terminal settings routes.

mod add_project_dialog;
mod application_settings_view;
mod profile_settings_view;
mod terminal_settings_view;

pub(crate) use application_settings_view::ApplicationSettingsView;
pub(crate) use profile_settings_view::{ProfileDetailView, ProfileOverview, ProfileSettingsView};
pub(crate) use terminal_settings_view::TerminalSettingsView;
