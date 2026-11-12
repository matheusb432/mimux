//! A session as Clawd and his menu read it: what one agent the server reports is
//! doing, reduced to what the pet animates.

use std::time::SystemTime;

use mimux_models::{
    HostSession,
    agents::{AgentHarness, AgentKey},
};

/// Names one agent across the pet's processes: its conversation on this machine, or
/// `<host>/<conversation>` on a configured host, with `codex:` before a Codex conversation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

const HOST_SEPARATOR: char = '/';
const CODEX_PREFIX: &str = "codex:";

impl SessionId {
    pub fn from_agent(agent: &AgentKey) -> Self {
        let harness = match agent.thread.harness {
            AgentHarness::ClaudeCode => "",
            AgentHarness::Codex => CODEX_PREFIX,
        };
        let conversation = &agent.thread.conversation;
        match &agent.host {
            Some(host) => Self(format!("{host}{HOST_SEPARATOR}{harness}{conversation}")),
            None => Self(format!("{harness}{conversation}")),
        }
    }

    #[cfg(test)]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub fn parse(text: &str) -> Option<Self> {
        Self::agent_of(text).map(|agent| Self::from_agent(&agent))
    }

    #[cfg(test)]
    fn agent_of(text: &str) -> Option<AgentKey> {
        use mimux_models::agents::{AgentConversationId, AgentThreadKey};

        let (host, conversation) = match text.split_once(HOST_SEPARATOR) {
            Some((host, conversation)) => (
                Some(mimux_models::RemoteHost::try_new(host.to_owned()).ok()?),
                conversation,
            ),
            None => (None, text),
        };
        let (harness, conversation) = match conversation.strip_prefix(CODEX_PREFIX) {
            Some(conversation) => (AgentHarness::Codex, conversation),
            None => (AgentHarness::ClaudeCode, conversation),
        };
        Some(AgentKey {
            host,
            thread: AgentThreadKey {
                harness,
                conversation: AgentConversationId::try_new(conversation.to_owned()).ok()?,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkKind {
    Typing,
    Reading,
    Studying,
    Hammering,
    Surfing,
    Delegating,
    Asking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Thinking,
    Answering,
    Working { work: WorkKind },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEnding {
    Answer,
    Aborted,
    Error,
}

/// A serial turns a one-off event into state: the stage reacts once per new serial, however many
/// times it reads the same report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedTurn {
    pub serial: u64,
    pub ending: TurnEnding,
}

/// How long the prompt cache keeps an entry after the request that last used it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheTtl {
    FiveMinutes,
    OneHour,
}

/// The session's prompt cache once a main-thread response used it: its lifetime, when it goes
/// cold, and how much context it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromptCache {
    pub ttl: CacheTtl,
    pub expires_at: SystemTime,
    pub context_tokens: u64,
}

/// Every session's report merged into what Clawd acts out: the busiest activity, and serials that
/// grow once for each prompt and each ended turn in any session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrowdReport {
    pub activity: Activity,
    pub prompt_serial: u64,
    pub ended_turn: Option<EndedTurn>,
}

#[cfg(test)]
impl CrowdReport {
    pub const IDLE: Self = Self {
        activity: Activity::Idle,
        prompt_serial: 0,
        ended_turn: None,
    };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub activity: Activity,
    pub prompt_serial: u64,
    pub ended_turn: Option<EndedTurn>,
    /// The multiplexer session the agent runs in, on its host.
    pub session: HostSession,
    pub cache: Option<PromptCache>,
    /// The session's agents still at work, background ones included, which outlive its turn.
    pub live_agent_count: u32,
}

impl Report {
    /// A session that reported nothing yet, which tests build their reports from.
    #[cfg(test)]
    #[allow(clippy::unwrap_used, reason = "a valid session name")]
    pub fn idle() -> Self {
        Self {
            activity: Activity::Idle,
            prompt_serial: 0,
            ended_turn: None,
            session: HostSession::from_key(TEST_SESSION_KEY).unwrap(),
            cache: None,
            live_agent_count: 0,
        }
    }

    /// What the session is doing as the desk shows it: a main thread idle while its agents work
    /// is delegating to them. `activity` stays the main thread's own, which tells when its turn
    /// finished.
    pub fn activity_shown(&self) -> Activity {
        if self.activity == Activity::Idle && self.live_agent_count > 0 {
            Activity::Working {
                work: WorkKind::Delegating,
            }
        } else {
            self.activity
        }
    }
}

/// The session of a test report that names none.
#[cfg(test)]
const TEST_SESSION_KEY: &str = "garden";

#[cfg(test)]
mod tests {
    use mimux_models::{
        RemoteHost,
        agents::{AgentConversationId, AgentThreadKey},
    };

    use super::*;

    #[test]
    fn session_ids_name_the_agents_harness_and_host() {
        let agent = |host: Option<&str>, harness| AgentKey {
            host: host.map(|host| RemoteHost::try_new(host.to_owned()).unwrap()),
            thread: AgentThreadKey {
                harness,
                conversation: AgentConversationId::try_new("3f9c2a1e-garden".to_owned()).unwrap(),
            },
        };
        for (key, text) in [
            (agent(None, AgentHarness::ClaudeCode), "3f9c2a1e-garden"),
            (
                agent(Some("gus"), AgentHarness::Codex),
                "gus/codex:3f9c2a1e-garden",
            ),
        ] {
            let id = SessionId::from_agent(&key);
            assert_eq!(id.0, text);
        }
    }
}
