//! Explicit host inspection in the palette, kept out of the default session suggestions.

use std::collections::HashSet;

use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostSessions,
    agents::{RemoteHostAgents, RemoteHostAgentsObservation},
    terminal_catalog::TerminalCatalog,
};

use super::{
    Highlighted, PaletteRow, PaletteSection, RowAction, RowIcon, RowKey,
    session_rows::{command_row, command_title},
};

pub(super) fn hosts_row(
    catalog: &TerminalCatalog,
    query: &str,
    sessions: &[PaletteRow],
) -> Option<PaletteRow> {
    if catalog.remote_hosts.is_empty() {
        return None;
    }
    Some(command_row(
        RowKey::Hosts,
        RowIcon::Host,
        command_title("Hosts", query, sessions)?,
        "Connection status, last seen, retry, and diagnostics",
        "Inspect hosts",
        RowAction::ShowHosts,
    ))
}

pub(super) fn host_rows(
    catalog: &TerminalCatalog,
    remote_agents: &[RemoteHostAgents],
    query: &str,
    show_all: bool,
    expanded: &HashSet<RemoteHost>,
) -> Vec<PaletteRow> {
    let query = query.trim().to_lowercase();
    if query.is_empty() && !show_all {
        return Vec::new();
    }
    catalog
        .remote_hosts
        .iter()
        .filter_map(|state| {
            let name = state.host.to_string();
            let lowercase = name.to_lowercase();
            if !show_all && lowercase != query {
                return None;
            }
            let start = lowercase.find(&query)?;
            let start = lowercase[..start].chars().count();
            let agents = remote_agents
                .iter()
                .find(|agents| agents.host == state.host);
            let detail = host_detail(state, agents, expanded.contains(&state.host));
            Some(PaletteRow {
                key: RowKey::Host(state.host.clone()),
                section: PaletteSection::Hosts,
                icon: RowIcon::Host,
                title: Highlighted {
                    text: name,
                    positions: (start..start + query.chars().count()).collect(),
                },
                program: None,
                detail: Highlighted::plain(detail),
                host: None,
                verb: "Retry".to_owned(),
                dimmed: false,
                tab: None,
                action: RowAction::RetryHost,
                project: None,
                killable: false,
                offer_hosts: Vec::new(),
            })
        })
        .collect()
}

fn host_detail(
    state: &RemoteHostSessions,
    agents: Option<&RemoteHostAgents>,
    expanded: bool,
) -> String {
    let status = match state.listing {
        RemoteHostListing::Pending => "Connecting",
        RemoteHostListing::Running(_) => "Online",
        RemoteHostListing::Unreachable { .. } => "Offline",
    };
    // The server refreshes a running host's `last_seen` without publishing it.
    let mut detail = if matches!(state.listing, RemoteHostListing::Running(_)) {
        status.to_owned()
    } else {
        let last_seen = state.connection.last_seen().map_or_else(
            || "Last seen: never".to_owned(),
            |time| format!("Last seen: {}", last_seen_label(time.unix_millis())),
        );
        format!("{status} · {last_seen}")
    };
    if !expanded {
        return detail;
    }
    let diagnostic = match &state.listing {
        RemoteHostListing::Unreachable { reason, .. } => reason.as_str(),
        RemoteHostListing::Pending => "Waiting for the first connection attempt.",
        RemoteHostListing::Running(_) => "Host is responding.",
    };
    detail.push_str("\nSessions: ");
    detail.push_str(diagnostic);
    if let Some(agents) = agents {
        let diagnostic = match &agents.observation {
            RemoteHostAgentsObservation::Pending => "Waiting for the agent watcher.",
            RemoteHostAgentsObservation::Observed(_) => "Agent watcher is responding.",
            RemoteHostAgentsObservation::Unreachable(reason) => reason,
        };
        detail.push_str("\nAgents: ");
        detail.push_str(diagnostic);
    }
    detail
}

fn last_seen_label(unix_millis: i64) -> String {
    let now_millis = crate::window_shell::agents::current_agent_time()
        .unix_micros()
        .div_euclid(1000);
    let seconds = now_millis.saturating_sub(unix_millis).max(0) / 1_000;
    match seconds {
        0..60 => "just now".to_owned(),
        60..3_600 => format!("{}m ago", seconds / 60),
        3_600..86_400 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}
