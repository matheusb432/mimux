//! What a window with the needs-you inbox, the quake, publishes for the desktop: the agents in
//! its inbox, which Mimux Shell counts in GNOME's top bar, notifies about, and glows for, and the
//! answers and jumps the desktop asks for. Each entry names its agent's thread and the revision of
//! its wait, so an answer meant for an earlier wait is refused.

use mimux_models::{
    HostSession,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentHarness, AgentKey, AgentTime, SessionMark,
        thread_zones::ThreadZones,
    },
};

use super::{AgentAnswerChoice, AgentState, app_items::NeedsYouRow, current_agent_time};
use crate::window_shell::WindowShell;

/// Bounds the identifier a desktop request names, past any a thread key yields.
const DESK_ATTENTION_ID_BYTES_MAX: usize = 1024;

/// Names an entry's agent thread across updates.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DeskAttentionId(String);

impl DeskAttentionId {
    #[must_use]
    pub fn from_key(key: &AgentKey) -> Self {
        let host = key.host.as_ref().map_or("", AsRef::as_ref);
        Self(format!(
            "{host}/{}/{}",
            key.thread.harness.command(),
            key.thread.conversation
        ))
    }

    /// The identifier a desktop request names; `None` when it is longer than any entry's.
    #[must_use]
    pub fn from_request(raw: String) -> Option<Self> {
        (raw.len() <= DESK_ATTENTION_ID_BYTES_MAX).then_some(Self(raw))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What an entry's agent waits on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeskAttentionKind {
    /// Permission to run a call.
    Permission,
    /// A question, or anything else only an answer ends.
    Question,
    /// Its turn failed.
    Failed,
}

/// One agent that needs the owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeskAttentionEntry {
    pub id: DeskAttentionId,
    pub revision: AgentActivityRevision,
    pub session: HostSession,
    pub harness: AgentHarness,
    pub title: String,
    pub kind: DeskAttentionKind,
    /// The pending command, question, or error; for a question whose answer was typed into its
    /// still open dialog, that it waits to be finished in its terminal.
    pub detail: String,
    /// When the agent started needing the owner.
    pub since: AgentTime,
    /// The answers the inbox offers; none when only its session can answer.
    pub answers: Vec<AgentAnswerChoice>,
    /// Whether the window shows the agent's session on screen now.
    pub shown: bool,
}

/// The agents that need the owner, in the inbox's order, and the most urgent mark among them. The
/// default is unavailable.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DeskAttention {
    /// Absent while no agent needs the owner.
    pub mark: Option<SessionMark>,
    pub entries: Vec<DeskAttentionEntry>,
    /// Whether the window reaches its server and heard its agents, so the entries are all that
    /// wait; while it does not, it lists none.
    pub available: bool,
}

/// Why the window did not do what the desktop asked of an entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DeskAttentionRefusal {
    #[error("no agent with that id needs the owner")]
    Absent,
    #[error("the agent's wait changed since that request was made")]
    Stale,
    #[error("the agent's inbox row does not offer that answer")]
    NotOffered,
    #[error("the window cannot reach its server or is closing")]
    Unavailable,
}

