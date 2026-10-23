//! The Sessions page's rows: the catalog's sessions ranked against the search, each naming its
//! host and what Enter does.

use std::collections::HashMap;

use mimux_models::{
    HostSession, ProjectId, RemoteHost, RemoteHostListing,
    terminal_catalog::{
        TerminalCatalog, TerminalCatalogSession,
        search::{self, SessionMatch},
    },
};

use super::{
    Highlighted, HostChip, KillConfirmation, PageRows, PaletteContext, PaletteRow, PaletteSection,
    RowAction, RowIcon, RowKey, TabContext,
};

/// Existing sessions, then sessions Enter would start, each in search order.
pub(super) fn session_rows(
    catalog: &TerminalCatalog,
    context: &PaletteContext<'_>,
    query: &str,
    chosen_offer_hosts: &HashMap<ProjectId, RemoteHost>,
) -> PageRows {
    let sessions = &catalog.sessions;
    let matches = search::collapse_host_offers(sessions, search::rank(sessions, query), |entry| {
        chosen_offer_hosts.get(&entry.project) == entry.session.host()
    });
    let mut existing = Vec::new();
    let mut new = Vec::new();
    for (rank, matched) in matches.iter().enumerate() {
        let Some(entry) = sessions.get(matched.catalog_row) else {
            continue;
        };
        let row = session_row(entry, matched, catalog, context);
        match row.section {
            PaletteSection::StartNew => new.push((rank, row)),
            _ => existing.push((rank, row)),
        }
    }
    let ranks: Vec<usize> = existing.iter().chain(&new).map(|(rank, _)| *rank).collect();
    PageRows {
        rows: existing
            .into_iter()
            .chain(new)
            .map(|(_, row)| row)
            .collect(),
        closest: ranks.iter().position(|rank| *rank == 0),
    }
}

/// How a session row stands, from its tab, its multiplexer, and its host.
struct SessionState<'a> {
    tab: Option<&'a TabContext<'a>>,
    /// Enter opens the session as it is, without adding its project to the profile.
    in_profile: bool,
    /// The latest listing of the row's host failed, with its reason.
    offline: Option<&'a str>,
    /// Enter starts the session: it is not running on a host that answers.
    starts: bool,
}

fn session_row(
    entry: &TerminalCatalogSession,
    matched: &SessionMatch,
    catalog: &TerminalCatalog,
    context: &PaletteContext<'_>,
) -> PaletteRow {
    let session = &entry.session;
    let offline = session
        .host()
        .and_then(|host| offline_reason(catalog, host));
    let state = SessionState {
        tab: context.tabs.iter().find(|tab| tab.session == session),
        in_profile: entry.in_profile || !context.profile_bound,
        offline,
        starts: !entry.live && offline.is_none(),
    };
    let starts_new = state.tab.is_none() && (entry.host_offer || state.starts);
    let project_name = entry.project_name.as_ref();
    let (icon, title_prefix, detail) = if starts_new {
        let detail = match session.host() {
            Some(host) if entry.host_offer => format!("New session on {host} in "),
            _ => "New session in ".to_owned(),
        };
        (RowIcon::New, "New ", detail)
    } else {
        let (icon, detail) = match (state.tab, state.offline) {
            (Some(tab), _) if tab.stopped => (RowIcon::Tab, "Stopped tab · "),
            (Some(_), _) => (RowIcon::Tab, "Open tab · "),
            (None, Some(_)) => (RowIcon::Running, "Last seen running · "),
            (None, None) => (RowIcon::Running, "Running, not open · "),
        };
        (icon, "", detail.to_owned())
    };
    let detail_offset = detail.chars().count();
    let mut detail = Highlighted {
        text: format!("{detail}{project_name}"),
        positions: shift(&matched.project_positions, detail_offset),
    };
    if !state.in_profile {
        detail.text.push_str(", outside this profile");
    }
    let title_offset = title_prefix.chars().count();
    PaletteRow {
        key: RowKey::Session(session.clone()),
        section: if starts_new {
            PaletteSection::StartNew
        } else {
            PaletteSection::Sessions
        },
        icon,
        title: Highlighted {
            text: format!("{title_prefix}{}", session.name()),
            positions: shift(&matched.session_positions, title_offset),
        },
        program: state.tab.and_then(|tab| tab.program.clone()),
        detail,
        host: Some(match session.host() {
            None => HostChip::Local,
            Some(host) => HostChip::Remote {
                host: Highlighted {
                    text: host.to_string(),
                    positions: matched.host_positions.clone(),
                },
                offline: state.offline.is_some(),
                cycles: matched.offer_rows.len() > 1,
            },
        }),
        color: Some(entry.color),
        verb: verb(entry, &state),
        dimmed: !state.in_profile,
        action: action(entry, &state),
        project: Some(entry.project.clone()),
        tab: state.tab.map(|tab| tab.id),
        killable: state.in_profile && entry.live && !entry.host_offer,
        offer_hosts: offer_hosts(catalog, matched),
    }
}

