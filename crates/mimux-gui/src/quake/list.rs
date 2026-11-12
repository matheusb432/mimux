//! The quake window's session list, without a toolkit.
//!
//! The list leads with a new shell in each of the profile's projects, then holds the quake's
//! sessions grouped by machine, the running sessions outside every project that the quake does
//! not show, a new session on each machine that answers, and the session picker. It takes the
//! keyboard while it shows, and while the quake holds no session it stays open. Left and Right
//! move a project shell row between machines, which the quake keeps, and a session row's host
//! marker to another machine, which Enter then goes to, until the selection leaves the row.

use mimux_models::{
    HostSession, ProjectColor, ProjectIcon, ProjectId, RemoteHost, RemoteHostListing,
    agents::SessionMark,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use super::project_hosts::{ProjectHosts, cycle_host};
use crate::window_shell::{WindowShell, palette::FooterHint, tabs::NativeTabId};

/// Sessions the list numbers for its digit keys.
const SHORTCUTS_MAX: usize = 9;

/// The machine a session runs on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Machine {
    Local,
    Remote {
        host: RemoteHost,
        /// The host's latest listing failed.
        offline: bool,
    },
}

/// What the list reads from the window shell.
pub struct QuakeContext<'a> {
    /// The quake's session tabs in order.
    pub tabs: Vec<QuakeTab<'a>>,
    pub catalog: Option<&'a TerminalCatalog>,
    /// Running sessions outside every project on every machine, including those the quake shows.
    pub sessions_outside_projects: &'a [HostSession],
}

pub struct QuakeTab<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub mark: Option<SessionMark>,
    /// The window shows this session.
    pub selected: bool,
    pub stopped: bool,
}

impl<'a> QuakeContext<'a> {
    #[must_use]
    pub fn from_shell(shell: &'a WindowShell) -> Self {
        let tabs = shell
            .tabs()
            .sessions()
            .iter()
            .zip(shell.tab_row())
            .map(|(tab, entry)| QuakeTab {
                id: tab.id(),
                session: tab.session(),
                mark: entry.mark,
                selected: entry.selected,
                stopped: entry.stopped,
            })
            .collect();
        Self {
            tabs,
            catalog: shell.catalog(),
            sessions_outside_projects: shell.sessions_outside_projects(),
        }
    }

    fn machine(&self, session: &HostSession) -> Machine {
        match session.host() {
            None => Machine::Local,
            Some(host) => Machine::Remote {
                host: host.clone(),
                offline: self.offline(host),
            },
        }
    }

    /// Whether the host's latest listing failed.
    fn offline(&self, host: &RemoteHost) -> bool {
        self.catalog.is_some_and(|catalog| {
            catalog.remote_hosts.iter().any(|state| {
                &state.host == host
                    && matches!(state.listing, RemoteHostListing::Unreachable { .. })
            })
        })
    }

    /// The project that owns `session`, by the catalog.
    fn project(&self, session: &HostSession) -> Option<SessionProject> {
        self.catalog?
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(SessionProject::from_entry)
    }

    /// The quake's profile's projects in profile order, by the catalog.
    fn profile_projects(&self) -> Vec<SessionProject> {
        let mut projects: Vec<SessionProject> = Vec::new();
        let members = self
            .catalog
            .into_iter()
            .flat_map(|catalog| &catalog.sessions)
            .filter(|entry| entry.in_profile);
        for entry in members {
            if projects.iter().all(|project| project.id != entry.project) {
                projects.push(SessionProject::from_entry(entry));
            }
        }
        projects
    }

    /// The configured hosts whose latest listing answered, in configuration order.
    fn reachable_hosts(&self) -> Vec<&RemoteHost> {
        self.catalog
            .into_iter()
            .flat_map(|catalog| &catalog.remote_hosts)
            .filter(|state| matches!(state.listing, RemoteHostListing::Running(_)))
            .map(|state| &state.host)
            .collect()
    }
}

struct SessionProject {
    id: ProjectId,
    name: String,
    icon: ProjectIcon,
    color: ProjectColor,
}

