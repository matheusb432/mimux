//! The quake list's rows in order, and the footer keys for the selected one.

use mimux_models::{RemoteHost, RemoteHostListing};

use super::{
    Machine, QuakeContext, QuakeRow, QuakeRowAction, QuakeRowIcon, QuakeRowKey, QuakeSection,
    SessionHostPick, context::SessionProject,
};
use crate::{quake::project_hosts::ProjectHosts, window_shell::palette::FooterHint};

/// Sessions the list numbers for its digit keys.
const SHORTCUTS_MAX: usize = 9;

/// A new shell in each of the profile's projects, then the quake's sessions by machine, then one
/// row for each away host's tucked tabs, then
/// running sessions outside every project that it does not show, then a new session on this
/// machine and each configured host that answers, then the session picker.
pub(super) fn rows(
    context: &QuakeContext<'_>,
    project_hosts: &ProjectHosts,
    session_host: Option<&SessionHostPick>,
) -> Vec<QuakeRow> {
    let mut rows = project_shell_rows(context, project_hosts);
    rows.extend(session_rows(context, session_host));
    rows.extend(away_host_rows(context));
    rows.extend(running_rows(context));
    rows.extend(new_session_rows(context));
    rows.push(QuakeRow {
        key: QuakeRowKey::Picker,
        section: QuakeSection::New,
        icon: QuakeRowIcon::Picker,
        title: "Attach a running session".to_owned(),
        detail: Some("Opens the session picker".to_owned()),
        machine: None,
        mark: None,
        current: false,
        shortcut: None,
        verb: "Open",
        action: QuakeRowAction::OpenPicker,
        tab: None,
        hosts_cycle: false,
    });
    rows
}

/// A new shell in each of the profile's projects, on the machine chosen for it.
fn project_shell_rows(context: &QuakeContext<'_>, project_hosts: &ProjectHosts) -> Vec<QuakeRow> {
    let reachable = context.reachable_hosts();
    context
        .profile_projects()
        .into_iter()
        .map(|project| {
            let host = project_hosts.host(&project.id, &reachable).cloned();
            QuakeRow {
                key: QuakeRowKey::ProjectShell(project.id.clone()),
                section: QuakeSection::ProjectShells,
                icon: QuakeRowIcon::Project {
                    icon: project.icon,
                    color: project.color,
                },
                title: format!("New shell in {}", project.name),
                detail: None,
                machine: Some(machine_named(host.clone())),
                mark: None,
                current: false,
                shortcut: None,
                verb: "Start",
                action: QuakeRowAction::StartProjectShell {
                    project: project.id,
                    host,
                },
                tab: None,
                hosts_cycle: !reachable.is_empty(),
            }
        })
        .collect()
}

/// The quake's sessions; a row whose host marker moved to another machine goes to its project
/// there, or starts a scratch session there outside every project.
fn session_rows(
    context: &QuakeContext<'_>,
    session_host: Option<&SessionHostPick>,
) -> Vec<QuakeRow> {
    let reachable = context.reachable_hosts();
    context
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let project = context.project(&tab.session);
            let title = tab.session.name().to_string();
            let own = tab.session.host();
            let picked = SessionHostPick::on(session_host, &tab.session)
                .filter(|pick| pick.host.as_ref() != own);
            let (verb, action) = picked.map_or_else(
                || {
                    (
                        if tab.selected { "Shown" } else { "Switch" },
                        QuakeRowAction::SelectTab(tab.id),
                    )
                },
                |pick| picked_host_action(context, project.as_ref(), pick.host.as_ref()),
            );
            QuakeRow {
                key: QuakeRowKey::Session(tab.session.clone()),
                section: QuakeSection::Sessions(context.machine(&tab.session)),
                icon: project.as_ref().map_or(QuakeRowIcon::Session, |project| {
                    QuakeRowIcon::Project {
                        icon: project.icon.clone(),
                        color: project.color,
                    }
                }),
                detail: if tab.stopped {
                    Some("Stopped".to_owned())
                } else {
                    match &project {
                        None => Some("Scratch session".to_owned()),
                        Some(project) if project.name.to_lowercase() == title.to_lowercase() => {
                            None
                        }
                        Some(project) => Some(project.name.clone()),
                    }
                },
                title,
                machine: picked.map(|pick| machine_named(pick.host.clone())),
                mark: tab.mark,
                current: tab.selected,
                shortcut: (index < SHORTCUTS_MAX).then_some(index + 1),
                verb,
                action,
                tab: Some(tab.id),
                hosts_cycle: own.is_some() || !reachable.is_empty(),
            }
        })
        .collect()
}

