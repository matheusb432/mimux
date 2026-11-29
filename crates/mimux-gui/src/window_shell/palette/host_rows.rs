//! Explicit host inspection in the palette, kept out of the default session suggestions.

use std::collections::HashSet;

use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostSessions,
    agents::{RemoteHostAgents, RemoteHostAgentsObservation},
    terminal_catalog::TerminalCatalog,
};

use super::{
    super::{
        host_shelf::away_hosts, host_wake::HostWakeOffer, status_card::host_unavailable_status,
    },
    Highlighted, HostChip, PaletteContext, PaletteRow, PaletteSection, RowAction, RowIcon, RowKey,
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
        "Connection status, last reached, retry, and diagnostics",
        "Inspect hosts",
        RowAction::ShowHosts,
    ))
}

pub(super) fn host_rows(
    catalog: &TerminalCatalog,
    remote_agents: &[RemoteHostAgents],
    wake_offers: &[(RemoteHost, HostWakeOffer)],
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
            let wake = wake_offers
                .iter()
                .find(|(host, _)| *host == state.host)
                .map(|(_, offer)| offer);
            let detail = host_detail(state, agents, wake, expanded.contains(&state.host));
            let (verb, action) = match wake {
                Some(HostWakeOffer::Wake { .. }) => {
                    ("Wake", RowAction::WakeHost(state.host.clone()))
                }
                Some(HostWakeOffer::Waking(_)) => {
                    ("Waking…", RowAction::WakeHost(state.host.clone()))
                }
                Some(HostWakeOffer::Refused(_)) | None => ("Retry", RowAction::RetryHost),
            };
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
                verb: verb.to_owned(),
                dimmed: false,
                tab: None,
                action,
                project: None,
                killable: false,
                offer_hosts: Vec::new(),
            })
        })
        .collect()
}

/// The window's tabs on away hosts, which the tab row tucks away, for the Hosts page: those whose
/// host or session name holds `filter`, in tab order. Enter shows the tab with its card.
pub(super) fn away_tab_rows(
    catalog: &TerminalCatalog,
    context: &PaletteContext<'_>,
    filter: &str,
) -> Vec<PaletteRow> {
    let filter = filter.trim().to_lowercase();
    let away = away_hosts(Some(catalog));
    context
        .tabs
        .iter()
        .filter_map(|tab| {
            let host = tab.session.host()?;
            away.iter().find(|unavailable| unavailable.host() == host)?;
            let name = tab.session.name().to_string();
            if !host.as_ref().to_lowercase().contains(&filter)
                && !name.to_lowercase().contains(&filter)
            {
                return None;
            }
            let entry = catalog
                .sessions
                .iter()
                .find(|entry| &entry.session == tab.session);
            Some(PaletteRow {
                key: RowKey::Session(tab.session.clone()),
                section: PaletteSection::AwayTabs,
                icon: entry.map_or(RowIcon::Host, |entry| RowIcon::Project {
                    icon: entry.appearance.icon().clone(),
                    color: entry.appearance.color(),
                }),
                title: Highlighted::plain(name),
                program: tab.program.clone(),
                detail: Highlighted::plain(entry.map_or_else(
                    || "Reconnects when its host answers".to_owned(),
                    |entry| format!("{}, reconnects when {host} answers", entry.project_name),
                )),
                host: Some(HostChip::Remote {
                    host: Highlighted::plain(host.to_string()),
                    offline: true,
                    cycles: false,
                }),
                verb: "Show tab".to_owned(),
                dimmed: false,
                tab: Some(tab.id),
                action: RowAction::SwitchTab(tab.id),
                project: entry.map(|entry| entry.project.clone()),
                killable: false,
                offer_hosts: Vec::new(),
            })
        })
        .collect()
}

fn host_detail(
    state: &RemoteHostSessions,
    agents: Option<&RemoteHostAgents>,
    wake: Option<&HostWakeOffer>,
    expanded: bool,
) -> String {
    let status = match (&state.listing, state.unavailable()) {
        (_, Some(unavailable)) => {
            let elapsed = unavailable
                .since()
                .filter(|_| {
                    unavailable.cause() == mimux_models::RemoteHostUnavailableCause::AsleepOrOff
                        || unavailable.cause().is_announced()
                })
                .map(|since| elapsed_label(since.unix_millis()));
            host_unavailable_status(unavailable.cause(), elapsed.as_deref())
        }
        (RemoteHostListing::Running(_), None) => "Online".to_owned(),
        (RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. }, None) => {
            "Connecting".to_owned()
        }
    };
    // The server refreshes a running host's last answer without publishing it.
    let mut detail = if matches!(state.listing, RemoteHostListing::Running(_)) {
        status
    } else {
        let last_reached = state.connection.last_answered().map_or_else(
            || "Never reached".to_owned(),
            |time| format!("Last reached {} ago", elapsed_label(time.unix_millis())),
        );
        format!("{status} · {last_reached}")
    };
    if let Some(wake) = wake.and_then(HostWakeOffer::status) {
        detail.push_str(" · ");
        detail.push_str(wake);
    }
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

/// How long ago `unix_millis` was, in its largest whole unit.
fn elapsed_label(unix_millis: i64) -> String {
    let now_millis = crate::window_shell::agents::current_agent_time()
        .unix_micros()
        .div_euclid(1000);
    let seconds = now_millis.saturating_sub(unix_millis).max(0) / 1_000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}