impl SessionProject {
    fn from_entry(entry: &TerminalCatalogSession) -> Self {
        Self {
            id: entry.project.clone(),
            name: entry.project_name.to_string(),
            icon: entry.appearance.icon().clone(),
            color: entry.appearance.color(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeSection {
    /// A new shell in each of the profile's projects.
    ProjectShells,
    /// The quake's sessions on one machine.
    Sessions(Machine),
    /// Sessions outside every project running where the quake does not show them.
    Running,
    New,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeRowIcon {
    /// A session's project icon in the project's color.
    Project {
        icon: ProjectIcon,
        color: ProjectColor,
    },
    /// A session the catalog places in no project.
    Session,
    Running,
    New,
    Picker,
}

/// Identifies a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeRowKey {
    /// A new shell in this project.
    ProjectShell(ProjectId),
    Session(HostSession),
    New(Option<RemoteHost>),
    Picker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum QuakeRowAction {
    SelectTab(NativeTabId),
    Attach(HostSession),
    Start(Option<RemoteHost>),
    StartProjectShell {
        project: ProjectId,
        host: Option<RemoteHost>,
    },
    /// The project's own session on this machine or a host, in a new tab.
    OpenProjectSession {
        project: ProjectId,
        host: Option<RemoteHost>,
    },
    OpenPicker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeRow {
    pub key: QuakeRowKey,
    pub section: QuakeSection,
    pub icon: QuakeRowIcon,
    pub title: String,
    /// The line under the title, absent when it would only repeat the title or the host marker.
    pub detail: Option<String>,
    /// The machine named beside the title, absent when the row's section already names it.
    pub machine: Option<Machine>,
    pub mark: Option<SessionMark>,
    /// The window shows this session.
    pub current: bool,
    /// The digit that shows this session, from 1.
    pub shortcut: Option<usize>,
    /// What Enter does, such as `Switch`.
    pub verb: &'static str,
    action: QuakeRowAction,
    /// The quake's tab the row stands for, which Delete closes whatever Enter does.
    tab: Option<NativeTabId>,
    /// Another machine answers, so Left and Right move the row's host marker.
    hosts_cycle: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeListView {
    pub rows: Vec<QuakeRow>,
    pub selected: Option<usize>,
    /// The quake holds no session, so the list cannot close.
    pub pinned: bool,
    /// Asks to confirm killing the selected session.
    pub notice: Option<String>,
    pub footer: Vec<FooterHint>,
}

impl QuakeListView {
    #[must_use]
    pub fn selected_row(&self) -> Option<&QuakeRow> {
        self.rows.get(self.selected?)
    }
}

/// What the user does in the list; the toolkit maps the pointer and keys to these.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuakeListCommand {
    Toggle,
    Close,
    Up,
    Down,
    /// Selects the row at this index of [`QuakeListView::rows`].
    Select(usize),
    /// Runs the selected row's Enter action.
    Activate,
    /// Moves the selected project shell, or the selected session row's host marker, to the next
    /// machine that answers, or with `forward` false to the previous one.
    CycleHost {
        forward: bool,
    },
    /// The `new_tab` keybinding: a new session beside the shown tab's, in its project and on its
    /// machine, or the list while no tab shows.
    NewTab,
    /// Shows the quake's session at this index, from 0.
    Jump(usize),
    /// Closes the selected session in the quake; the session keeps running.
    CloseSession,
    /// Asks to confirm killing the selected session; Activate confirms and Close keeps it.
    Kill,
}

/// What the window shell does for a list command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeListEffect {
    SelectTab(NativeTabId),
    CloseTab(NativeTabId),
    /// Shows a running session in the quake.
    Attach(HostSession),
    /// Starts a scratch session on this machine, or on a host, right after `insert_after`'s tab,
    /// or else after its machine's last.
    Start {
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
    },
    /// Starts the project's next free numbered session on this machine, or on a host, right
    /// after `insert_after`'s tab, or else after its machine's last.
    StartProjectShell {
        project: ProjectId,
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
    },
    /// Shows the project's own session on this machine, or on a host, in a new tab after its
    /// machine's last: attached when it runs there, else started in the project's folder there.
    OpenProjectSession {
        project: ProjectId,
        host: Option<RemoteHost>,
    },
    OpenPicker,
    /// Ends a session on its machine.
    Kill(HostSession),
    /// The list opened, so the sessions it offers should be read again.
    RefreshSessions,
}

impl QuakeListEffect {
    /// Asks `shell` for what the effect names.
    pub fn apply(self, shell: &mut WindowShell) {
        match self {
            Self::SelectTab(id) => shell.select(id),
            Self::CloseTab(id) => shell.close_by_user(id),
            Self::Attach(session) => shell.open_session(session),
            Self::Start { host, insert_after } => shell.start_scratch(host, insert_after),
            Self::StartProjectShell {
                project,
                host,
                insert_after,
            } => shell.start_project_shell(project, host, insert_after),
            Self::OpenProjectSession { project, host } => {
                shell.open_project_session(project, host);
            }
            Self::OpenPicker => shell.request_picker(),
            Self::Kill(session) => shell.kill_session(session),
            Self::RefreshSessions => shell.refresh_sessions(),
        }
    }
}

#[derive(Debug, Default)]
pub struct QuakeList {
    open: bool,
    selected: Option<QuakeRowKey>,
    /// The session a kill waits on confirmation for.
    confirming_kill: Option<HostSession>,
    /// Outlives the list's closing, for as long as the quake runs.
    project_hosts: ProjectHosts,
    /// Lasts while the selection stays on its row.
    session_host: Option<SessionHostPick>,
}

/// The machine Left and Right moved a session row's host marker to, other than the session's
/// own.
#[derive(Debug)]
struct SessionHostPick {
    session: HostSession,
    /// `None` means this machine.
    host: Option<RemoteHost>,
}

impl SessionHostPick {
    /// The pick on `session`'s row, if its marker moved.
    fn on<'a>(pick: Option<&'a Self>, session: &HostSession) -> Option<&'a Self> {
        pick.filter(|pick| &pick.session == session)
    }
}

impl QuakeList {
    /// Whether the user opened the list; it also shows, without being open, while the quake
    /// holds no session.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// The list, absent while it is closed.
    #[must_use]
    pub fn view(&self, context: &QuakeContext<'_>) -> Option<QuakeListView> {
        let pinned = context.tabs.is_empty();
        (pinned || self.open).then(|| {
            let rows = self.rows(context);
            let selected = self.selected_index(&rows, context);
            QuakeListView {
                footer: footer(
                    selected.and_then(|index| rows.get(index)),
                    pinned,
                    self.confirming_kill.is_some(),
                ),
                selected,
                rows,
                pinned,
                notice: self
                    .confirming_kill
                    .as_ref()
                    .map(|session| format!("Kill {session}? Its programs stop on its machine.")),
            }
        })
    }

    pub fn command(
        &mut self,
        command: QuakeListCommand,
        context: &QuakeContext<'_>,
    ) -> Option<QuakeListEffect> {
        let pinned = context.tabs.is_empty();
        let confirming = self.confirming_kill.take();
        match command {
            QuakeListCommand::Close if confirming.is_some() => {}
            QuakeListCommand::Activate if confirming.is_some() => {
                self.select_session_beside(context);
                return confirming.map(QuakeListEffect::Kill);
            }
            QuakeListCommand::Kill => {
                self.confirming_kill = self.selected_session(context);
            }
            QuakeListCommand::Toggle if self.open && !pinned => self.close(),
            QuakeListCommand::Toggle => return self.open(context),
            QuakeListCommand::Close => self.close(),
            QuakeListCommand::Up => self.step(context, false),
            QuakeListCommand::Down => self.step(context, true),
            QuakeListCommand::Select(index) => {
                if let Some(row) = self.rows(context).get(index) {
                    self.select(row.key.clone());
                }
            }
            QuakeListCommand::Activate => return self.activate(context),
            QuakeListCommand::CycleHost { forward } => self.cycle_host(context, forward),
            QuakeListCommand::NewTab => return self.new_tab(context),
            QuakeListCommand::Jump(index) => {
                let tab = context.tabs.get(index)?;
                let id = tab.id;
                self.close();
                return Some(QuakeListEffect::SelectTab(id));
            }
            QuakeListCommand::CloseSession => {
                let rows = self.rows(context);
                let tab = self
                    .selected_index(&rows, context)
                    .and_then(|index| rows.get(index))?
                    .tab?;
                self.select_session_beside(context);
                return Some(QuakeListEffect::CloseTab(tab));
            }
        }
        None
    }

    /// Opens on the shown session, asking for current sessions when it was closed.
    fn open(&mut self, context: &QuakeContext<'_>) -> Option<QuakeListEffect> {
        if self.open {
            return None;
        }
        self.selected = context
            .tabs
            .iter()
            .find(|tab| tab.selected)
            .map(|tab| QuakeRowKey::Session(tab.session.clone()));
        self.session_host = None;
        self.open = true;
        Some(QuakeListEffect::RefreshSessions)
    }

    /// Selects the row `key` names; a session row's moved host marker returns once the
    /// selection leaves it.
    fn select(&mut self, key: QuakeRowKey) {
        if self.session_host.as_ref().is_some_and(
            |pick| !matches!(&key, QuakeRowKey::Session(session) if *session == pick.session),
        ) {
            self.session_host = None;
        }
        self.selected = Some(key);
    }

    /// Moves the selection off the selected session's row, which a close or a kill takes from
    /// its place, to the session after it, else the one before it, among the quake's sessions or
    /// among those outside it as the row is, so the next key acts on a session beside it. The
    /// selection stays when no such session is listed.
    fn select_session_beside(&mut self, context: &QuakeContext<'_>) {
        let rows = self.rows(context);
        let Some(index) = self.selected_index(&rows, context) else {
            return;
        };
        let in_quake = rows[index].tab.is_some();
        let beside = [index.checked_add(1), index.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter_map(|index| rows.get(index))
            .find(|row| {
                matches!(row.key, QuakeRowKey::Session(_)) && row.tab.is_some() == in_quake
            });
        if let Some(row) = beside {
            self.select(row.key.clone());
        }
    }

    fn rows(&self, context: &QuakeContext<'_>) -> Vec<QuakeRow> {
        rows(context, &self.project_hosts, self.session_host.as_ref())
    }

    /// The selected row's session, when it names one the quake shows or could attach, whichever
    /// machine its host marker moved to.
    fn selected_session(&self, context: &QuakeContext<'_>) -> Option<HostSession> {
        let rows = self.rows(context);
        let row = self
            .selected_index(&rows, context)
            .and_then(|index| rows.get(index))?;
        match &row.key {
            QuakeRowKey::Session(session) => Some(session.clone()),
            QuakeRowKey::ProjectShell(_) | QuakeRowKey::New(_) | QuakeRowKey::Picker => None,
        }
    }

    /// Closes the list, which keeps each project's host and lets every session row's go.
    fn close(&mut self) {
        self.open = false;
        self.selected = None;
        self.confirming_kill = None;
        self.session_host = None;
    }

    fn cycle_host(&mut self, context: &QuakeContext<'_>, forward: bool) {
        let rows = self.rows(context);
        let Some(row) = self
            .selected_index(&rows, context)
            .and_then(|index| rows.get(index))
            .filter(|row| row.hosts_cycle)
        else {
            return;
        };
        let reachable = context.reachable_hosts();
        match &row.key {
            QuakeRowKey::ProjectShell(project) => {
                self.project_hosts.cycle(project, &reachable, forward);
            }
            QuakeRowKey::Session(session) => {
                let own = session.host();
                let current = SessionHostPick::on(self.session_host.as_ref(), session)
                    .map_or(own, |pick| pick.host.as_ref());
                let next = cycle_host(current, &reachable, forward);
                self.session_host = (next != own).then(|| SessionHostPick {
                    session: session.clone(),
                    host: next.cloned(),
                });
            }
            QuakeRowKey::New(_) | QuakeRowKey::Picker => return,
        }
        self.selected = Some(row.key.clone());
    }

    /// Starts a session right after the shown one, in its project or as a scratch session, on
    /// its machine; opens the list while no tab shows.
    fn new_tab(&mut self, context: &QuakeContext<'_>) -> Option<QuakeListEffect> {
        let Some(shown) = context.tabs.iter().find(|tab| tab.selected) else {
            return self.open(context);
        };
        self.close();
        let host = shown.session.host().cloned();
        let insert_after = Some(shown.session.clone());
        Some(match context.project(shown.session) {
            Some(project) => QuakeListEffect::StartProjectShell {
                project: project.id,
                host,
                insert_after,
            },
            None => QuakeListEffect::Start { host, insert_after },
        })
    }

    /// The remembered row's index, else the first row's.
    fn selected_index(&self, rows: &[QuakeRow], context: &QuakeContext<'_>) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        let shown = context
            .tabs
            .iter()
            .find(|tab| tab.selected)
            .map(|tab| QuakeRowKey::Session(tab.session.clone()));
        self.selected
            .as_ref()
            .or(shown.as_ref())
            .and_then(|key| rows.iter().position(|row| &row.key == key))
            .or(Some(0))
    }

    fn step(&mut self, context: &QuakeContext<'_>, forward: bool) {
        let rows = self.rows(context);
        let Some(current) = self.selected_index(&rows, context) else {
            return;
        };
        let index = if forward {
            (current + 1).min(rows.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.select(rows[index].key.clone());
    }

    fn activate(&mut self, context: &QuakeContext<'_>) -> Option<QuakeListEffect> {
        let rows = self.rows(context);
        let row = self
            .selected_index(&rows, context)
            .and_then(|index| rows.get(index))?;
        let effect = match &row.action {
            QuakeRowAction::SelectTab(id) => QuakeListEffect::SelectTab(*id),
            QuakeRowAction::Attach(session) => QuakeListEffect::Attach(session.clone()),
            QuakeRowAction::Start(host) => QuakeListEffect::Start {
                host: host.clone(),
                insert_after: None,
            },
            QuakeRowAction::StartProjectShell { project, host } => {
                QuakeListEffect::StartProjectShell {
                    project: project.clone(),
                    host: host.clone(),
                    insert_after: None,
                }
            }
            QuakeRowAction::OpenProjectSession { project, host } => {
                QuakeListEffect::OpenProjectSession {
                    project: project.clone(),
                    host: host.clone(),
                }
            }
            QuakeRowAction::OpenPicker => QuakeListEffect::OpenPicker,
        };
        self.close();
        Some(effect)
    }
}

/// A new shell in each of the profile's projects, then the quake's sessions by machine, then
/// running sessions outside every project that it does not show, then a new session on this
/// machine and each configured host that answers, then the session picker.
fn rows(
    context: &QuakeContext<'_>,
    project_hosts: &ProjectHosts,
    session_host: Option<&SessionHostPick>,
) -> Vec<QuakeRow> {
    let mut rows = project_shell_rows(context, project_hosts);
    rows.extend(session_rows(context, session_host));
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
            let project = context.project(tab.session);
            let title = tab.session.name().to_string();
            let own = tab.session.host();
            let picked = SessionHostPick::on(session_host, tab.session)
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
                section: QuakeSection::Sessions(context.machine(tab.session)),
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
                .project(tab.session)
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
        .filter(|session| !context.tabs.iter().any(|tab| tab.session == *session))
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
        .map(|catalog| catalog.remote_hosts.as_slice())
        .unwrap_or_default();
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
fn footer(selected: Option<&QuakeRow>, pinned: bool, confirming_kill: bool) -> Vec<FooterHint> {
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

#[cfg(test)]
mod tests {
    use mimux_models::{
        Profile, ProfileFileFilter, ProfileId, ProfileName, Project, ProjectMuxSessionName,
        ProjectName, ProjectPath, ProjectStatus, RemoteHostSessions,
        profiles::appearance::ProfileAppearance,
    };

    use super::*;
    use crate::test_fixtures::{host, local, project_id, remote, session_name};

    /// `Work` holds the project `atlas`; this machine runs `atlas`, `quake`, and `quake-1`;
    /// `laptop` runs `quake` and `rig` does not answer.
    fn catalog() -> TerminalCatalog {
        let project = Project::new(
            project_id("ATL"),
            ProjectName::try_new("Atlas".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("atlas".to_owned()).unwrap(),
            ProjectPath::try_new("/work/atlas".into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        );
        let profile = Profile::try_new(
            ProfileId::try_new(1).unwrap(),
            ProfileName::try_new("Work".to_owned()).unwrap(),
            [project.id().clone()],
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
        )
        .unwrap();
        TerminalCatalog::from_sources(
            ProfileId::try_new(1).unwrap(),
            vec![profile],
            &[project],
            &[
                session_name("atlas"),
                session_name("quake"),
                session_name("quake-1"),
            ],
            vec![
                RemoteHostSessions {
                    connection: mimux_models::RemoteHostConnection::default(),
                    host: host("laptop"),
                    listing: RemoteHostListing::Running(vec![session_name("quake")]),
                },
                RemoteHostSessions {
                    connection: mimux_models::RemoteHostConnection::default(),
                    host: host("rig"),
                    listing: RemoteHostListing::Unreachable {
                        reason: "connection refused".to_owned(),
                        last_known_sessions: Vec::new(),
                    },
                },
            ],
            &[],
        )
    }

    struct Fixture {
        catalog: TerminalCatalog,
        sessions: Vec<HostSession>,
        selected: usize,
        scratch: Vec<HostSession>,
        list: QuakeList,
    }

    impl Fixture {
        /// The quake shows `quake` here, `atlas` here, and `quake` on `laptop`.
        fn new() -> Self {
            Self {
                catalog: catalog(),
                sessions: vec![local("quake"), local("atlas"), remote("laptop", "quake")],
                selected: 0,
                scratch: vec![local("quake"), local("quake-1"), remote("laptop", "quake")],
                list: QuakeList::default(),
            }
        }

        fn command(&mut self, command: QuakeListCommand) -> Option<QuakeListEffect> {
            let Self {
                catalog,
                sessions,
                selected,
                scratch,
                list,
            } = self;
            list.command(command, &context(catalog, sessions, *selected, scratch))
        }

        fn view(&self) -> Option<QuakeListView> {
            self.list.view(&context(
                &self.catalog,
                &self.sessions,
                self.selected,
                &self.scratch,
            ))
        }

        /// Each row as `title (machine) -> verb`, naming the machine only where the row does.
        fn rows(&self) -> Vec<String> {
            self.view()
                .unwrap()
                .rows
                .iter()
                .map(|row| {
                    let machine = machine_label(row.machine.as_ref());
                    format!("{}{machine} -> {}", row.title, row.verb)
                })
                .collect()
        }
    }

    /// The quake shows `sessions` as tabs numbered from 1, `selected` among them.
    fn context<'a>(
        catalog: &'a TerminalCatalog,
        sessions: &'a [HostSession],
        selected: usize,
        scratch: &'a [HostSession],
    ) -> QuakeContext<'a> {
        QuakeContext {
            tabs: sessions
                .iter()
                .enumerate()
                .map(|(index, session)| QuakeTab {
                    id: NativeTabId::for_tests(index as u64 + 1),
                    session,
                    mark: None,
                    selected: index == selected,
                    stopped: false,
                })
                .collect(),
            catalog: Some(catalog),
            sessions_outside_projects: scratch,
        }
    }

    impl QuakeRow {
        /// The footer's keys while this row is selected.
        fn footer_keys(&self, fixture: &Fixture) -> Vec<String> {
            let view = fixture.view().unwrap();
            assert_eq!(view.selected_row(), Some(self));
            view.footer
                .into_iter()
                .map(|hint| hint.keys.to_owned())
                .collect()
        }
    }

    fn machine_label(machine: Option<&Machine>) -> String {
        match machine {
            Some(Machine::Local) => " (here)".to_owned(),
            Some(Machine::Remote {
                host,
                offline: true,
            }) => format!(" ({host}, offline)"),
            Some(Machine::Remote {
                host,
                offline: false,
            }) => format!(" ({host})"),
            None => String::new(),
        }
    }

    #[test]
    fn the_list_leads_with_project_shells_then_groups_sessions_by_machine_and_offers_the_rest() {
        let mut fixture = Fixture::new();
        assert_eq!(fixture.view(), None);
        assert_eq!(
            fixture.command(QuakeListCommand::Toggle),
            Some(QuakeListEffect::RefreshSessions),
            "an opening list asks for current sessions"
        );
        assert_eq!(
            fixture.rows(),
            [
                "New shell in Atlas (here) -> Start",
                "quake -> Shown",
                "atlas -> Switch",
                "quake -> Switch",
                "quake-1 (here) -> Attach",
                "New session (here) -> Start",
                "New session (laptop) -> Start",
                "Attach a running session -> Open",
            ]
        );
        let list = fixture.view().unwrap();
        assert_eq!(
            list.selected,
            Some(1),
            "the list opens on the shown session"
        );
        assert_eq!(list.rows[2].shortcut, Some(2));
        let sections: Vec<_> = list.rows[..4].iter().map(|row| &row.section).collect();
        assert_eq!(
            sections,
            [
                &QuakeSection::ProjectShells,
                &QuakeSection::Sessions(Machine::Local),
                &QuakeSection::Sessions(Machine::Local),
                &QuakeSection::Sessions(Machine::Remote {
                    host: host("laptop"),
                    offline: false
                }),
            ],
            "the quake's sessions name their machine in their section's header"
        );
        assert_eq!(list.rows[2].detail, None, "Atlas would repeat atlas");
        assert_eq!(list.rows[1].detail.as_deref(), Some("Scratch session"));
    }

    #[test]
    fn project_shells_start_on_a_host_that_left_and_right_choose_and_the_quake_keeps() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Toggle);
        fixture.command(QuakeListCommand::Select(0));
        let shell = |fixture: &Fixture| fixture.view().unwrap().rows[0].clone();
        assert_eq!(shell(&fixture).machine, Some(Machine::Local));
        assert_eq!(
            shell(&fixture).detail,
            None,
            "its host marker names its machine"
        );
        let laptop = Some(Machine::Remote {
            host: host("laptop"),
            offline: false,
        });
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(
            shell(&fixture).machine,
            laptop,
            "rig does not answer, so laptop follows this machine"
        );
        let footer = fixture.view().unwrap().footer;
        assert!(footer.iter().any(|hint| hint.keys == "← →"), "{footer:?}");
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(shell(&fixture).machine, Some(Machine::Local), "it wraps");
        fixture.command(QuakeListCommand::CycleHost { forward: false });
        assert_eq!(shell(&fixture).machine, laptop);
        assert_eq!(
            fixture.view().unwrap().selected,
            Some(0),
            "the shell stays selected"
        );
        let atlas = project_id("ATL");
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::StartProjectShell {
                project: atlas,
                host: Some(host("laptop")),
                insert_after: None,
            }),
            "a shell row's session joins its machine's last"
        );
        assert_eq!(fixture.view(), None);
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(shell(&fixture).machine, laptop, "closing keeps the host");

        fixture.command(QuakeListCommand::Select(1));
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(
            shell(&fixture).machine,
            laptop,
            "a session row's host marker leaves the shell's host"
        );
    }

    /// The selected row after selecting the row titled `title` under `section`.
    fn select_row(fixture: &mut Fixture, title: &str, section: &QuakeSection) -> QuakeRow {
        let index = fixture
            .view()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.title == title && &row.section == section)
            .unwrap();
        fixture.command(QuakeListCommand::Select(index));
        fixture.view().unwrap().selected_row().unwrap().clone()
    }

    fn selected_row(fixture: &Fixture) -> QuakeRow {
        fixture.view().unwrap().selected_row().unwrap().clone()
    }

    #[test]
    fn a_session_rows_host_marker_moves_until_the_selection_leaves_it() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Toggle);
        let here = QuakeSection::Sessions(Machine::Local);
        let row = select_row(&mut fixture, "atlas", &here);
        assert_eq!(row.machine, None, "its section names its machine");
        assert!(
            row.footer_keys(&fixture).contains(&"← →".to_owned()),
            "laptop answers, so the row can move"
        );

        fixture.command(QuakeListCommand::CycleHost { forward: true });
        let laptop = Some(Machine::Remote {
            host: host("laptop"),
            offline: false,
        });
        let moved = selected_row(&fixture);
        assert_eq!(
            moved.machine, laptop,
            "rig does not answer, so laptop follows"
        );
        assert_eq!(moved.verb, "Open");
        assert_eq!(moved.title, "atlas");
        let footer = moved.footer_keys(&fixture);
        assert!(
            ["Enter", "← →", "Del", "Ctrl+Del"]
                .iter()
                .all(|key| footer.contains(&(*key).to_owned())),
            "{footer:?}"
        );
        assert_eq!(
            fixture.command(QuakeListCommand::CloseSession),
            Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2))),
            "Delete still closes the row's own tab"
        );

        select_row(&mut fixture, "atlas", &here);
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(
            selected_row(&fixture).machine,
            None,
            "it wraps to the session's own machine"
        );
        assert_eq!(selected_row(&fixture).verb, "Switch");

        fixture.command(QuakeListCommand::CycleHost { forward: false });
        assert_eq!(selected_row(&fixture).machine, laptop);
        fixture.command(QuakeListCommand::Down);
        fixture.command(QuakeListCommand::Up);
        assert_eq!(
            selected_row(&fixture).machine,
            None,
            "leaving the row lets its pick go"
        );

        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::OpenProjectSession {
                project: project_id("ATL"),
                host: Some(host("laptop")),
            }),
            "laptop shows no atlas tab, so Enter opens atlas there"
        );
        assert_eq!(fixture.view(), None);
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(
            select_row(&mut fixture, "atlas", &here).machine,
            None,
            "closing the list lets the pick go"
        );
    }

    #[test]
    fn a_project_rows_pick_switches_to_the_projects_tab_on_that_host() {
        let mut fixture = Fixture::new();
        fixture.sessions.push(remote("laptop", "atlas"));
        fixture.command(QuakeListCommand::Toggle);
        select_row(
            &mut fixture,
            "atlas",
            &QuakeSection::Sessions(Machine::Local),
        );
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(selected_row(&fixture).verb, "Switch");
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(4)))
        );
    }

    #[test]
    fn a_scratch_rows_pick_starts_a_scratch_session_on_that_machine() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Toggle);
        let laptop_section = QuakeSection::Sessions(Machine::Remote {
            host: host("laptop"),
            offline: false,
        });
        select_row(&mut fixture, "quake", &laptop_section);
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        let moved = selected_row(&fixture);
        assert_eq!(
            (moved.machine, moved.verb),
            (Some(Machine::Local), "Start"),
            "laptop's quake moves on to this machine"
        );
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::Start {
                host: None,
                insert_after: None,
            })
        );

        fixture.command(QuakeListCommand::Toggle);
        select_row(
            &mut fixture,
            "quake",
            &QuakeSection::Sessions(Machine::Local),
        );
        fixture.command(QuakeListCommand::CycleHost { forward: false });
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::Start {
                host: Some(host("laptop")),
                insert_after: None,
            })
        );
    }

    #[test]
    fn a_session_row_stays_put_while_no_other_machine_answers() {
        let mut fixture = Fixture::new();
        fixture.catalog.remote_hosts.clear();
        fixture.sessions.truncate(2);
        fixture.command(QuakeListCommand::Toggle);
        let row = select_row(
            &mut fixture,
            "atlas",
            &QuakeSection::Sessions(Machine::Local),
        );
        assert!(!row.footer_keys(&fixture).contains(&"← →".to_owned()));
        fixture.command(QuakeListCommand::CycleHost { forward: true });
        assert_eq!(selected_row(&fixture), row);
    }

    #[test]
    fn a_new_tab_starts_right_after_the_shown_tab_in_its_project_and_machine() {
        let mut fixture = Fixture::new();
        fixture.sessions.push(remote("laptop", "atlas"));
        let atlas = project_id("ATL");
        for (selected, effect) in [
            (
                0,
                QuakeListEffect::Start {
                    host: None,
                    insert_after: Some(local("quake")),
                },
            ),
            (
                1,
                QuakeListEffect::StartProjectShell {
                    project: atlas.clone(),
                    host: None,
                    insert_after: Some(local("atlas")),
                },
            ),
            (
                2,
                QuakeListEffect::Start {
                    host: Some(host("laptop")),
                    insert_after: Some(remote("laptop", "quake")),
                },
            ),
            (
                3,
                QuakeListEffect::StartProjectShell {
                    project: atlas.clone(),
                    host: Some(host("laptop")),
                    insert_after: Some(remote("laptop", "atlas")),
                },
            ),
        ] {
            fixture.selected = selected;
            fixture.command(QuakeListCommand::Toggle);
            assert_eq!(
                fixture.command(QuakeListCommand::NewTab),
                Some(effect),
                "tab {selected}"
            );
            assert_eq!(fixture.view(), None, "the list steps aside");
        }

        fixture.selected = usize::MAX;
        assert_eq!(
            fixture.command(QuakeListCommand::NewTab),
            Some(QuakeListEffect::RefreshSessions),
            "with no tab shown, it opens the list"
        );
        assert!(fixture.view().is_some());
    }

    #[test]
    fn toggling_opens_the_list_on_the_shown_session_and_closes_it() {
        let mut fixture = Fixture::new();
        fixture.selected = 1;
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(
            fixture.view().unwrap().selected_row().unwrap().title,
            "atlas"
        );
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(fixture.view(), None);
    }

    #[test]
    fn rows_switch_attach_start_or_open_the_picker_and_close_the_list() {
        let mut fixture = Fixture::new();
        let activate = |fixture: &mut Fixture, title: &str, machine: Option<Machine>| {
            fixture.command(QuakeListCommand::Toggle);
            let index = fixture
                .view()
                .unwrap()
                .rows
                .iter()
                .position(|row| row.title == title && (machine.is_none() || row.machine == machine))
                .unwrap();
            fixture.command(QuakeListCommand::Select(index));
            fixture.command(QuakeListCommand::Activate)
        };
        assert_eq!(
            activate(&mut fixture, "atlas", None),
            Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(2)))
        );
        assert_eq!(fixture.view(), None);
        assert_eq!(
            activate(&mut fixture, "quake-1", None),
            Some(QuakeListEffect::Attach(local("quake-1")))
        );
        let laptop = Some(Machine::Remote {
            host: host("laptop"),
            offline: false,
        });
        assert_eq!(
            activate(&mut fixture, "New session", laptop),
            Some(QuakeListEffect::Start {
                host: Some(host("laptop")),
                insert_after: None,
            })
        );
        assert_eq!(
            activate(&mut fixture, "Attach a running session", None),
            Some(QuakeListEffect::OpenPicker)
        );
        fixture.command(QuakeListCommand::Toggle);
        assert!(
            fixture
                .view()
                .unwrap()
                .rows
                .iter()
                .all(|row| row.key != QuakeRowKey::New(Some(host("rig"))))
        );
    }

    #[test]
    fn digits_jump_to_a_session_and_delete_closes_the_selected_one() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Toggle);
        fixture.command(QuakeListCommand::Down);
        assert_eq!(
            fixture.command(QuakeListCommand::CloseSession),
            Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2)))
        );
        assert!(fixture.view().is_some(), "closing keeps the list open");
        assert_eq!(
            selected_row(&fixture).section,
            QuakeSection::Sessions(Machine::Remote {
                host: host("laptop"),
                offline: false,
            }),
            "the selection moves to the session after the closed one"
        );
        fixture.sessions.remove(1);
        assert_eq!(
            fixture.command(QuakeListCommand::CloseSession),
            Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2))),
            "so Delete again closes that one"
        );
        assert_eq!(
            (selected_row(&fixture).title, selected_row(&fixture).section),
            ("quake".to_owned(), QuakeSection::Sessions(Machine::Local)),
            "the last session's selection moves to the one before it"
        );
        fixture.sessions.remove(1);
        assert_eq!(
            fixture.command(QuakeListCommand::CloseSession),
            Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(1)))
        );
        fixture.sessions = vec![local("quake"), local("atlas"), remote("laptop", "quake")];
        assert_eq!(
            fixture.command(QuakeListCommand::Jump(2)),
            Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(3)))
        );
        assert_eq!(fixture.command(QuakeListCommand::Jump(7)), None);
    }

    #[test]
    fn killing_asks_first_and_escape_keeps_the_session() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Toggle);
        fixture.command(QuakeListCommand::Down);
        assert_eq!(fixture.command(QuakeListCommand::Kill), None);
        let list = fixture.view().unwrap();
        assert!(
            list.notice.as_deref().unwrap().contains("atlas"),
            "{list:?}"
        );
        assert_eq!(list.footer[0].label, "kill");
        assert_eq!(fixture.command(QuakeListCommand::Close), None);
        assert!(fixture.view().unwrap().notice.is_none(), "Esc keeps it");
        assert!(fixture.view().is_some(), "and leaves the list open");

        fixture.command(QuakeListCommand::Kill);
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::Kill(local("atlas")))
        );
        assert!(fixture.view().unwrap().notice.is_none());
        assert_eq!(
            selected_row(&fixture).section,
            QuakeSection::Sessions(Machine::Remote {
                host: host("laptop"),
                offline: false,
            }),
            "the selection moves to the session after the killed one"
        );

        let running = fixture
            .view()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.title == "quake-1")
            .unwrap();
        fixture.command(QuakeListCommand::Select(running));
        fixture.command(QuakeListCommand::Kill);
        assert_eq!(
            fixture.command(QuakeListCommand::Activate),
            Some(QuakeListEffect::Kill(local("quake-1"))),
            "a session the quake does not show can be killed too"
        );
        let new = fixture
            .view()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.title == "New session")
            .unwrap();
        fixture.command(QuakeListCommand::Select(new));
        fixture.command(QuakeListCommand::Kill);
        assert!(fixture.view().unwrap().notice.is_none(), "nothing to kill");
    }

    #[test]
    fn an_empty_quake_pins_its_list_open() {
        let mut fixture = Fixture::new();
        fixture.sessions.clear();
        let list = fixture.view().unwrap();
        assert!(list.pinned);
        assert!(
            list.footer
                .iter()
                .all(|hint| hint.keys != "1–9" && hint.keys != "Esc"),
            "{:?}",
            list.footer
        );
        assert_eq!(list.selected_row().unwrap().title, "New shell in Atlas");
        assert_eq!(list.selected_row().unwrap().verb, "Start");
        fixture.command(QuakeListCommand::Close);
        fixture.command(QuakeListCommand::Toggle);
        assert!(fixture.view().is_some());
    }
}