impl WindowShell {
    /// The agents in the window's inbox; empty when the window offers none, and unavailable while
    /// it cannot reach its server or has not heard its agents yet.
    #[must_use]
    pub fn desk_attention(&self) -> DeskAttention {
        let available = !self.server_lost() && self.agents.observed();
        if !available || !self.offers_agents_inbox() {
            return DeskAttention {
                available,
                ..DeskAttention::default()
            };
        }
        let since: Vec<(AgentKey, AgentTime)> = {
            let reviews = self.agents.projected_reviews();
            let zones = ThreadZones::new(
                &self.agents.snapshot,
                self.agents.threads.as_ref(),
                &reviews,
            );
            zones
                .needs_owner
                .iter()
                .map(|agent| (agent.key(), agent.since()))
                .collect()
        };
        let shown = self.shown_session_on_screen();
        let entries: Vec<DeskAttentionEntry> = self
            .agents
            .needs_you(current_agent_time())
            .into_iter()
            .filter_map(|row| match row {
                NeedsYouRow::Agent(agent) => Some(agent),
                NeedsYouRow::Item(_) => None,
            })
            .filter_map(|agent| {
                let (_, since) = since.iter().find(|(key, _)| *key == agent.key)?;
                let ask = agent.ask.unwrap_or_else(|| super::AgentAskView {
                    detail: String::new(),
                    detail_is_command: false,
                    answers: Vec::new(),
                    answer_typed: false,
                    notice: None,
                    answering: false,
                });
                let kind = if agent.state == AgentState::Errored {
                    DeskAttentionKind::Failed
                } else if ask.detail_is_command {
                    DeskAttentionKind::Permission
                } else {
                    DeskAttentionKind::Question
                };
                Some(DeskAttentionEntry {
                    id: DeskAttentionId::from_key(&agent.key),
                    revision: agent.revision,
                    shown: shown.as_ref() == Some(&super::agent_tab_session(agent.session.clone())),
                    session: agent.session,
                    harness: agent.harness,
                    title: agent.title,
                    kind,
                    detail: if ask.answer_typed {
                        format!("{}; finish it in its terminal", super::ANSWER_TYPED_NOTE)
                    } else {
                        ask.detail
                    },
                    since: *since,
                    answers: ask.answers,
                })
            })
            .collect();
        let mark = if entries.is_empty() {
            None
        } else if entries
            .iter()
            .any(|entry| entry.kind != DeskAttentionKind::Failed)
        {
            Some(SessionMark::NeedsOwner)
        } else {
            Some(SessionMark::Failed)
        };
        DeskAttention {
            mark,
            entries,
            available,
        }
    }

    /// Answers the agent `id` names with `answer`, while it still waits at `revision` and its
    /// inbox row offers that answer, through the inbox's answer path.
    pub fn answer_desk_attention(
        &mut self,
        id: &DeskAttentionId,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) -> Result<(), DeskAttentionRefusal> {
        let agent = self.desk_attention_agent(id)?;
        if agent.revision != revision {
            return Err(DeskAttentionRefusal::Stale);
        }
        let offered = agent
            .ask
            .as_ref()
            .is_some_and(|ask| ask.answers.iter().any(|choice| choice.answer == answer));
        if !offered {
            return Err(DeskAttentionRefusal::NotOffered);
        }
        self.answer_agent(&agent.key, revision, answer);
        Ok(())
    }

    /// Shows the session of the agent `id` names, as Enter on its inbox row does, and closes
    /// the sheet.
    pub fn show_desk_attention(
        &mut self,
        id: &DeskAttentionId,
    ) -> Result<(), DeskAttentionRefusal> {
        let agent = self.desk_attention_agent(id)?;
        self.agents_inbox_command(super::inbox::InboxCommand::Close);
        self.open_agent_session(agent.session);
        Ok(())
    }

    fn desk_attention_agent(
        &self,
        id: &DeskAttentionId,
    ) -> Result<super::AgentRowView, DeskAttentionRefusal> {
        if self.closing || !self.offers_agents_inbox() {
            return Err(DeskAttentionRefusal::Unavailable);
        }
        self.agents
            .needs_you(current_agent_time())
            .into_iter()
            .find_map(|row| match row {
                NeedsYouRow::Agent(agent) if DeskAttentionId::from_key(&agent.key) == *id => {
                    Some(agent)
                }
                NeedsYouRow::Agent(_) | NeedsYouRow::Item(_) => None,
            })
            .ok_or(DeskAttentionRefusal::Absent)
    }

    /// The session the shown tab holds while the window is on screen.
    fn shown_session_on_screen(&self) -> Option<HostSession> {
        self.tabs
            .shown_in_row()
            .and_then(|id| self.tabs.session(id))
            .filter(|_| self.window_visible)
            .map(|tab| tab.session().clone())
    }
}

#[cfg(test)]
mod tests;