/// Names what Enter does, which starts a session that a reachable host does not run.
fn verb(entry: &TerminalCatalogSession, state: &SessionState<'_>) -> String {
    if !state.in_profile {
        return "Add & open".to_owned();
    }
    if entry.host_offer && state.offline.is_some() {
        return "Offline".to_owned();
    }
    if state.starts {
        return match entry.session.host() {
            Some(host) => format!("Start on {host}"),
            None => "Start session".to_owned(),
        };
    }
    match state.tab {
        Some(tab) if tab.stopped => "Reattach",
        Some(_) => "Switch to tab",
        None => "Attach",
    }
    .to_owned()
}

fn action(entry: &TerminalCatalogSession, state: &SessionState<'_>) -> RowAction {
    let session = entry.session.clone();
    if !state.in_profile {
        return RowAction::OpenAvailable(session);
    }
    if let (true, Some(reason), Some(host)) =
        (entry.host_offer, state.offline, entry.session.host())
    {
        return RowAction::Unreachable {
            host: host.clone(),
            reason: reason.to_owned(),
        };
    }
    match state.tab {
        Some(tab) if !tab.stopped && !state.starts => RowAction::SwitchTab(tab.id),
        _ => RowAction::Open(session),
    }
}

fn offline_reason<'a>(catalog: &'a TerminalCatalog, host: &RemoteHost) -> Option<&'a str> {
    catalog
        .remote_hosts
        .iter()
        .find(|state| &state.host == host)
        .and_then(|state| match &state.listing {
            RemoteHostListing::Unreachable { reason, .. } => Some(reason.as_str()),
            RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
        })
}

/// The hosts an offer row can move between, in catalog order.
fn offer_hosts(catalog: &TerminalCatalog, matched: &SessionMatch) -> Vec<HostSession> {
    matched
        .offer_rows
        .iter()
        .filter_map(|row| Some(catalog.sessions.get(*row)?.session.clone()))
        .collect()
}

fn shift(positions: &[usize], offset: usize) -> Vec<usize> {
    positions.iter().map(|position| position + offset).collect()
}

/// The confirmation that replaces row `row`, naming the program it stops when the tab shows one.
pub(super) fn kill_confirmation(
    row: usize,
    session: &HostSession,
    program: Option<&str>,
) -> KillConfirmation {
    let place = session
        .host()
        .map_or_else(|| "this machine".to_owned(), ToString::to_string);
    let stops = program.map_or_else(
        || "Every pane in this tmux session stops.".to_owned(),
        |program| format!("{program} and every pane in this tmux session stop."),
    );
    KillConfirmation {
        row,
        title: format!("Kill {} on {place}?", session.name()),
        detail: format!("{stops} Unsaved work in them is lost."),
    }
}
