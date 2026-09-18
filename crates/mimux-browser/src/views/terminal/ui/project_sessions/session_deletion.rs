use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::SessionName;

use super::super::super::{
    api::delete_terminal_session::delete_terminal_session,
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::{ProfileTerminalTabsContext, persist_closed_terminals},
    terminal_model::terminal_tabs::{VisibleTerminalTab, replacement_after_deletion, visible_tabs},
    terminal_state::{TerminalSessions, TerminalSessionsContext},
};
use crate::{
    app::application_navigation::{TerminalNavigation, use_app_navigation},
    shared::{error::log_error, toast::toast_context::ToastContext},
    views::{
        profiles::api::query::use_get_active_profile,
        projects::{api::query::use_list_projects, enabled_projects},
    },
};

pub(super) fn use_delete_terminal_session(
    pending: RwSignal<bool>,
    disclosure: crate::shared::ui::disclosure::Disclosure,
) -> Callback<SessionName> {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let terminal = expect_context::<TerminalSessionsContext>();
    let profile = expect_context::<ProfileTerminalTabsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let navigation = use_app_navigation().terminal;
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_list_projects();
    let active_profile_resource = use_get_active_profile();
    Callback::new(move |name: SessionName| {
        if pending.get_untracked() {
            return;
        }
        pending.set(true);
        let grpc_client = grpc_client.clone();
        let profile_id = profile.active_profile_id_untracked();
        let generation = terminal
            .sessions
            .with_untracked(|sessions| sessions.find(&name).map(|session| session.generation));
        let active_profile = active_profile_resource
            .get_untracked()
            .and_then(Result::ok)
            .flatten();
        let projects = enabled_projects(
            projects_resource
                .get_untracked()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        let available_names = available
            .session_names_untracked()
            .and_then(Result::ok)
            .unwrap_or_default();
        let open = terminal.sessions.with_untracked(TerminalSessions::names);
        let visible = visible_tabs(
            active_profile.as_ref().map(mimux_models::Profile::projects),
            profile.tabs_untracked().as_ref(),
            Some(&profile.project_selections_untracked()),
            &projects,
            &available_names,
            &open,
        );
        spawn_local(async move {
            if let Err(cause) = delete_terminal_session(&grpc_client, &name).await {
                log_error("deleting terminal session failed", cause);
                toasts.error(t_string!(i18n, project_sessions.delete_failed).to_owned());
                pending.try_set(false);
                return;
            }
            let same_generation = terminal.sessions.with_untracked(|sessions| {
                sessions.find(&name).map(|session| session.generation) == generation
            });
            if profile.active_profile_id_untracked() == profile_id && same_generation {
                remove_deleted_terminal(terminal, navigation, &visible, &name);
            }
            if let Err(cause) =
                persist_closed_terminals(&grpc_client, profile_id, std::slice::from_ref(&name))
                    .await
            {
                log_error("saving deleted terminal tab failed", cause);
                toasts.error(t_string!(i18n, project_sessions.close_failed).to_owned());
            }
            available.refetch();
            pending.try_set(false);
            if disclosure
                .trigger_ref()
                .try_get_untracked()
                .flatten()
                .is_some()
            {
                disclosure.close();
            }
        });
    })
}

fn remove_deleted_terminal(
    terminal: TerminalSessionsContext,
    navigation: TerminalNavigation,
    visible: &[VisibleTerminalTab],
    name: &SessionName,
) {
    let active = terminal.active_terminal.get_untracked().as_ref() == Some(name);
    let replacement = active.then(|| {
        let open = terminal.sessions.with_untracked(TerminalSessions::names);
        replacement_after_deletion(visible, name, &open)
    });
    if let Some(replacement) = &replacement {
        // Select before persisting so the tab stream cannot choose another destination.
        terminal.active_terminal.set(replacement.clone());
    }
    terminal.sessions.update(|sessions| {
        sessions.close_sessions(std::slice::from_ref(name));
    });
    match replacement {
        Some(Some(name)) => navigation.terminal(name),
        Some(None) => navigation.picker(),
        None => {}
    }
}
