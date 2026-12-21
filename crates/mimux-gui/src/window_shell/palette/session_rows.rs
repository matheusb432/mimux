//! The Sessions page's rows: the catalog's sessions ranked against the search, each naming its
//! host and what Enter does, then the window's command rows. Listing only sessions without a tab,
//! an empty search selects the shown tab's project's first one.

use std::collections::HashMap;

use mimux_models::{
    HostSession, ProjectId, RemoteHost, RemoteHostListing,
    terminal_catalog::{
        TerminalCatalog, TerminalCatalogSession,
        search::{self, SessionMatch},
    },
};

use super::{
    AppearanceOffer, Highlighted, HostChip, KillConfirmation, PageRows, PaletteContext, PaletteRow,
    PaletteSection, RowAction, RowIcon, RowKey, SessionsScope, SettingsOffer, TabContext,
    UploadOffer,
};
use crate::window_shell::{
    host_wake::HostWakeOffer,
    tabs::{SETTINGS_SUMMARY, SETTINGS_TITLE},
};

/// The Appearance row's title, which a search for appearance finds.
const APPEARANCE_TITLE: &str = "Appearance";
/// What the Appearance panel the Appearance row shows edits.
const APPEARANCE_SUMMARY: &str = "Font, theme, shaders, and tab titles beside the terminal";

/// Existing sessions, then sessions Enter would start, each in search order; `scope` leaves out
/// sessions with a tab.
pub(super) fn session_rows(
    catalog: &TerminalCatalog,
    context: &PaletteContext<'_>,
    query: &str,
    chosen_offer_hosts: &HashMap<ProjectId, RemoteHost>,
    scope: SessionsScope,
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
        let tabbed = context.tabs.iter().any(|tab| tab.session == &entry.session);
        if tabbed && scope == SessionsScope::WithoutTab {
            continue;
        }
        if let Some(host) = entry.session.host()
            && offline_reason(catalog, host).is_some()
            && !tabbed
            && query.trim().to_lowercase() != host.as_ref().to_lowercase()
        {
            continue;
        }
        let row = session_row(entry, matched, catalog, context);
        match row.section {
            PaletteSection::StartNew => new.push((rank, row)),
            _ => existing.push((rank, row)),
        }
    }
    let ranked: Vec<(usize, PaletteRow)> = existing.into_iter().chain(new).collect();
    let next_session = match (scope, context.shown) {
        (SessionsScope::WithoutTab, Some(shown)) if query.trim().is_empty() => {
            next_session_index(catalog, shown, &ranked)
        }
        _ => None,
    };
    let closest = next_session.or_else(|| {
        ranked
            .iter()
            .enumerate()
            .min_by_key(|(_, (rank, _))| *rank)
            .map(|(index, _)| index)
    });
    PageRows {
        rows: ranked.into_iter().map(|(_, row)| row).collect(),
        closest,
    }
}

/// The index of the shown session's project's first row in catalog order, which lists a
/// project's sessions on each machine by their number, preferring a row on the shown session's
/// machine; `ranked` holds each row with its catalog order, as an empty search ranks it.
fn next_session_index(
    catalog: &TerminalCatalog,
    shown: &HostSession,
    ranked: &[(usize, PaletteRow)],
) -> Option<usize> {
    let project = &catalog
        .sessions
        .iter()
        .find(|entry| &entry.session == shown)?
        .project;
    ranked
        .iter()
        .enumerate()
        .filter(|(_, (_, row))| row.project.as_ref() == Some(project))
        .min_by_key(|(_, (rank, row))| {
            let elsewhere =
                !matches!(&row.key, RowKey::Session(session) if session.host() == shown.host());
            (elsewhere, *rank)
        })
        .map(|(index, _)| index)
}

/// The Upload files row's title.
const UPLOAD_TITLE: &str = "Upload files…";
const TASK_TITLE: &str = "Start an agent on a task…";
const TASK_SUMMARY: &str = "Pick a pwf task, and Claude Code or Codex starts on it";

/// The row that picks files to upload for the tab behind the palette.
pub(super) fn upload_row(offer: &UploadOffer, query: &str) -> Option<PaletteRow> {
    let (detail, verb, action) = match offer {
        UploadOffer::Unavailable => return None,
        UploadOffer::Available(detail) => (detail, "Choose files", RowAction::PickUploads),
        UploadOffer::Refused(reason) => (
            reason,
            "Unavailable",
            RowAction::UploadRefused(reason.clone()),
        ),
    };
    Some(PaletteRow {
        key: RowKey::Upload,
        section: PaletteSection::Commands,
        icon: RowIcon::Upload,
        title: command_title(UPLOAD_TITLE, query)?,
        program: None,
        detail: Highlighted::plain(detail.clone()),
        host: None,
        verb: verb.to_owned(),
        dimmed: matches!(offer, UploadOffer::Refused(_)),
        tab: None,
        action,
        project: None,
        killable: false,
        offer_hosts: Vec::new(),
    })
}

