//! Continues a turn that failed for a reason that passes on its own, a bounded number of times
//! with growing waits.

use std::time::Duration;

use super::{AgentRecord, AgentRegistry};
use crate::agents::{AgentActivityRevision, AgentEvent, AgentHarness, AgentThreadKey, AgentTime};

/// Bounds the continues one turn takes after transient failures; the failure after the last one
/// raises attention.
pub const AGENT_TURN_CONTINUES_MAX: u8 = 4;
/// The wait before a turn's first continue.
const AGENT_CONTINUE_WAIT_FIRST: Duration = Duration::from_secs(15);
/// Each later continue waits this many times as long as the one before.
const AGENT_CONTINUE_WAIT_GROWTH: u32 = 4;

/// The wait before the continue that follows `sent` earlier ones.
fn continue_wait(sent: u8) -> Duration {
    AGENT_CONTINUE_WAIT_FIRST * AGENT_CONTINUE_WAIT_GROWTH.pow(u32::from(sent))
}

/// The continues this host typed into an agent's turn since its owner last prompted it or a turn
/// finished.
#[derive(Clone, Debug, Default)]
pub(super) struct AgentTurnContinues {
    sent: u8,
    /// When the next continue is due, while the failed turn waits on one.
    pub(super) due_at: Option<AgentTime>,
    /// Whether the prompt a continue submits has yet to report, so its start is not the owner's.
    prompt_pending: bool,
    /// Whether a taken continue is being typed, until the turn moves or it is abandoned.
    typing: bool,
}

impl AgentTurnContinues {
    pub(super) const fn is_retrying(&self) -> bool {
        self.due_at.is_some() || self.typing
    }

    /// Ends the retry of a turn that moved on.
    pub(super) const fn settle(&mut self) {
        self.due_at = None;
        self.typing = false;
    }
}

/// A continue due for a failed turn, which answers the activity revision it names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentContinue {
    pub thread: AgentThreadKey,
    pub revision: AgentActivityRevision,
    /// Counted from one.
    pub attempt: u8,
}

/// What a report's event does to a turn's continues.
#[derive(Clone, Copy, Debug)]
pub(super) enum AgentTurnMove {
    Prompted,
    Finished,
    Failed { transient: bool },
}

impl AgentTurnMove {
    pub(super) fn from_event(event: &AgentEvent) -> Option<Self> {
        match event {
            AgentEvent::PromptSubmitted => Some(Self::Prompted),
            AgentEvent::TurnStopped { .. } => Some(Self::Finished),
            AgentEvent::TurnFailed(failure) => Some(Self::Failed {
                transient: failure.is_transient(),
            }),
            _ => None,
        }
    }
}

impl AgentRecord {
    /// Follows a turn's move, after the record applied the event that made it, for an agent of
    /// `harness`. Returns whether a continue will retry the turn it failed.
    pub(super) fn follow_continues(
        &mut self,
        turn_move: AgentTurnMove,
        harness: AgentHarness,
        at: AgentTime,
    ) -> bool {
        let continues = &mut self.continues;
        match turn_move {
            AgentTurnMove::Prompted => {
                if !std::mem::take(&mut continues.prompt_pending) {
                    continues.sent = 0;
                }
                false
            }
            AgentTurnMove::Finished => {
                *continues = AgentTurnContinues::default();
                false
            }
            AgentTurnMove::Failed { transient } => {
                continues.prompt_pending = false;
                continues.typing = false;
                // A continue types Claude Code's prompt, which Codex's does not read alike.
                let continuing = transient
                    && harness == AgentHarness::ClaudeCode
                    && continues.sent < AGENT_TURN_CONTINUES_MAX;
                continues.due_at =
                    continuing.then(|| at.saturating_add(continue_wait(continues.sent)));
                continuing
            }
        }
    }
}

impl AgentRegistry {
    /// Takes the continues due by `now`, counting each as sent.
    pub fn take_due_continues(&mut self, now: AgentTime) -> Vec<AgentContinue> {
        self.agents
            .iter_mut()
            .filter_map(|(thread, record)| {
                let revision = record.revision();
                let continues = &mut record.continues;
                if continues.due_at.is_none_or(|due_at| due_at > now) {
                    return None;
                }
                continues.due_at = None;
                continues.sent = continues.sent.saturating_add(1);
                continues.prompt_pending = true;
                continues.typing = true;
                Some(AgentContinue {
                    thread: thread.clone(),
                    revision,
                    attempt: continues.sent,
                })
            })
            .collect()
    }

    /// Leaves the failed turn a taken continue could not reach to its owner. Returns whether that
    /// turn is still the failed one.
    pub fn abandon_continue(
        &mut self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
    ) -> bool {
        let Some(record) = self.agents.get_mut(thread) else {
            return false;
        };
        if record.revision() != revision {
            return false;
        }
        record.continues.settle();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_fourfold_from_fifteen_seconds() {
        let waits: Vec<_> = (0..AGENT_TURN_CONTINUES_MAX)
            .map(|sent| continue_wait(sent).as_secs())
            .collect();
        assert_eq!(waits, [15, 60, 240, 960]);
    }
}
