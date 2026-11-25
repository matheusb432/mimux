//! The tab context menu, without a toolkit: what right-clicking a tab offers, derived from the
//! tab's state by [`tab_menu`].
//!
//! Every tab offers Close; a session tab offers Kill while its session runs, and Reopen or Retry
//! while its card offers one, and a project's tab the card that edits its project. In the session
//! window, a project's tab also offers a new session of its project on the tab's host, and one
//! section per agent thread in its session. Kill takes two
//! clicks: the first turns its item into a confirmation, as [`KillStep`] says, and the second
//! carries the [`TabMenuCommand`] that kills.

use mimux_application::ghostty::open_desktop_session::OpenDesktopSession;
use mimux_models::{
    HostSession, ProjectId, RemoteHost, RemoteHostListing,
    agents::{AgentHarness, AgentKey},
    terminal_catalog::TerminalCatalog,
};

use super::{
    WindowCapabilities, WindowShell,
    catalog_editor::CatalogEditorTarget,
    row::{TabRowEntry, TabRowKey},
    status_card::StatusCardAction,
    tabs::{self, NativeTabId},
};

/// How far the Kill item went since the menu opened.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum KillStep {
    #[default]
    Offered,
    /// Kill was clicked once, so the item asks to confirm.
    Confirming,
}

/// What a tab's menu shows: a header naming the tab, its items, then its agents' sections.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuView {
    pub tab: NativeTabId,
    /// The session's name, or the Settings tab's title.
    pub title: String,
    /// The title of the program the session shows, when the tab knows it.
    pub program: Option<String>,
    pub items: Vec<TabMenuItem>,
    /// One section per agent thread in the session.
    pub agents: Vec<TabMenuAgentSection>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuItem {
    pub kind: TabMenuItemKind,
    pub label: String,
    /// What the item acts on, such as the session a new session starts as, or, on an item that
    /// cannot act, why.
    pub detail: Option<String>,
    /// What clicking the item does; none while it cannot act.
    pub action: Option<TabMenuAction>,
}

/// What an item is, which its icon shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabMenuItemKind {
    Reopen,
    Retry,
    NewSession,
    EditProject,
    Close,
    Kill,
    ShowAgent,
    Pin,
}

impl TabMenuItem {
    fn new(kind: TabMenuItemKind, action: TabMenuAction, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            detail: None,
            action: Some(action),
        }
    }

    fn run(kind: TabMenuItemKind, command: TabMenuCommand, label: impl Into<String>) -> Self {
        Self::new(kind, TabMenuAction::Run(command), label)
    }

    fn disabled(
        kind: TabMenuItemKind,
        label: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            detail: Some(reason.into()),
            action: None,
        }
    }

    fn detailed(self, detail: impl Into<String>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..self
        }
    }
}

/// What clicking an item does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TabMenuAction {
    /// Turns the Kill item into its confirmation and keeps the menu open.
    AskKill,
    /// Closes the menu and runs the command.
    Run(TabMenuCommand),
}

/// What the window does for a menu item, on the tab whose menu it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TabMenuCommand {
    /// Closes the tab and keeps its session running.
    Close,
    /// Opens a stopped tab's session again.
    Reopen,
    /// Reattaches a disconnected tab's terminal without waiting for its backoff.
    Retry,
    /// Ends the session on its machine, which closes its tab.
    Kill(HostSession),
    /// Starts this session of the tab's project and shows it.
    NewSession(HostSession),
    /// Opens the card that edits the tab's project.
    EditProject(ProjectId),
    /// Opens the Agents panel at the agent's row.
    ShowAgent(AgentKey),
    /// Pins the session's agents to the top of the Agents panel, or unpins them.
    TogglePin(HostSession),
}

/// An agent thread's section: its title and maker, then what the menu offers for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuAgentSection {
    pub key: AgentKey,
    pub title: String,
    pub harness: AgentHarness,
    pub items: Vec<TabMenuItem>,
}

/// An agent thread that runs in the tab's session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabMenuAgent {
    pub key: AgentKey,
    /// The conversation's title, else its task's, else the session's name.
    pub title: String,
    pub harness: AgentHarness,
}

