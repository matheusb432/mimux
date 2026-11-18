//! The jump to a waiting agent: it lands on the agent that has needed the owner longest, and
//! pressed while that agent's session shows already, whether the jump, the inbox, or a tab click
//! showed it, it moves the agent to the back of the line and lands on the next. An agent stays at
//! the back until its wait changes, and only this window remembers it there.

use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentKey},
};

/// Bounds the agents waiting at the back of the line, as when the owner defers many in turn.
const DEFERRED_AGENTS_MAX: usize = 64;

/// One agent that needs the owner, as the jump weighs it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct WaitingAgent {
    pub(super) key: AgentKey,
    /// Changes whenever the agent's wait does.
    pub(super) revision: AgentActivityRevision,
    /// The session of the tab that shows the agent.
    pub(super) session: HostSession,
}

impl WaitingAgent {
    fn wait(&self) -> (&AgentKey, AgentActivityRevision) {
        (&self.key, self.revision)
    }
}

/// Where the last jump landed and the agents moved to the back of the line, each at the wait it
/// showed then.
#[derive(Debug, Default)]
pub(super) struct AgentJumps {
    landed: Option<(AgentKey, AgentActivityRevision)>,
    /// Earliest deferred first.
    deferred: Vec<(AgentKey, AgentActivityRevision)>,
}

impl AgentJumps {
    /// The session of the agent the jump lands on among `waiting`, which holds the agents that
    /// need the owner in the shared urgency order, while the window shows `shown`. When `shown`
    /// shows the last landed agent, still in the same wait, or else the agent the jump would land
    /// on, that agent moves to the back first.
    pub(super) fn land(
        &mut self,
        waiting: &[WaitingAgent],
        shown: Option<&HostSession>,
    ) -> Option<HostSession> {
        self.deferred
            .retain(|(key, revision)| waiting.iter().any(|agent| agent.wait() == (key, *revision)));
        let on_screen = |agent: &&WaitingAgent| Some(&agent.session) == shown;
        let landed_shown = self.landed.take().and_then(|(key, revision)| {
            waiting
                .iter()
                .filter(on_screen)
                .find(|agent| agent.wait() == (&key, revision))
        });
        if let Some(agent) = landed_shown.or_else(|| self.leading(waiting).filter(on_screen)) {
            let (key, revision) = (agent.key.clone(), agent.revision);
            self.deferred.retain(|(deferred, _)| *deferred != key);
            if self.deferred.len() == DEFERRED_AGENTS_MAX {
                self.deferred.remove(0);
            }
            self.deferred.push((key, revision));
        }
        let next = self.leading(waiting).or_else(|| {
            self.deferred.iter().find_map(|(key, revision)| {
                waiting
                    .iter()
                    .find(|agent| agent.wait() == (key, *revision))
            })
        })?;
        self.landed = Some((next.key.clone(), next.revision));
        Some(next.session.clone())
    }

    /// The first of `waiting` that is not at the back of the line.
    fn leading<'a>(&self, waiting: &'a [WaitingAgent]) -> Option<&'a WaitingAgent> {
        waiting.iter().find(|agent| {
            !self
                .deferred
                .iter()
                .any(|(key, revision)| agent.wait() == (key, *revision))
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{AgentConversationId, AgentHarness, AgentThreadKey},
    };

    use super::*;

    fn agent(name: &str, revision: u64) -> WaitingAgent {
        WaitingAgent {
            key: AgentKey {
                host: None,
                thread: AgentThreadKey {
                    harness: AgentHarness::ClaudeCode,
                    conversation: AgentConversationId::try_new(format!("conversation-{name}"))
                        .unwrap(),
                },
            },
            revision: AgentActivityRevision::new(revision),
            session: HostSession::local(SessionName::try_new(name.to_owned()).unwrap()),
        }
    }

    fn landed(jumps: &mut AgentJumps, waiting: &[WaitingAgent], shown: Option<&str>) -> String {
        let shown = shown.map(|name| agent(name, 0).session);
        jumps
            .land(waiting, shown.as_ref())
            .map_or_else(String::new, |session| session.key())
    }

    #[test]
    fn a_jump_lands_on_the_longest_waiting_and_again_on_it_until_it_shows() {
        let waiting = [agent("atlas", 1), agent("quill", 1)];
        let mut jumps = AgentJumps::default();
        assert_eq!(landed(&mut jumps, &waiting, None), "atlas");
        assert_eq!(
            landed(&mut jumps, &waiting, Some("quill")),
            "atlas",
            "atlas did not show, so it keeps the lead"
        );
        assert_eq!(landed(&mut jumps, &[], Some("atlas")), "");
    }

    #[test]
    fn jumping_again_while_the_agent_shows_moves_it_to_the_back_of_the_line() {
        let waiting = [agent("atlas", 1), agent("quill", 1), agent("ember", 1)];
        let mut jumps = AgentJumps::default();
        assert_eq!(landed(&mut jumps, &waiting, None), "atlas");
        assert_eq!(landed(&mut jumps, &waiting, Some("atlas")), "quill");
        assert_eq!(landed(&mut jumps, &waiting, Some("quill")), "ember");
        assert_eq!(
            landed(&mut jumps, &waiting, Some("ember")),
            "atlas",
            "the earliest deferred leads once every agent was deferred"
        );
        assert_eq!(landed(&mut jumps, &waiting, Some("atlas")), "quill");
    }

    #[test]
    fn a_deferred_agent_returns_to_its_place_once_its_wait_changes() {
        let mut jumps = AgentJumps::default();
        let waiting = [agent("atlas", 1), agent("quill", 1)];
        assert_eq!(landed(&mut jumps, &waiting, None), "atlas");
        assert_eq!(landed(&mut jumps, &waiting, Some("atlas")), "quill");
        let asked_again = [agent("atlas", 2), agent("quill", 1)];
        assert_eq!(
            landed(&mut jumps, &asked_again, Some("ember")),
            "atlas",
            "atlas waits on something new"
        );
    }

    #[test]
    fn the_jump_defers_the_leading_agent_that_the_owner_showed_another_way() {
        let waiting = [agent("atlas", 1), agent("quill", 1)];
        let mut jumps = AgentJumps::default();
        assert_eq!(
            landed(&mut jumps, &waiting, Some("atlas")),
            "quill",
            "the owner showed atlas from the inbox or its tab"
        );
        assert_eq!(
            landed(&mut jumps, &waiting, Some("ember")),
            "quill",
            "atlas stays at the back"
        );
    }

    #[test]
    fn a_lone_waiting_agent_stays_where_the_jump_lands() {
        let waiting = [agent("atlas", 1)];
        let mut jumps = AgentJumps::default();
        assert_eq!(landed(&mut jumps, &waiting, None), "atlas");
        assert_eq!(landed(&mut jumps, &waiting, Some("atlas")), "atlas");
    }
}
