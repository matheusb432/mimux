//! The quake window's corner chip and session list, without a toolkit, after the MUX-0269 floating
//! chip and breadcrumb picks.
//!
//! The chip names the shown session's project, session, and machine, and its position among the
//! quake's sessions. The list holds those sessions grouped by machine, the running scratch
//! sessions the quake does not show, a new session on each machine, and the session picker.
//! Hovering the chip opens the list without taking the keyboard from the terminal; a key opens it
//! for the keyboard. While the quake holds no session, the list stays open.

use mimux_models::{
    HostSession, ProjectColor, RemoteHost, RemoteHostListing, terminal_catalog::TerminalCatalog,
};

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

/// What the chip and the list read from the window shell.
pub struct QuakeContext<'a> {
    /// The quake's session tabs in order.
    pub tabs: Vec<QuakeTab<'a>>,
    pub catalog: Option<&'a TerminalCatalog>,
    /// Running scratch sessions on every machine, including those the quake shows.
    pub scratch_sessions: &'a [HostSession],
    pub connected: bool,
    /// Why the quake's last request failed, or why it is reconnecting.
    pub message: &'a str,
}

pub struct QuakeTab<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub attention: bool,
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
                attention: entry.attention,
                selected: entry.selected,
                stopped: entry.stopped,
            })
            .collect();
        let status = shell.status();
        Self {
            tabs,
            catalog: shell.catalog(),
            scratch_sessions: shell.scratch_sessions(),
            connected: status.connected,
            message: &status.message,
        }
    }

    fn machine(&self, session: &HostSession) -> Machine {
        match session.host() {
            None => Machine::Local,
            Some(host) => Machine::Remote {
                host: host.clone(),
                offline: self.offline_reason(host).is_some(),
            },
        }
    }

    fn offline_reason(&self, host: &RemoteHost) -> Option<&str> {
        self.catalog?
            .remote_hosts
            .iter()
            .find(|state| &state.host == host)
            .and_then(|state| match &state.listing {
                RemoteHostListing::Unreachable { reason, .. } => Some(reason.as_str()),
                RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
            })
    }

    /// The project that owns `session`, by the catalog.
    fn project(&self, session: &HostSession) -> Option<ChipProject> {
        self.catalog?
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(|entry| ChipProject {
                name: entry.project_name.to_string(),
                color: entry.color,
            })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChipProject {
    pub name: String,
    pub color: ProjectColor,
}

/// The corner chip: a breadcrumb of the shown session's project, session, and machine, and its
/// position. Agent state joins it once sessions report it (MUX-0292).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeChip {
    pub project: Option<ChipProject>,
    pub session: String,
    pub machine: Machine,
    /// The shown session's place among the quake's sessions, from 1.
    pub position: usize,
    pub count: usize,
    /// Another of the quake's sessions asks for attention.
    pub attention_elsewhere: bool,
    /// Why the quake cannot serve the shown session as usual, such as a lost server connection.
    pub problem: Option<String>,
}

