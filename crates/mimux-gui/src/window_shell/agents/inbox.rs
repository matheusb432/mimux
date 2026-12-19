//! The needs-you inbox of a window that offers it, as the quake does: a strip by its tab row counts
//! the agents and apps' items that need the owner, across hosts, and opens a sheet that lists them
//! in the needs-you zone's order, answers the selected row from the keyboard, and shows the last
//! lines of its agent's pane. The jump to the agent that waited longest lands through the same
//! window.

use mimux_models::{
    ProjectAppearance,
    agents::{AgentAnswer, AgentKey, AgentTime, SessionMark, thread_zones::ThreadZones},
    apps::AppActivationToken,
};

use super::{
    AgentState, PeekScreen, agent_tab_session,
    app_items::{AppItemKey, NeedsYouRow},
    current_agent_time,
    jumps::WaitingAgent,
};
use crate::window_shell::{ScratchFolder, WindowShell, catalog_editor::Leave, palette::FooterHint};

/// Whether the sheet is open and which row it selects.
#[derive(Debug, Default)]
pub(super) struct AgentsInbox {
    pub(super) open: bool,
    /// Absent until the owner moves; the first row is selected then.
    selected: Option<InboxRowKey>,
}

/// Names a row across updates, so the selection follows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InboxRowKey {
    Agent(AgentKey),
    Item(AppItemKey),
}

impl InboxRowKey {
    fn from_row(row: &NeedsYouRow) -> Self {
        match row {
            NeedsYouRow::Agent(agent) => Self::Agent(agent.key.clone()),
            NeedsYouRow::Item(item) => Self::Item(item.key.clone()),
        }
    }
}

/// What the owner does in the inbox; the toolkit maps the pointer and keys to these.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InboxCommand {
    /// Opens the sheet, or closes it.
    Toggle,
    Close,
    Up,
    Down,
    /// Selects the row at this index of [`InboxView::rows`].
    Select(usize),
    /// Answers the selected agent's permission request.
    Allow,
    Deny,
    /// Retries the selected agent's failed turn.
    Retry,
    /// Answers the selected agent's question with its option at this index, from 0.
    Choose(u8),
    /// Opens a shell in the selected agent's working directory on its session's machine, in a
    /// new tab beside the agent's.
    OpenShell,
    /// Opens the selected agent's session in the window, or asks the selected item's app to show
    /// it, raising the app's window with `activation_token`, which the toolkit asks for while it
    /// handles the key or click.
    Activate {
        activation_token: Option<AppActivationToken>,
    },
}

/// The strip by the tab row, while anything needs the owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InboxStripView {
    pub count: usize,
    /// The most urgent mark among the rows, which tints the strip.
    pub mark: SessionMark,
    /// Whether the sheet shows.
    pub open: bool,
}

/// The open sheet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InboxView {
    pub rows: Vec<NeedsYouRow>,
    pub selected: Option<usize>,
    /// The last lines of the selected agent's pane; absent on an app's item.
    pub peek: Option<PeekScreen>,
}

impl InboxView {
    /// The sheet over `rows` with the row at `selected` selected and its pane's lines `peek`.
    #[must_use]
    pub const fn new(
        rows: Vec<NeedsYouRow>,
        selected: Option<usize>,
        peek: Option<PeekScreen>,
    ) -> Self {
        Self {
            rows,
            selected,
            peek,
        }
    }

    #[must_use]
    pub fn selected_row(&self) -> Option<&NeedsYouRow> {
        self.rows.get(self.selected?)
    }
}

impl WindowShell {
    /// The needs-you strip, absent when the window offers no inbox or nothing needs the owner.
    #[must_use]
    pub fn agents_inbox_strip(&self) -> Option<InboxStripView> {
        if !self.offers_agents_inbox() {
            return None;
        }
        let rows = self.agents.needs_you(current_agent_time());
        let waiting = rows.iter().any(|row| match row {
            NeedsYouRow::Agent(agent) => agent.state != AgentState::Errored,
            NeedsYouRow::Item(_) => true,
        });
        (!rows.is_empty()).then_some(InboxStripView {
            count: rows.len(),
            mark: if waiting {
                SessionMark::NeedsOwner
            } else {
                SessionMark::Failed
            },
            open: self.agents.inbox.open,
        })
    }

