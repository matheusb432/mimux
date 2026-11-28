//! The workspace rail as the browser's state builds it.

use leptos::prelude::*;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_model::{
        away_hosts::AwayHosts,
        terminal_tabs::{TerminalRail, TerminalRailSources, terminal_rail},
    },
    terminal_state::{TerminalSessions, TerminalSessionsContext},
};
use crate::views::{
    profiles::api::query::use_get_active_profile,
    projects::{active_projects, api::query::use_list_projects},
};

/// The rail's shown tabs and away hosts' shelves, following the profile, projects, open tabs,
/// and hosts.
pub(crate) fn use_terminal_rail() -> Memo<TerminalRail> {
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let read = terminal_rail_reader();
    Memo::new(move |_| read(&available_terminal_sessions.away_hosts()))
}

/// Builds the rail from the profile, projects, open tabs, and hosts as they are, with `away` as
/// the away hosts; a reactive caller tracks what it reads.
pub(in crate::views::terminal) fn terminal_rail_reader()
-> impl Fn(&AwayHosts) -> TerminalRail + Copy {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let active_profile_resource = use_get_active_profile();
    let projects_resource = use_list_projects();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    move |away: &AwayHosts| {
        let active_profile = active_profile_resource.get().and_then(Result::ok).flatten();
        let projects = active_projects(
            projects_resource
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        // Sessions of a host that is not answering keep their place, shown as unavailable, or
        // tucked away while the host is away.
        let mut available_session_names = available_terminal_sessions.session_names_or_empty();
        available_session_names.extend(available_terminal_sessions.unavailable_sessions());
        let open = terminal_sessions.with(TerminalSessions::names);
        terminal_rail(&TerminalRailSources {
            profile_projects: active_profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs: profile_tabs.tabs().as_ref(),
            project_selections: Some(&profile_tabs.project_selections()),
            projects: &projects,
            available_terminal_sessions: &available_session_names,
            open: &open,
            gateway: &gateway.machine(),
            away,
        })
    }
}