/// How the list was opened, which decides whether it takes the keyboard and whether the pointer
/// leaving closes it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ListOpening {
    Hover,
    Keyboard,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeSection {
    /// The quake's sessions on one machine.
    Sessions(Machine),
    /// Scratch sessions running where the quake does not show them.
    Running,
    New,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuakeRowIcon {
    Session,
    Running,
    New,
    Picker,
}

/// Identifies a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeRowKey {
    Session(HostSession),
    New(Option<RemoteHost>),
    Picker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum QuakeRowAction {
    SelectTab(NativeTabId),
    Attach(HostSession),
    Start(Option<RemoteHost>),
    Unreachable { host: RemoteHost, reason: String },
    OpenPicker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeRow {
    pub key: QuakeRowKey,
    pub section: QuakeSection,
    pub icon: QuakeRowIcon,
    pub title: String,
    pub detail: String,
    pub machine: Option<Machine>,
    pub color: Option<ProjectColor>,
    pub attention: bool,
    /// The window shows this session.
    pub current: bool,
    /// The digit that shows this session, from 1.
    pub shortcut: Option<usize>,
    /// What Enter does, such as `Switch`.
    pub verb: &'static str,
    /// Enter can do nothing here now, such as starting a session on an offline host.
    pub dimmed: bool,
    action: QuakeRowAction,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeListView {
    pub rows: Vec<QuakeRow>,
    pub selected: Option<usize>,
    /// The list takes the keyboard: a key opened it, or the quake holds no session.
    pub keyboard: bool,
    /// The quake holds no session, so the list cannot close.
    pub pinned: bool,
    pub notice: Option<String>,
    pub footer: Vec<FooterHint>,
}

impl QuakeListView {
    #[must_use]
    pub fn selected_row(&self) -> Option<&QuakeRow> {
        self.rows.get(self.selected?)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuakeView {
    /// Absent while the quake holds no session.
    pub chip: Option<QuakeChip>,
    /// Absent while the list is closed.
    pub list: Option<QuakeListView>,
}

/// What the user does in the chip and the list; the toolkit maps the pointer and keys to these.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuakeListCommand {
    Open(ListOpening),
    /// Opens the list for the keyboard, including one the pointer opened, or closes it.
    Toggle,
    /// The pointer left the list, which closes a list the pointer opened.
    PointerLeft,
    Close,
    Up,
    Down,
    /// Selects the row at this index of [`QuakeListView::rows`].
    Select(usize),
    /// Runs the selected row's Enter action.
    Activate,
    /// Shows the quake's session at this index, from 0.
    Jump(usize),
    /// Closes the selected session in the quake; the session keeps running.
    CloseSession,
}

/// What the window shell does for a list command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuakeListEffect {
    SelectTab(NativeTabId),
    CloseTab(NativeTabId),
    /// Shows a running session in the quake.
    Attach(HostSession),
    /// Starts a scratch session on this machine, or on a host.
    Start(Option<RemoteHost>),
    OpenPicker,
}

#[derive(Debug, Default)]
pub struct QuakeList {
    opening: Option<ListOpening>,
    selected: Option<QuakeRowKey>,
    notice: Option<String>,
}

impl QuakeList {
    #[must_use]
    pub fn view(&self, context: &QuakeContext<'_>) -> QuakeView {
        let pinned = context.tabs.is_empty();
        let list = (pinned || self.opening.is_some()).then(|| {
            let rows = rows(context);
            let selected = self.selected_index(&rows, context);
            let keyboard = pinned || self.opening == Some(ListOpening::Keyboard);
            QuakeListView {
                footer: footer(selected.and_then(|index| rows.get(index)), keyboard, pinned),
                selected,
                rows,
                keyboard,
                pinned,
                notice: self
                    .notice
                    .clone()
                    .or_else(|| (!context.message.is_empty()).then(|| context.message.to_owned())),
            }
        });
        QuakeView {
            chip: chip(context),
            list,
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.opening.is_some()
    }

    pub fn command(
        &mut self,
        command: QuakeListCommand,
        context: &QuakeContext<'_>,
    ) -> Option<QuakeListEffect> {
        let pinned = context.tabs.is_empty();
        match command {
            QuakeListCommand::Open(opening) => self.open(opening, context),
            QuakeListCommand::Toggle if self.opening == Some(ListOpening::Keyboard) && !pinned => {
                self.close();
            }
            QuakeListCommand::Toggle => self.open(ListOpening::Keyboard, context),
            QuakeListCommand::PointerLeft if self.opening == Some(ListOpening::Hover) => {
                self.close();
            }
            QuakeListCommand::PointerLeft => {}
            QuakeListCommand::Close => self.close(),
            QuakeListCommand::Up => self.step(context, false),
            QuakeListCommand::Down => self.step(context, true),
            QuakeListCommand::Select(index) => {
                if let Some(row) = rows(context).get(index) {
                    self.selected = Some(row.key.clone());
                }
            }
            QuakeListCommand::Activate => return self.activate(context),
            QuakeListCommand::Jump(index) => {
                let tab = context.tabs.get(index)?;
                let id = tab.id;
                self.close();
                return Some(QuakeListEffect::SelectTab(id));
            }
            QuakeListCommand::CloseSession => {
                let rows = rows(context);
                let row = self
                    .selected_index(&rows, context)
                    .and_then(|index| rows.get(index))?;
                if let QuakeRowAction::SelectTab(id) = row.action {
                    return Some(QuakeListEffect::CloseTab(id));
                }
            }
        }
        None
    }

    /// Opens on the shown session; keys take over a list the pointer opened.
    fn open(&mut self, opening: ListOpening, context: &QuakeContext<'_>) {
        if self.opening.is_none() {
            self.notice = None;
            self.selected = context
                .tabs
                .iter()
                .find(|tab| tab.selected)
                .map(|tab| QuakeRowKey::Session(tab.session.clone()));
        }
        self.opening = self.opening.max(Some(opening));
    }

    fn close(&mut self) {
        *self = Self::default();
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
        let rows = rows(context);
        let Some(current) = self.selected_index(&rows, context) else {
            return;
        };
        let index = if forward {
            (current + 1).min(rows.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.selected = Some(rows[index].key.clone());
    }

    fn activate(&mut self, context: &QuakeContext<'_>) -> Option<QuakeListEffect> {
        let rows = rows(context);
        let row = self
            .selected_index(&rows, context)
            .and_then(|index| rows.get(index))?;
        let effect = match &row.action {
            QuakeRowAction::SelectTab(id) => QuakeListEffect::SelectTab(*id),
            QuakeRowAction::Attach(session) => QuakeListEffect::Attach(session.clone()),
            QuakeRowAction::Start(host) => QuakeListEffect::Start(host.clone()),
            QuakeRowAction::OpenPicker => QuakeListEffect::OpenPicker,
            QuakeRowAction::Unreachable { host, reason } => {
                self.notice = Some(format!("{host} is offline: {reason}"));
                return None;
            }
        };
        self.close();
        Some(effect)
    }
}

fn chip(context: &QuakeContext<'_>) -> Option<QuakeChip> {
    let (index, shown) = context
        .tabs
        .iter()
        .enumerate()
        .find(|(_, tab)| tab.selected)?;
    let problem = if !context.connected {
        Some(context.message.to_owned())
    } else if shown.stopped {
        Some("Stopped".to_owned())
    } else {
        (!context.message.is_empty()).then(|| context.message.to_owned())
    };
    Some(QuakeChip {
        project: context.project(shown.session),
        session: shown.session.name().to_string(),
        machine: context.machine(shown.session),
        position: index + 1,
        count: context.tabs.len(),
        attention_elsewhere: context
            .tabs
            .iter()
            .any(|tab| tab.attention && !tab.selected),
        problem,
    })
}

/// The quake's sessions by machine, then running scratch sessions it does not show, then a new
/// session on this machine and each configured host, then the session picker.
fn rows(context: &QuakeContext<'_>) -> Vec<QuakeRow> {
    let mut rows = session_rows(context);
    rows.extend(running_rows(context));
    rows.extend(new_session_rows(context));
    rows.push(QuakeRow {
        key: QuakeRowKey::Picker,
        section: QuakeSection::New,
        icon: QuakeRowIcon::Picker,
        title: "Attach a running session".to_owned(),
        detail: "Opens the session picker".to_owned(),
        machine: None,
        color: None,
        attention: false,
        current: false,
        shortcut: None,
        verb: "Open",
        dimmed: false,
        action: QuakeRowAction::OpenPicker,
    });
    rows
}

fn session_rows(context: &QuakeContext<'_>) -> Vec<QuakeRow> {
    context
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let project = context.project(tab.session);
            let machine = context.machine(tab.session);
            QuakeRow {
                key: QuakeRowKey::Session(tab.session.clone()),
                section: QuakeSection::Sessions(machine.clone()),
                icon: QuakeRowIcon::Session,
                title: tab.session.name().to_string(),
                detail: if tab.stopped {
                    "Stopped".to_owned()
                } else {
                    project.as_ref().map_or_else(
                        || "Scratch session".to_owned(),
                        |project| project.name.clone(),
                    )
                },
                machine: Some(machine),
                color: project.map(|project| project.color),
                attention: tab.attention,
                current: tab.selected,
                shortcut: (index < SHORTCUTS_MAX).then_some(index + 1),
                verb: if tab.selected { "Shown" } else { "Switch" },
                dimmed: false,
                action: QuakeRowAction::SelectTab(tab.id),
            }
        })
        .collect()
}

fn running_rows<'a>(context: &'a QuakeContext<'_>) -> impl Iterator<Item = QuakeRow> + 'a {
    context
        .scratch_sessions
        .iter()
        .filter(|session| !context.tabs.iter().any(|tab| tab.session == *session))
        .map(|session| QuakeRow {
            key: QuakeRowKey::Session(session.clone()),
            section: QuakeSection::Running,
            icon: QuakeRowIcon::Running,
            title: session.name().to_string(),
            detail: "Running".to_owned(),
            machine: Some(context.machine(session)),
            color: None,
            attention: false,
            current: false,
            shortcut: None,
            verb: "Attach",
            dimmed: false,
            action: QuakeRowAction::Attach(session.clone()),
        })
}

/// A new session on this machine, then on each configured host; one that does not answer says so.
fn new_session_rows(context: &QuakeContext<'_>) -> Vec<QuakeRow> {
    let hosts = context
        .catalog
        .map(|catalog| catalog.remote_hosts.as_slice())
        .unwrap_or_default();
    std::iter::once(None)
        .chain(hosts.iter().map(|state| Some(&state.host)))
        .map(|host| {
            let reason = host.and_then(|host| context.offline_reason(host));
            let (detail, action) = match (host, reason) {
                (Some(host), Some(reason)) => (
                    format!("{host} is offline"),
                    QuakeRowAction::Unreachable {
                        host: host.clone(),
                        reason: reason.to_owned(),
                    },
                ),
                (Some(host), None) => (
                    format!("Starts in ~ on {host}"),
                    QuakeRowAction::Start(Some(host.clone())),
                ),
                (None, _) => (
                    "Starts in ~ on this machine".to_owned(),
                    QuakeRowAction::Start(None),
                ),
            };
            QuakeRow {
                key: QuakeRowKey::New(host.cloned()),
                section: QuakeSection::New,
                icon: QuakeRowIcon::New,
                title: "New session".to_owned(),
                detail,
                machine: Some(match host {
                    None => Machine::Local,
                    Some(host) => Machine::Remote {
                        host: host.clone(),
                        offline: reason.is_some(),
                    },
                }),
                color: None,
                attention: false,
                current: false,
                shortcut: None,
                verb: if reason.is_some() { "Offline" } else { "Start" },
                dimmed: reason.is_some(),
                action,
            }
        })
        .collect()
}

/// The keys that apply to the selected row; none while the list leaves the keyboard to the
/// terminal.
fn footer(selected: Option<&QuakeRow>, keyboard: bool, pinned: bool) -> Vec<FooterHint> {
    let hint = |keys, label: &str| FooterHint {
        keys,
        label: label.to_owned(),
    };
    if !keyboard {
        return Vec::new();
    }
    let mut hints = Vec::new();
    if let Some(row) = selected {
        hints.push(hint("Enter", &row.verb.to_lowercase()));
        if matches!(row.action, QuakeRowAction::SelectTab(_)) {
            hints.push(hint("Del", "close, keep running"));
        }
    }
    hints.push(hint("1–9", "switch"));
    if !pinned {
        hints.push(hint("Esc", "back"));
    }
    hints
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        Profile, ProfileFileFilter, ProfileId, ProfileName, Project, ProjectId,
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, RemoteHostSessions,
        SessionName, profiles::appearance::ProfileAppearance,
    };

    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn local(name: &str) -> HostSession {
        HostSession::local(session(name))
    }

    fn remote(host_name: &str, name: &str) -> HostSession {
        HostSession::remote(host(host_name), session(name))
    }

    /// `Work` holds the project `atlas`; this machine runs `atlas`, `quake`, and `quake-1`;
    /// `laptop` runs `quake` and `rig` does not answer.
    fn catalog() -> TerminalCatalog {
        let project = Project::new(
            ProjectId::try_new("ATL".to_owned()).unwrap(),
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
            &[session("atlas"), session("quake"), session("quake-1")],
            vec![
                RemoteHostSessions {
                    host: host("laptop"),
                    listing: RemoteHostListing::Running(vec![session("quake")]),
                },
                RemoteHostSessions {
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
        attention: Vec<usize>,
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
                attention: Vec::new(),
                scratch: vec![local("quake"), local("quake-1"), remote("laptop", "quake")],
                list: QuakeList::default(),
            }
        }

        fn context(&self) -> QuakeContext<'_> {
            QuakeContext {
                tabs: self
                    .sessions
                    .iter()
                    .enumerate()
                    .map(|(index, session)| QuakeTab {
                        id: NativeTabId::for_tests(index as u64 + 1),
                        session,
                        attention: self.attention.contains(&index),
                        selected: index == self.selected,
                        stopped: false,
                    })
                    .collect(),
                catalog: Some(&self.catalog),
                scratch_sessions: &self.scratch,
                connected: true,
                message: "",
            }
        }

        fn command(&mut self, command: QuakeListCommand) -> Option<QuakeListEffect> {
            let catalog = self.catalog.clone();
            let sessions = self.sessions.clone();
            let scratch = self.scratch.clone();
            let context = QuakeContext {
                tabs: sessions
                    .iter()
                    .enumerate()
                    .map(|(index, session)| QuakeTab {
                        id: NativeTabId::for_tests(index as u64 + 1),
                        session,
                        attention: self.attention.contains(&index),
                        selected: index == self.selected,
                        stopped: false,
                    })
                    .collect(),
                catalog: Some(&catalog),
                scratch_sessions: &scratch,
                connected: true,
                message: "",
            };
            self.list.command(command, &context)
        }

        fn view(&self) -> QuakeView {
            self.list.view(&self.context())
        }

        /// Each row as `title (machine) -> verb`.
        fn rows(&self) -> Vec<String> {
            self.view()
                .list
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
    fn the_chip_reads_project_session_machine_and_position() {
        let mut fixture = Fixture::new();
        fixture.selected = 1;
        fixture.attention = vec![2];
        let chip = fixture.view().chip.unwrap();
        assert_eq!(
            chip.project.map(|project| project.name),
            Some("Atlas".to_owned())
        );
        assert_eq!(chip.session, "atlas");
        assert_eq!(chip.machine, Machine::Local);
        assert_eq!((chip.position, chip.count), (2, 3));
        assert!(chip.attention_elsewhere);
        assert_eq!(chip.problem, None);

        fixture.selected = 2;
        fixture.attention.clear();
        let chip = fixture.view().chip.unwrap();
        assert_eq!(chip.project, None);
        assert_eq!(
            chip.machine,
            Machine::Remote {
                host: host("laptop"),
                offline: false
            }
        );
        assert!(!chip.attention_elsewhere);
    }

    #[test]
    fn the_list_groups_sessions_by_machine_then_offers_running_new_and_the_picker() {
        let mut fixture = Fixture::new();
        assert_eq!(fixture.view().list, None);
        assert_eq!(
            fixture.command(QuakeListCommand::Open(ListOpening::Hover)),
            None
        );
        assert_eq!(
            fixture.rows(),
            [
                "quake (here) -> Shown",
                "atlas (here) -> Switch",
                "quake (laptop) -> Switch",
                "quake-1 (here) -> Attach",
                "New session (here) -> Start",
                "New session (laptop) -> Start",
                "New session (rig, offline) -> Offline",
                "Attach a running session -> Open",
            ]
        );
        let list = fixture.view().list.unwrap();
        assert!(!list.keyboard);
        assert_eq!(list.selected, Some(0));
        assert_eq!(list.rows[1].shortcut, Some(2));
        assert_eq!(list.rows[1].detail, "Atlas");
        assert_eq!(list.rows[0].detail, "Scratch session");
    }

    #[test]
    fn the_pointer_leaving_closes_only_a_list_it_opened() {
        let mut fixture = Fixture::new();
        fixture.command(QuakeListCommand::Open(ListOpening::Hover));
        fixture.command(QuakeListCommand::PointerLeft);
        assert_eq!(fixture.view().list, None);

        fixture.command(QuakeListCommand::Open(ListOpening::Hover));
        fixture.command(QuakeListCommand::Toggle);
        let list = fixture.view().list.unwrap();
        assert!(list.keyboard, "keys take over a hovered list");
        fixture.command(QuakeListCommand::PointerLeft);
        assert!(fixture.view().list.is_some());
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(fixture.view().list, None);
    }

    #[test]
    fn rows_switch_attach_start_or_open_the_picker_and_close_the_list() {
        let mut fixture = Fixture::new();
        let activate = |fixture: &mut Fixture, title: &str, machine: Option<Machine>| {
            fixture.command(QuakeListCommand::Toggle);
            let index = fixture
                .view()
                .list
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
        assert_eq!(fixture.view().list, None);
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
            Some(QuakeListEffect::Start(Some(host("laptop"))))
        );
        assert_eq!(
            activate(&mut fixture, "Attach a running session", None),
            Some(QuakeListEffect::OpenPicker)
        );
        let rig = Some(Machine::Remote {
            host: host("rig"),
            offline: true,
        });
        assert_eq!(activate(&mut fixture, "New session", rig), None);
        assert_eq!(
            fixture.view().list.unwrap().notice.as_deref(),
            Some("rig is offline: connection refused")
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
        assert!(fixture.view().list.is_some(), "closing keeps the list open");
        assert_eq!(
            fixture.command(QuakeListCommand::Jump(2)),
            Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(3)))
        );
        assert_eq!(fixture.command(QuakeListCommand::Jump(7)), None);
    }

    #[test]
    fn an_empty_quake_pins_its_list_open_for_the_keyboard() {
        let mut fixture = Fixture::new();
        fixture.sessions.clear();
        let view = fixture.view();
        assert_eq!(view.chip, None);
        let list = view.list.unwrap();
        assert!(list.pinned && list.keyboard);
        assert_eq!(list.selected_row().unwrap().title, "quake");
        assert_eq!(list.selected_row().unwrap().verb, "Attach");
        fixture.command(QuakeListCommand::Close);
        assert!(fixture.view().list.is_some());
    }
}
