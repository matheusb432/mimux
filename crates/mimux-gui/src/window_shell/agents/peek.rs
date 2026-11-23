//! A look at the last lines of a waiting agent's pane, read without attaching its session, which
//! the quake's inbox shows beside the agent's question or pending call.

use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentKey},
    terminal_activity::TerminalPaneId,
};

use super::{AgentOutcome, AgentRequest, AgentRequestKind, AgentsPanel, requests::Pending};

/// What the panel read of one agent's pane, for the activity it showed.
#[derive(Clone, Debug)]
pub(super) struct Peek {
    key: AgentKey,
    revision: AgentActivityRevision,
    screen: PeekScreen,
}

/// The pane's last lines, as far as their reading went.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PeekScreen {
    Reading,
    /// Each line ends in a newline; empty when the pane shows nothing.
    Read(String),
    /// Why the lines could not be read.
    Failed(String),
}

impl AgentsPanel {
    /// Reads the last lines of `pane` in `session`, where the agent at `key` showed `revision`;
    /// `None` while the panel holds or reads that agent's lines at that revision.
    pub(in crate::window_shell) fn peek(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        session: HostSession,
        pane: TerminalPaneId,
    ) -> Option<AgentRequest> {
        if self
            .peek
            .as_ref()
            .is_some_and(|peek| peek.key == *key && peek.revision == revision)
        {
            return None;
        }
        let screen = match self.peek.take() {
            // The lines read at the agent's earlier activity stay until the new ones arrive.
            Some(peek) if peek.key == *key => peek.screen,
            Some(_) | None => PeekScreen::Reading,
        };
        self.peek = Some(Peek {
            key: key.clone(),
            revision,
            screen,
        });
        Some(self.request(
            Pending::Peek(key.clone()),
            AgentRequestKind::Peek { session, pane },
        ))
    }

    /// What the panel read of `key`'s pane, if it read or reads it.
    #[must_use]
    pub fn peeked(&self, key: &AgentKey) -> Option<&PeekScreen> {
        self.peek
            .as_ref()
            .filter(|peek| peek.key == *key)
            .map(|peek| &peek.screen)
    }

    /// Lands a peek's reply on the agent it read, unless the panel moved on to another agent.
    pub(super) fn land_peek(&mut self, key: &AgentKey, outcome: AgentOutcome) {
        let Some(peek) = self.peek.as_mut().filter(|peek| peek.key == *key) else {
            return;
        };
        peek.screen = match outcome {
            AgentOutcome::Peeked(lines) => PeekScreen::Read(lines),
            AgentOutcome::Failed(message) => PeekScreen::Failed(message),
            AgentOutcome::Done
            | AgentOutcome::Resumed(_)
            | AgentOutcome::RevealFailed(_)
            | AgentOutcome::OutsideEveryProject
            | AgentOutcome::Pushed(_)
            | AgentOutcome::PushedAll(_)
            | AgentOutcome::ClosedFound { .. } => return,
        };
    }
}