/// What one tab's menu derives from.
pub struct TabMenuContext<'a> {
    pub entry: &'a TabRowEntry,
    pub window: WindowCapabilities,
    /// What the tab's status card offers.
    pub card: Option<StatusCardAction>,
    pub catalog: Option<&'a TerminalCatalog>,
    /// The sessions the window has tabs for.
    pub open_sessions: &'a [&'a HostSession],
    /// The agent threads in the tab's session.
    pub agents: &'a [TabMenuAgent],
    /// The session leads the Agents panel.
    pub pinned: bool,
    pub kill: KillStep,
}

/// The menu right-clicking the context's tab opens.
#[must_use]
pub fn tab_menu(context: &TabMenuContext<'_>) -> TabMenuView {
    let entry = context.entry;
    let close = TabMenuItem::run(TabMenuItemKind::Close, TabMenuCommand::Close, "Close tab");
    let TabRowKey::Session(session) = &entry.key else {
        return TabMenuView {
            tab: entry.id,
            title: entry.label.primary.clone(),
            program: None,
            items: vec![close],
            agents: Vec::new(),
        };
    };
    let mut items = Vec::with_capacity(4);
    items.extend(context.card.map(|card| match card {
        StatusCardAction::Reopen => {
            TabMenuItem::run(TabMenuItemKind::Reopen, TabMenuCommand::Reopen, "Reopen")
        }
        StatusCardAction::Retry => {
            TabMenuItem::run(TabMenuItemKind::Retry, TabMenuCommand::Retry, "Retry now")
        }
    }));
    let profile_tabs = context.window.profile_tabs;
    if profile_tabs && let Some(project) = &entry.project {
        items.push(new_session_item(
            context,
            session.host(),
            &project.id,
            project.name.as_ref(),
        ));
    }
    if context.window.catalog_editor
        && let Some(project) = &entry.project
    {
        items.push(TabMenuItem::run(
            TabMenuItemKind::EditProject,
            TabMenuCommand::EditProject(project.id.clone()),
            "Edit project…",
        ));
    }
    items.push(close);
    if is_live(context, session) {
        items.push(kill_item(context, session));
    }
    let agents = if profile_tabs {
        context
            .agents
            .iter()
            .map(|agent| agent_section(agent, session, context.pinned))
            .collect()
    } else {
        Vec::new()
    };
    TabMenuView {
        tab: entry.id,
        title: session.name().to_string(),
        program: entry.label.program.clone(),
        items,
        agents,
    }
}

/// Whether the session runs, as the catalog's last listing of its machine reports; a window that
/// keeps its own sessions forgets those that ended, so each of its tabs' sessions runs.
fn is_live(context: &TabMenuContext<'_>, session: &HostSession) -> bool {
    context.window.keeps_own_sessions()
        || context.catalog.is_some_and(|catalog| {
            catalog
                .sessions
                .iter()
                .any(|entry| entry.live && entry.session == *session)
        })
}

fn kill_item(context: &TabMenuContext<'_>, session: &HostSession) -> TabMenuItem {
    const LABEL: &str = "Kill session";
    if let Some(reason) = offline_reason(context.entry) {
        return TabMenuItem::disabled(TabMenuItemKind::Kill, LABEL, reason);
    }
    match context.kill {
        KillStep::Offered => TabMenuItem::new(TabMenuItemKind::Kill, TabMenuAction::AskKill, LABEL),
        KillStep::Confirming => TabMenuItem::run(
            TabMenuItemKind::Kill,
            TabMenuCommand::Kill(session.clone()),
            format!("Kill {}?", session.name()),
        ),
    }
}

/// Starts the project's first session on `host` that neither runs nor has a tab, as the palette
/// offers it under Start new.
fn new_session_item(
    context: &TabMenuContext<'_>,
    host: Option<&RemoteHost>,
    project: &ProjectId,
    project_name: &str,
) -> TabMenuItem {
    let label = format!("New session in {project_name}");
    if let Some(reason) = offline_reason(context.entry) {
        return TabMenuItem::disabled(TabMenuItemKind::NewSession, label, reason);
    }
    if let Some(session) = first_free_session(context, host, project) {
        return TabMenuItem::run(
            TabMenuItemKind::NewSession,
            TabMenuCommand::NewSession(session.clone()),
            label,
        )
        .detailed(session.name().to_string());
    }
    let reason = match host {
        Some(host) if listing_pending(context.catalog, host) => format!("Waiting for {host}"),
        Some(_) | None => "No free session".to_owned(),
    };
    TabMenuItem::disabled(TabMenuItemKind::NewSession, label, reason)
}