/// The row that opens the task picker, in a window that has it.
pub(super) fn task_row(offered: bool, query: &str) -> Option<PaletteRow> {
    if !offered {
        return None;
    }
    Some(command_row(
        RowKey::Task,
        RowIcon::Task,
        command_title(TASK_TITLE, query)?,
        TASK_SUMMARY,
        "Choose task",
        RowAction::OpenTaskPicker,
    ))
}

/// The row that opens the Settings tab.
pub(super) fn settings_row(offer: SettingsOffer, query: &str) -> Option<PaletteRow> {
    let verb = match offer {
        SettingsOffer::Unavailable => return None,
        SettingsOffer::Closed => "Open settings",
        SettingsOffer::Open => "Switch to tab",
    };
    Some(command_row(
        RowKey::Settings,
        RowIcon::Settings,
        command_title(SETTINGS_TITLE, query)?,
        SETTINGS_SUMMARY,
        verb,
        RowAction::OpenSettings,
    ))
}

/// The row that shows or hides the Appearance panel.
pub(super) fn appearance_row(offer: AppearanceOffer, query: &str) -> Option<PaletteRow> {
    let verb = match offer {
        AppearanceOffer::Closed => "Show appearance",
        AppearanceOffer::Open => "Hide appearance",
    };
    Some(command_row(
        RowKey::Appearance,
        RowIcon::Appearance,
        command_title(APPEARANCE_TITLE, query)?,
        APPEARANCE_SUMMARY,
        verb,
        RowAction::ToggleAppearance,
    ))
}

pub(super) fn command_row(
    key: RowKey,
    icon: RowIcon,
    title: Highlighted,
    detail: &str,
    verb: &str,
    action: RowAction,
) -> PaletteRow {
    PaletteRow {
        key,
        section: PaletteSection::Commands,
        icon,
        title,
        program: None,
        detail: Highlighted::plain(detail.to_owned()),
        host: None,
        verb: verb.to_owned(),
        dimmed: false,
        tab: None,
        action,
        project: None,
        killable: false,
        offer_hosts: Vec::new(),
    }
}

/// A command row's title while it shows: while the search is empty, and once the search appears in
/// the title, with the matched characters marked.
pub(super) fn command_title(title: &str, query: &str) -> Option<Highlighted> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(Highlighted::plain(title.to_owned()));
    }
    let lowercase = title.to_lowercase();
    let start_bytes = lowercase.find(&query)?;
    let start = lowercase[..start_bytes].chars().count();
    Some(Highlighted {
        text: title.to_owned(),
        positions: (start..start + query.chars().count()).collect(),
    })
}

/// How a session row stands, from its tab, its multiplexer, and its host.
struct SessionState<'a> {
    tab: Option<&'a TabContext<'a>>,
    /// Enter opens the session as it is, without adding its project to the profile.
    in_profile: bool,
    /// The latest listing of the row's host failed, with its reason.
    offline: Option<&'a str>,
    /// What the window offers for waking the row's host while it is offline.
    wake: Option<&'a HostWakeOffer>,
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
    let wake = session
        .host()
        .filter(|_| offline.is_some())
        .and_then(|host| {
            context
                .host_wake_offers
                .iter()
                .find(|(offered, _)| offered == host)
        })
        .map(|(_, offer)| offer);
    let state = SessionState {
        tab: context.tabs.iter().find(|tab| tab.session == session),
        in_profile: entry.in_profile || !context.profile_bound,
        offline,
        wake,
        starts: !entry.live && offline.is_none(),
    };
    let starts_new = state.tab.is_none() && (entry.host_offer || state.starts);
    let project_name = entry.project_name.as_ref();
    let (title_prefix, detail) = if starts_new {
        let detail = match session.host() {
            Some(host) if entry.host_offer => format!("New session on {host} in "),
            _ => "New session in ".to_owned(),
        };
        ("New ", detail)
    } else {
        let detail = match (state.tab, state.offline) {
            (Some(tab), _) if tab.stopped => "Stopped tab · ",
            (Some(_), _) => "Open tab · ",
            (None, Some(_)) => "Last seen running · ",
            (None, None) => "Running, not open · ",
        };
        ("", detail.to_owned())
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
        icon: RowIcon::Project {
            icon: entry.appearance.icon().clone(),
            color: entry.appearance.color(),
        },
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
    if let Some((verb, _)) = wake_row_action(entry, state) {
        return verb;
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
    if let Some((_, action)) = wake_row_action(entry, state) {
        return action;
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

/// What Enter does on a row that offers a new session on an offline host, which otherwise says
/// Offline, while the window offers to wake the host, and the row's verb for it: Wake, or saying
/// the wake runs.
fn wake_row_action(
    entry: &TerminalCatalogSession,
    state: &SessionState<'_>,
) -> Option<(String, RowAction)> {
    let host = entry
        .session
        .host()
        .filter(|_| entry.host_offer && state.offline.is_some())?;
    let verb = match state.wake? {
        HostWakeOffer::Wake { .. } => format!("Wake {host}"),
        HostWakeOffer::Waking(_) => "Waking…".to_owned(),
        HostWakeOffer::Refused(_) => return None,
    };
    Some((verb, RowAction::WakeHost(host.clone())))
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
