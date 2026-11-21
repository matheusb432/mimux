//! Terminal request client boundaries.

pub(crate) mod check_terminal_session;
pub(super) mod create_project_terminal_sessions;
pub(super) mod delete_terminal_session;
pub(super) mod ensure_terminal_tool_session;
pub(super) mod list_terminal_folder;
pub(super) mod refresh_terminal_sessions;
pub(super) mod resolve_terminal_path;

pub(crate) fn use_session_project(
    name: leptos::prelude::Signal<Option<mimux_models::HostSession>>,
) -> leptos::prelude::Memo<Option<mimux_models::Project>> {
    use leptos::prelude::*;
    let projects = crate::views::projects::api::query::use_list_projects();
    Memo::new(move |_| {
        let name = name.get()?;
        let projects = projects.get()?.ok()?;
        super::terminal_model::project_sessions::project_for_session(&projects, &name).cloned()
    })
}
