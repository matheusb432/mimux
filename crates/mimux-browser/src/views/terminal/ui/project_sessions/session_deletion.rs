use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_i18n::{delete_terminal_session_error_message, use_i18n};
use mimux_models::HostSession;

use super::{
    super::super::{
        api::delete_terminal_session::delete_terminal_session,
        available_terminal_sessions::AvailableTerminalSessionsContext,
        profile_terminal_tabs::ProfileTerminalTabsContext,
        terminal_model::terminal_tabs::{
            TerminalRailSources, VisibleTerminalTab, replacement_after_deletion, terminal_rail,
        },
        terminal_state::{SessionGeneration, TerminalSessions, TerminalSessionsContext},
    },
    session_tab_feedback::SessionTabFeedback,
};
use crate::{
    app::application_navigation::{TerminalNavigation, use_app_navigation},
    shared::{
        device_time::device_time, error::log_error, grpc::RequestError,
        toast::toast_context::ToastContext,
    },
    views::{
        profiles::api::query::use_get_active_profile,
        projects::{active_projects, api::query::use_list_projects},
    },
};

pub(super) fn use_delete_terminal_session(
    pending: RwSignal<bool>,
    feedback: RwSignal<Option<SessionTabFeedback>>,
) -> Callback<HostSession> {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let terminal = expect_context::<TerminalSessionsContext>();
    let profile = expect_context::<ProfileTerminalTabsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let navigation = use_app_navigation().terminal;
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_list_projects();
    let active_profile_resource = use_get_active_profile();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    Callback::new(move |name: HostSession| {
        if pending.get_untracked() {
            return;
        }
        pending.set(true);
        feedback.set(Some(SessionTabFeedback::Deleting(name.clone())));
        let grpc_client = grpc_client.clone();
        let profile_id = profile.active_profile_id_untracked();
        let generation = session_generation(terminal, &name);
        let active_profile = active_profile_resource
            .get_untracked()
            .and_then(Result::ok)
            .flatten();
        let projects = active_projects(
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
        let visible = terminal_rail(&TerminalRailSources {
            profile_projects: active_profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs: profile.tabs_untracked().as_ref(),
            project_selections: Some(&profile.project_selections_untracked()),
            projects: &projects,
            available_terminal_sessions: &available_names,
            open: &open,
            gateway: &gateway.machine_untracked(),
            away: &available.away_hosts_untracked(),
        })
        .tabs;
        spawn_local(async move {
            if let Err(cause) = delete_terminal_session(&grpc_client, &name).await {
                let locale = i18n.get_locale_untracked();
                let detail = match &cause {
                    RequestError::Api { detail } => Some(detail.as_ref()),
                    _ => None,
                };
                let message =
                    delete_terminal_session_error_message(locale, detail, device_time(locale));
                log_error("deleting terminal session failed", cause);
                toasts.error(message);
                pending.try_set(false);
                feedback.try_set(None);
                available.refetch();
                return;
            }
            let current_generation = session_generation(terminal, &name);
            let session_replaced = current_generation.is_some() && current_generation != generation;
            if profile.active_profile_id_untracked() == profile_id && !session_replaced {
                remove_deleted_terminal(terminal, navigation, &visible, &name);
                profile.remove_deleted_session(&name);
            }
            if session_replaced {
                available.refetch();
            } else {
                available.remove_deleted_session(&name);
            }
            feedback
                .try_set((!session_replaced).then(|| SessionTabFeedback::Deleted(name.clone())));
            pending.try_set(false);
        });
    })
}

fn session_generation(
    terminal: TerminalSessionsContext,
    name: &HostSession,
) -> Option<SessionGeneration> {
    terminal
        .sessions
        .with_untracked(|sessions| sessions.find(name).map(|session| session.generation))
}

fn remove_deleted_terminal(
    terminal: TerminalSessionsContext,
    navigation: TerminalNavigation,
    visible: &[VisibleTerminalTab],
    name: &HostSession,
) {
    let active = terminal.active_terminal.get_untracked().as_ref() == Some(name);
    let replacement = active.then(|| {
        let open = terminal.sessions.with_untracked(TerminalSessions::names);
        replacement_after_deletion(visible, name, &open)
    });
    if let Some(replacement) = &replacement {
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