    /// The sheet at `now`, absent while it is closed.
    #[must_use]
    pub fn agents_inbox_view(&self, now: AgentTime) -> Option<InboxView> {
        if !self.offers_agents_inbox() || !self.agents.inbox.open {
            return None;
        }
        let rows = self.inbox_rows(now);
        let selected = self.inbox_selected(&rows);
        let peek = match selected.and_then(|index| rows.get(index)) {
            Some(NeedsYouRow::Agent(agent)) => Some(
                self.agents
                    .peeked(&agent.key)
                    .cloned()
                    .unwrap_or(PeekScreen::Reading),
            ),
            Some(NeedsYouRow::Item(_)) | None => None,
        };
        Some(InboxView::new(rows, selected, peek))
    }

    /// Runs what the owner did in the inbox.
    pub fn agents_inbox_command(&mut self, command: InboxCommand) {
        if self.closing || !self.offers_agents_inbox() {
            return;
        }
        let rows = self.inbox_rows(current_agent_time());
        let selected = self.inbox_selected(&rows).and_then(|index| rows.get(index));
        match command {
            InboxCommand::Toggle if self.agents.inbox.open => self.agents.inbox.open = false,
            InboxCommand::Toggle => {
                self.agents.inbox.open = !rows.is_empty();
                self.agents.inbox.selected = None;
            }
            InboxCommand::Close => self.agents.inbox.open = false,
            InboxCommand::Up | InboxCommand::Down => {
                let current = self.inbox_selected(&rows).unwrap_or_default();
                let index = if command == InboxCommand::Down {
                    (current + 1).min(rows.len().saturating_sub(1))
                } else {
                    current.saturating_sub(1)
                };
                self.agents.inbox.selected = rows.get(index).map(InboxRowKey::from_row);
            }
            InboxCommand::Select(index) => {
                if let Some(row) = rows.get(index) {
                    self.agents.inbox.selected = Some(InboxRowKey::from_row(row));
                }
            }
            InboxCommand::Allow => self.answer_inbox_row(selected, &AgentAnswer::AllowOnce),
            InboxCommand::Deny => self.answer_inbox_row(selected, &AgentAnswer::Deny),
            InboxCommand::Retry => self.answer_inbox_row(selected, &AgentAnswer::Retry),
            InboxCommand::Choose(index) => {
                self.answer_inbox_row(selected, &AgentAnswer::Option(index));
            }
            InboxCommand::OpenShell => {
                if let Some(NeedsYouRow::Agent(agent)) = selected
                    && let Some(directory) = agent.working_directory.clone()
                {
                    self.agents.inbox.open = false;
                    let session = agent_tab_session(agent.session.clone());
                    self.start_scratch(
                        session.host().cloned(),
                        Some(session),
                        ScratchFolder::Chosen(directory),
                    );
                }
            }
            InboxCommand::Activate { activation_token } => match selected.cloned() {
                Some(NeedsYouRow::Agent(agent)) => {
                    self.agents.inbox.open = false;
                    self.open_agent_session(agent.session);
                }
                Some(NeedsYouRow::Item(item)) => {
                    self.agents.inbox.open = false;
                    self.reveal_app_item(&item.key, item.link, activation_token);
                }
                None => {}
            },
        }
        self.peek_inbox_selection();
    }

    /// Shows the session of the agent that needs the owner longest, or with the agent shown
    /// already, moves it to the back of the line and shows the next, as [`super::jumps`]
    /// decides; does nothing while no agent needs the owner. A tab still attaching shows its
    /// session. A shown catalog editor gives way first.
    pub fn jump_to_waiting_agent(&mut self) {
        if self.closing || !self.offers_agents_inbox() {
            return;
        }
        let waiting: Vec<WaitingAgent> = {
            let reviews = self.agents.projected_reviews();
            let zones = ThreadZones::new(
                &self.agents.snapshot,
                self.agents.threads.as_ref(),
                &reviews,
            );
            zones
                .needs_owner
                .iter()
                .map(|agent| WaitingAgent {
                    key: agent.key(),
                    revision: agent.status.activity_revision,
                    session: agent_tab_session(agent.session()),
                })
                .collect()
        };
        if !waiting.is_empty() && self.leave_catalog_editor(Leave::WaitingAgent) {
            return;
        }
        let shown = self
            .tabs
            .shown_in_row()
            .and_then(|id| self.tabs.session(id))
            .filter(|_| self.window_visible)
            .map(|tab| tab.session().clone());
        let Some(session) = self.agents.jumps.land(&waiting, shown.as_ref()) else {
            tracing::info!("jumped to a waiting agent while none waits");
            return;
        };
        self.agents.inbox.open = false;
        self.open_agent_session(session);
    }

