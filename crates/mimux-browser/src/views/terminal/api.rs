//! Terminal request client boundaries.

pub(crate) mod check_terminal_session;
pub(super) mod create_project_terminal_sessions;
pub(super) mod delete_terminal_session;
pub(super) mod refresh_terminal_sessions;

pub(crate) fn use_session_project(
    name: leptos::prelude::Signal<Option<mimux_models::HostSession>>,
) -> leptos::prelude::Memo<Option<mimux_models::Project>> {
    use leptos::prelude::*;
    let projects = crate::views::projects::api::query::use_list_projects();
    let available =
        expect_context::<super::available_terminal_sessions::AvailableTerminalSessionsContext>();
    Memo::new(move |_| {
        let name = name.get()?;
        let projects = projects.get()?.ok()?;
        let names = available.session_names_or_empty();
        super::terminal_model::project_sessions::project_for_session(&projects, &names, &name)
            .cloned()
    })
}
