//! A look at the last lines of a waiting agent's pane, read without attaching its session, which
//! the quake's inbox shows beside the agent's question or pending call.

use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentKey},
    terminal_activity::TerminalPaneId,
};

use super::{
    AgentOutcome, AgentRequest, AgentRequestId, AgentRequestKind, AgentsPanel, requests::Pending,
};

/// What the panel read of one agent's pane, for the activity it showed.
#[derive(Clone, Debug)]
pub(super) struct Peek {
    key: AgentKey,
    revision: AgentActivityRevision,
    /// The latest reading, whose reply alone lands, since an earlier one may answer after it.
    reading: AgentRequestId,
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
        let request = self.request(Pending::Peek, AgentRequestKind::Peek { session, pane });
        self.peek = Some(Peek {
            key: key.clone(),
            revision,
            reading: request.id,
            screen,
        });
        Some(request)
    }

    /// What the panel read of `key`'s pane, if it read or reads it.
    #[must_use]
    pub fn peeked(&self, key: &AgentKey) -> Option<&PeekScreen> {
        self.peek
            .as_ref()
            .filter(|peek| peek.key == *key)
            .map(|peek| &peek.screen)
    }

    /// Lands the reply to the peek asked as `id`, unless a later peek replaced it.
    pub(super) fn land_peek(&mut self, id: AgentRequestId, outcome: AgentOutcome) {
        let Some(peek) = self.peek.as_mut().filter(|peek| peek.reading == id) else {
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

#[cfg(test)]
mod tests {
    use mimux_models::agents::{AgentConversationId, AgentHarness, AgentThreadKey, AgentTime};

    use super::*;
    use crate::{test_fixtures::local, window_shell::agents::AgentReply};

    fn key() -> AgentKey {
        AgentKey {
            host: None,
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation-atlas".to_owned())
                    .unwrap(),
            },
        }
    }

    fn peek_at(panel: &mut AgentsPanel, revision: u64) -> AgentRequestId {
        panel
            .peek(
                &key(),
                AgentActivityRevision::new(revision),
                local("atlas"),
                TerminalPaneId::new(1),
            )
            .unwrap()
            .id
    }

    fn land(panel: &mut AgentsPanel, id: AgentRequestId, lines: &str) {
        let outcome = AgentOutcome::Peeked(lines.to_owned());
        panel.reply(AgentReply { id, outcome }, AgentTime::from_unix_micros(0));
    }

    #[test]
    fn an_earlier_peek_answering_late_leaves_the_later_lines() {
        let mut panel = AgentsPanel::default();
        let first = peek_at(&mut panel, 1);
        let second = peek_at(&mut panel, 2);
        land(&mut panel, second, "asked again\n");
        land(&mut panel, first, "asked first\n");
        assert_eq!(
            panel.peeked(&key()),
            Some(&PeekScreen::Read("asked again\n".to_owned()))
        );
    }

    #[test]
    fn lines_read_at_an_earlier_wait_stay_until_the_new_ones_land() {
        let mut panel = AgentsPanel::default();
        let first = peek_at(&mut panel, 1);
        land(&mut panel, first, "asked first\n");
        let second = peek_at(&mut panel, 2);
        assert_eq!(
            panel.peeked(&key()),
            Some(&PeekScreen::Read("asked first\n".to_owned()))
        );
        land(&mut panel, second, "asked again\n");
        assert_eq!(
            panel.peeked(&key()),
            Some(&PeekScreen::Read("asked again\n".to_owned()))
        );
    }
}