/// The catalog's first session of `project` on `host` that would start: on this machine one that
/// neither runs nor has a tab, and on a host the session it offers, which needs a listing.
fn first_free_session<'a>(
    context: &TabMenuContext<'a>,
    host: Option<&RemoteHost>,
    project: &ProjectId,
) -> Option<&'a HostSession> {
    context
        .catalog?
        .sessions
        .iter()
        .filter(|entry| entry.project == *project && entry.session.host() == host)
        .filter(|entry| match host {
            None => !entry.live,
            Some(_) => entry.host_offer,
        })
        .map(|entry| &entry.session)
        .find(|session| !context.open_sessions.contains(session))
}

fn listing_pending(catalog: Option<&TerminalCatalog>, host: &RemoteHost) -> bool {
    catalog.is_none_or(|catalog| {
        catalog
            .remote_hosts
            .iter()
            .find(|state| state.host == *host)
            .is_none_or(|state| state.listing == RemoteHostListing::Pending)
    })
}

/// Why the tab's host cannot act now: its latest listing failed.
fn offline_reason(entry: &TabRowEntry) -> Option<String> {
    entry
        .host
        .as_ref()
        .filter(|badge| badge.offline)
        .map(|badge| format!("{} is offline", badge.host))
}

fn agent_section(agent: &TabMenuAgent, session: &HostSession, pinned: bool) -> TabMenuAgentSection {
    let items = vec![
        TabMenuItem::run(
            TabMenuItemKind::ShowAgent,
            TabMenuCommand::ShowAgent(agent.key.clone()),
            "Show in Agents panel",
        ),
        TabMenuItem::run(
            TabMenuItemKind::Pin,
            TabMenuCommand::TogglePin(session.clone()),
            if pinned { "Unpin" } else { "Pin to top" },
        ),
    ];
    TabMenuAgentSection {
        key: agent.key.clone(),
        title: agent.title.clone(),
        harness: agent.harness,
        items,
    }
}

impl WindowShell {
    /// The menu right-clicking tab `id` opens, with its Kill item at `kill`; none for a tab the
    /// row does not show.
    #[must_use]
    pub fn tab_menu(&self, id: NativeTabId, kill: KillStep) -> Option<TabMenuView> {
        if self.closing {
            return None;
        }
        let entry = self.tab_row().into_iter().find(|entry| entry.id == id)?;
        let session = match &entry.key {
            TabRowKey::Session(session) => Some(session),
            TabRowKey::LocalShell(_) | TabRowKey::Settings => None,
        };
        let agents = session.map_or_else(Vec::new, |session| self.agents.session_threads(session));
        let open_sessions: Vec<&HostSession> = self
            .tabs
            .sessions()
            .iter()
            .map(tabs::SessionTab::session)
            .collect();
        Some(tab_menu(&TabMenuContext {
            entry: &entry,
            window: self.capabilities,
            card: self.status_card_action(id),
            catalog: self.catalog.as_ref(),
            open_sessions: &open_sessions,
            agents: &agents,
            pinned: session.is_some_and(|session| self.agents.pinned_sessions().contains(session)),
            kill,
        }))
    }

    /// Does what an item of tab `id`'s menu asks; nothing once the row no longer shows the tab.
    pub fn run_tab_menu_command(&mut self, id: NativeTabId, command: TabMenuCommand) {
        if self.closing || !self.tabs.in_row(id) {
            return;
        }
        match command {
            TabMenuCommand::Close => self.close_by_user(id),
            TabMenuCommand::Reopen => self.reopen(id),
            TabMenuCommand::Retry => self.retry(id),
            TabMenuCommand::Kill(session) => self.kill_session(session),
            TabMenuCommand::NewSession(session) => {
                let insert_after = self.tabs.session(id).map(|tab| tab.session().clone());
                self.open(OpenDesktopSession {
                    session,
                    insert_after,
                    show: true,
                });
            }
            TabMenuCommand::EditProject(id) => {
                self.open_catalog_editor(CatalogEditorTarget::Project(id));
            }
            TabMenuCommand::ShowAgent(key) => self.reveal_agent(&key),
            TabMenuCommand::TogglePin(session) => self.toggle_agent_pin(session),
        }
    }
}

#[cfg(test)]
mod tests;
