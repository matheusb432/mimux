//! The quake window's session list, without a toolkit.
//!
//! The list leads with a new shell in each of the profile's projects, then holds the quake's
//! sessions grouped by machine, the running sessions outside every project that the quake does
//! not show, a new session on each machine that answers, and the session picker. It takes the
//! keyboard while it shows, and while the quake holds no tab, session or local shell, it stays
//! open. Left and Right
//! move a project shell row between machines, which the quake keeps, and a session row's host
//! marker to another machine, which Enter then goes to, until the selection leaves the row.

mod context;
mod rows;
#[cfg(test)]
mod tests;

use mimux_models::{
    HostSession, ProjectColor, ProjectIcon, ProjectId, RemoteHost, agents::SessionMark,
};

pub use self::context::{AwayHostTabs, QuakeContext, QuakeTab};
use super::project_hosts::{ProjectHosts, cycle_host};
use crate::{
    pane_folder::ShownTerminal,
    window_shell::{
        ScratchFolder, WindowShell, host_shelf::away_hosts, palette::FooterHint, tabs::NativeTabId,
    },
};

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
    /// The tabs of a host that is asleep or off.
    AwayHost,
    New,
    Picker,
}

/// Identifies a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeRowKey {
    /// A new shell in this project.
    ProjectShell(ProjectId),
    Session(HostSession),
    /// The tucked tabs of this away host.
    AwayHost(RemoteHost),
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
    /// Lists the tucked tabs of this away host in the session palette.
    ShowHostTabs(RemoteHost),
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
    /// The quake holds no tab, so the list cannot close.
    pub pinned: bool,
    /// Asks to confirm killing the selected session.
    pub notice: Option<String>,
    pub footer: Vec<FooterHint>,
    /// The hosts that are asleep or off, whose section headers say so.
    pub away_hosts: Vec<RemoteHost>,
}

impl QuakeSection {
    /// The section's header on `local_host`, this machine's name: a host that does not answer is
    /// named with why, asleep or off when it is one of `away_hosts`.
    #[must_use]
    pub fn title(&self, local_host: &str, away_hosts: &[RemoteHost]) -> String {
        match self {
            Self::ProjectShells => "Projects".to_owned(),
            Self::Sessions(Machine::Local) => local_host.to_owned(),
            Self::Sessions(Machine::Remote {
                host,
                offline: false,
            }) => host.to_string(),
            Self::Sessions(Machine::Remote {
                host,
                offline: true,
            }) if away_hosts.contains(host) => format!("{host}, asleep or off"),
            Self::Sessions(Machine::Remote {
                host,
                offline: true,
            }) => format!("{host}, not answering"),
            Self::Running => "Not in the quake".to_owned(),
            Self::New => "New".to_owned(),
        }
    }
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
    /// Starts a scratch session on this machine, or on a host, in `folder` there, right after
    /// `insert_after`'s tab, or else after its machine's last.
    Start {
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
        folder: ScratchFolder,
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
    /// Opens the session palette's Hosts page on this away host, which lists its tucked tabs.
    ShowHostTabs(RemoteHost),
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
            Self::Start {
                host,
                insert_after,
                folder,
            } => shell.start_scratch(host, insert_after, folder),
            Self::StartProjectShell {
                project,
                host,
                insert_after,
            } => shell.start_project_shell(project, host, insert_after),
            Self::OpenProjectSession { project, host } => {
                shell.open_project_session(project, host);
            }
            Self::OpenPicker => shell.request_picker(),
            Self::ShowHostTabs(host) => shell.show_host_tabs(host),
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
        let pinned = context.pins_list();
        (pinned || self.open).then(|| {
            let rows = self.rows(context);
            let selected = self.selected_index(&rows, context);
            QuakeListView {
                away_hosts: away_hosts(context.catalog)
                    .iter()
                    .map(|unavailable| unavailable.host().clone())
                    .collect(),
                footer: rows::footer(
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
        let pinned = context.pins_list();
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
        rows::rows(context, &self.project_hosts, self.session_host.as_ref())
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
            QuakeRowKey::ProjectShell(_)
            | QuakeRowKey::AwayHost(_)
            | QuakeRowKey::New(_)
            | QuakeRowKey::Picker => None,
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
            QuakeRowKey::AwayHost(_) | QuakeRowKey::New(_) | QuakeRowKey::Picker => return,
        }
        self.selected = Some(row.key.clone());
    }

    /// Starts a session right after the shown one, in its project, or else as a scratch session
    /// in the folder of the pane the shown tab shows, on its machine; opens the list while no tab
    /// shows.
    fn new_tab(&mut self, context: &QuakeContext<'_>) -> Option<QuakeListEffect> {
        let Some(shown) = context.tabs.iter().find(|tab| tab.selected) else {
            return self.open(context);
        };
        self.close();
        let host = shown.session.host().cloned();
        let insert_after = Some(shown.session.clone());
        Some(match context.project(&shown.session) {
            Some(project) => QuakeListEffect::StartProjectShell {
                project: project.id,
                host,
                insert_after,
            },
            None => QuakeListEffect::Start {
                host,
                insert_after,
                folder: ScratchFolder::Inherited(ShownTerminal {
                    session: shown.session.clone(),
                    attached: shown.attached,
                }),
            },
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
                folder: ScratchFolder::Home,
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
            QuakeRowAction::ShowHostTabs(host) => QuakeListEffect::ShowHostTabs(host.clone()),
        };
        self.close();
        Some(effect)
    }
}