    /// Closes the sheet once nothing needs the owner, and reads the selected agent's pane again
    /// when its wait changed.
    pub(in crate::window_shell) fn settle_agents_inbox(&mut self) {
        if !self.capabilities.agents_inbox || !self.agents.inbox.open {
            return;
        }
        if self.agents.needs_you(current_agent_time()).is_empty() {
            self.agents.inbox.open = false;
            return;
        }
        self.peek_inbox_selection();
    }

    /// Whether the window offers the inbox now: the server it answers through must be usable.
    pub(super) fn offers_agents_inbox(&self) -> bool {
        self.capabilities.agents_inbox && !self.server_lost()
    }

    /// The needs-you rows, each with its project's appearance.
    fn inbox_rows(&self, now: AgentTime) -> Vec<NeedsYouRow> {
        self.agents
            .needs_you(now)
            .into_iter()
            .map(|row| self.with_appearance(row))
            .collect()
    }

    /// `row` with its project's icon and color, as its tab or the latest catalog says.
    fn with_appearance(&self, mut row: NeedsYouRow) -> NeedsYouRow {
        match &mut row {
            NeedsYouRow::Agent(agent) => {
                agent.project = self.session_appearance(&agent.session);
            }
            NeedsYouRow::Item(item) => {
                item.appearance = item
                    .project
                    .as_ref()
                    .map_or_else(ProjectAppearance::default, |project| {
                        self.project_appearance(project)
                    });
            }
        }
        row
    }

    /// The selected row's index: the remembered row, else the first.
    fn inbox_selected(&self, rows: &[NeedsYouRow]) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        self.agents
            .inbox
            .selected
            .as_ref()
            .and_then(|key| {
                rows.iter()
                    .position(|row| InboxRowKey::from_row(row) == *key)
            })
            .or(Some(0))
    }

    /// Answers the selected agent with `answer`, when its row offers it.
    fn answer_inbox_row(&mut self, selected: Option<&NeedsYouRow>, answer: &AgentAnswer) {
        let Some(NeedsYouRow::Agent(agent)) = selected else {
            return;
        };
        let offered = agent
            .ask
            .as_ref()
            .is_some_and(|ask| ask.answers.iter().any(|choice| choice.answer == *answer));
        if offered {
            let (key, revision) = (agent.key.clone(), agent.revision);
            self.answer_agent(&key, revision, answer.clone());
        }
    }

    /// Reads the last lines of the selected agent's pane, unless the panel holds them for its
    /// current wait.
    fn peek_inbox_selection(&mut self) {
        if !self.agents.inbox.open {
            return;
        }
        let rows = self.agents.needs_you(current_agent_time());
        let Some(NeedsYouRow::Agent(agent)) =
            self.inbox_selected(&rows).and_then(|index| rows.get(index))
        else {
            return;
        };
        let Some(pane) = self
            .agents
            .snapshot
            .hosted_agents()
            .find(|hosted| hosted.key() == agent.key)
            .map(|hosted| hosted.status.pane)
        else {
            return;
        };
        let (key, revision, session) = (agent.key.clone(), agent.revision, agent.session.clone());
        self.send_agent_request(|agents| agents.peek(&key, revision, session, pane));
    }
}

/// The sheet's keys, which its footer lists whichever row is selected.
#[must_use]
pub fn sheet_keys() -> Vec<FooterHint> {
    [
        ("↑ ↓", "select"),
        ("A", "allow"),
        ("D", "deny"),
        ("1–9", "answer"),
        ("R", "retry"),
        ("Enter", "open session"),
        ("Esc", "close"),
    ]
    .into_iter()
    .map(|(keys, label)| FooterHint {
        keys,
        label: label.to_owned(),
    })
    .collect()
}

#[cfg(test)]
mod tests;