/// One row per away host in place of its tabs, which the tab row tucks away; Enter lists them.
fn away_host_rows<'a>(context: &'a QuakeContext<'_>) -> impl Iterator<Item = QuakeRow> + 'a {
    context.shelves.iter().map(|shelf| QuakeRow {
        key: QuakeRowKey::AwayHost(shelf.host.clone()),
        section: QuakeSection::Sessions(Machine::Remote {
            host: shelf.host.clone(),
            offline: true,
        }),
        icon: QuakeRowIcon::AwayHost,
        title: if shelf.tab_count == 1 {
            "1 tab put away".to_owned()
        } else {
            format!("{} tabs put away", shelf.tab_count)
        },
        detail: Some(format!(
            "Asleep or off. Back in place when {} answers.",
            shelf.host
        )),
        machine: None,
        mark: None,
        current: false,
        shortcut: None,
        verb: "List",
        action: QuakeRowAction::ShowHostTabs(shelf.host.clone()),
        tab: None,
        hosts_cycle: false,
    })
}

/// What Enter does on a session row whose host marker moved to `host`: shows the quake's tab of
/// the row's project there when it holds one, else opens the project's own session there, or for
/// a session outside every project starts a scratch session there.
fn picked_host_action(
    context: &QuakeContext<'_>,
    project: Option<&SessionProject>,
    host: Option<&RemoteHost>,
) -> (&'static str, QuakeRowAction) {
    let Some(project) = project else {
        return ("Start", QuakeRowAction::Start(host.cloned()));
    };
    let shown_there = context.tabs.iter().find(|tab| {
        tab.session.host() == host
            && context
                .project(&tab.session)
                .is_some_and(|tab_project| tab_project.id == project.id)
    });
    match shown_there {
        Some(tab) => ("Switch", QuakeRowAction::SelectTab(tab.id)),
        None => (
            "Open",
            QuakeRowAction::OpenProjectSession {
                project: project.id.clone(),
                host: host.cloned(),
            },
        ),
    }
}

/// The machine a picked host names, which answered when the list offered it.
fn machine_named(host: Option<RemoteHost>) -> Machine {
    host.map_or(Machine::Local, |host| Machine::Remote {
        host,
        offline: false,
    })
}

fn running_rows<'a>(context: &'a QuakeContext<'_>) -> impl Iterator<Item = QuakeRow> + 'a {
    context
        .sessions_outside_projects
        .iter()
        .filter(|session| !context.tabs.iter().any(|tab| &tab.session == *session))
        .map(|session| QuakeRow {
            key: QuakeRowKey::Session(session.clone()),
            section: QuakeSection::Running,
            icon: QuakeRowIcon::Running,
            title: session.name().to_string(),
            detail: Some("Running".to_owned()),
            machine: Some(context.machine(session)),
            mark: None,
            current: false,
            shortcut: None,
            verb: "Attach",
            action: QuakeRowAction::Attach(session.clone()),
            tab: None,
            hosts_cycle: false,
        })
}

/// A new session on this machine, then on each host whose latest listing answered.
fn new_session_rows(context: &QuakeContext<'_>) -> Vec<QuakeRow> {
    let hosts = context
        .catalog
        .map_or_default(|catalog| catalog.remote_hosts.as_slice());
    std::iter::once(None)
        .chain(
            hosts
                .iter()
                .filter(|state| matches!(state.listing, RemoteHostListing::Running(_)))
                .map(|state| Some(&state.host)),
        )
        .map(|host| QuakeRow {
            key: QuakeRowKey::New(host.cloned()),
            section: QuakeSection::New,
            icon: QuakeRowIcon::New,
            title: "New session".to_owned(),
            detail: Some(host.map_or_else(
                || "Starts in ~ on this machine".to_owned(),
                |host| format!("Starts in ~ on {host}"),
            )),
            machine: Some(host.map_or(Machine::Local, |host| Machine::Remote {
                host: host.clone(),
                offline: false,
            })),
            mark: None,
            current: false,
            shortcut: None,
            verb: "Start",
            action: QuakeRowAction::Start(host.cloned()),
            tab: None,
            hosts_cycle: false,
        })
        .collect()
}

/// The keys that apply to the selected row, or to the kill awaiting confirmation.
pub(super) fn footer(
    selected: Option<&QuakeRow>,
    pinned: bool,
    confirming_kill: bool,
) -> Vec<FooterHint> {
    let hint = |keys, label: &str| FooterHint {
        keys,
        label: label.to_owned(),
    };
    if confirming_kill {
        return vec![hint("Enter", "kill"), hint("Esc", "keep it")];
    }
    let mut hints = Vec::new();
    if let Some(row) = selected {
        hints.push(hint("Enter", &row.verb.to_lowercase()));
        if row.hosts_cycle {
            hints.push(hint("← →", "host"));
        }
        if row.tab.is_some() {
            hints.push(hint("Del", "close tab"));
            hints.push(hint("Ctrl+Del", "kill"));
        } else if matches!(row.action, QuakeRowAction::Attach(_)) {
            hints.push(hint("Ctrl+Del", "kill"));
        }
    }
    if !pinned {
        hints.push(hint("1–9", "switch"));
        hints.push(hint("Esc", "back"));
    }
    hints
}
