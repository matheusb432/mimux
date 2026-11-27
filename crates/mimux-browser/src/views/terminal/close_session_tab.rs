//! Closing one session's tab while its session keeps running.

use std::future::Future;

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_rejection_message, use_i18n};
use mimux_models::{HostSession, ProfileId};
use mimux_wire::terminal::TerminalRejection;

use super::{
    profile_terminal_tabs::{ProfileTerminalTabsContext, persist_closed_terminals},
    terminal_state::{SessionGeneration, TerminalSessions, TerminalSessionsContext},
};
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::{error::log_error, toast::toast_context::ToastContext},
};

/// Closes one session's tab on every client, keeping the session running. Closing the shown
/// session shows the project's next saved session, else a neighboring tab, else Home.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct CloseSessionTab {
    grpc_client: StoredValue<MimuxClient>,
    terminal: TerminalSessionsContext,
    profile_tabs: ProfileTerminalTabsContext,
    app_navigation: AppNavigation,
    toasts: ToastContext,
    locale: Signal<Locale>,
}

pub(in crate::views::terminal) fn use_close_session_tab() -> CloseSessionTab {
    let i18n = use_i18n();
    CloseSessionTab {
        grpc_client: StoredValue::new(expect_context()),
        terminal: expect_context(),
        profile_tabs: expect_context(),
        app_navigation: use_app_navigation(),
        toasts: expect_context(),
        locale: Signal::derive(move || i18n.get_locale()),
    }
}

impl CloseSessionTab {
    /// Captures the tab's ownership now, so a later reopen of the same name is left alone, and
    /// resolves to whether the tab closed.
    pub(in crate::views::terminal) fn close(
        self,
        name: HostSession,
    ) -> impl Future<Output = bool> + 'static {
        let (profile_id, generation) = self.terminal.sessions.with_untracked(|sessions| {
            sessions.find(&name).map_or_else(
                || (self.saved_tab_profile_id(&name), None),
                |session| (session.profile_id, Some(session.generation)),
            )
        });
        let request = CloseSessionTabRequest {
            grpc_client: self.grpc_client.get_value(),
            profile_id,
            generation,
            project_replacement: self
                .profile_tabs
                .replacement_after_close(&name, std::slice::from_ref(&name)),
            name,
            terminal_sessions: self.terminal.sessions,
            active_terminal: self.terminal.active_terminal,
            app_navigation: self.app_navigation,
            toasts: self.toasts,
            locale: self.locale.get_untracked(),
        };
        close_session_tab(request)
    }

    fn saved_tab_profile_id(self, name: &HostSession) -> Option<ProfileId> {
        self.profile_tabs
            .tabs_untracked()
            .filter(|tabs| tabs.project_id_for_session(name).is_some())
            .map(|tabs| tabs.profile_id())
    }
}

struct CloseSessionTabRequest {
    grpc_client: MimuxClient,
    profile_id: Option<ProfileId>,
    generation: Option<SessionGeneration>,
    name: HostSession,
    project_replacement: Option<HostSession>,
    terminal_sessions: RwSignal<TerminalSessions>,
    active_terminal: RwSignal<Option<HostSession>>,
    app_navigation: AppNavigation,
    toasts: ToastContext,
    locale: Locale,
}

async fn close_session_tab(request: CloseSessionTabRequest) -> bool {
    let persisted = persist_closed_terminals(
        &request.grpc_client,
        request.profile_id,
        std::slice::from_ref(&request.name),
    )
    .await;
    if let Err(error) = persisted {
        log_error("saving closed profile terminal tab failed", error);
        request.toasts.error(terminal_rejection_message(
            request.locale,
            &TerminalRejection::SessionInspectionFailed,
            crate::shared::device_time::device_time(request.locale),
        ));
        return false;
    }
    let ownership_changed = request.terminal_sessions.with_untracked(|sessions| {
        sessions.find(&request.name).is_some_and(|session| {
            session.profile_id != request.profile_id
                || Some(session.generation) != request.generation
        })
    });
    if ownership_changed {
        return false;
    }
    let next = request
        .terminal_sessions
        .try_update(|sessions| sessions.close_sessions(std::slice::from_ref(&request.name)))
        .flatten();
    if request.active_terminal.get_untracked().as_ref() != Some(&request.name) {
        return true;
    }
    match request.project_replacement.or(next) {
        Some(name) => request.app_navigation.terminal.terminal(name),
        None => request.app_navigation.terminal.picker(),
    }
    true
}
