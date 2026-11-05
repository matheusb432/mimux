//! A session as Clawd, his menu, and his dashboard read it: what one agent the server reports is
//! doing, reduced to what the pet animates.

use std::time::SystemTime;

use mimux_models::{
    HostSession,
    agents::{AgentConversationId, AgentHarness, AgentKey, AgentThreadKey, ClaudeHome},
};

use crate::question::PendingQuestion;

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

    pub fn parse(text: &str) -> Option<Self> {
        Self::agent_of(text).map(|agent| Self::from_agent(&agent))
    }

    /// The agent the id names.
    pub fn agent(&self) -> Option<AgentKey> {
        Self::agent_of(&self.0)
    }

    fn agent_of(text: &str) -> Option<AgentKey> {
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

    pub fn as_str(&self) -> &str {
        &self.0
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
    /// The question the session waits on that the desk can answer.
    pub question: Option<PendingQuestion>,
    /// The multiplexer session the agent runs in, on its host.
    pub session: HostSession,
    /// The session's Mimux session, after its host for another host's agent.
    pub session_label: String,
    pub session_title: Option<String>,
    pub cache: Option<PromptCache>,
    /// The session's agents still at work, background ones included, which outlive its turn.
    pub live_agent_count: u32,
    /// The Claude home the session runs under, as its `CLAUDE_CONFIG_DIR` names it; `None` for
    /// the default home and for Codex.
    pub claude_home: Option<ClaudeHome>,
    pub harness: AgentHarness,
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
            question: None,
            session: HostSession::from_key(TEST_SESSION_KEY).unwrap(),
            session_label: String::new(),
            session_title: None,
            cache: None,
            live_agent_count: 0,
            claude_home: None,
            harness: AgentHarness::ClaudeCode,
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

/// A report from the JSON the Claude Code mod wrote, which the pet's tests still describe sessions
/// in. A question's `revision` defaults to 1.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, reason = "test fixtures")]
pub fn test_report(json: &serde_json::Value) -> Report {
    use std::time::{Duration, UNIX_EPOCH};

    use crate::question::{Question, QuestionOption};

    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    let work = |name: &str| match name {
        "typing" => WorkKind::Typing,
        "reading" => WorkKind::Reading,
        "studying" => WorkKind::Studying,
        "hammering" => WorkKind::Hammering,
        "surfing" => WorkKind::Surfing,
        "delegating" => WorkKind::Delegating,
        "asking" => WorkKind::Asking,
        other => panic!("unknown work {other}"),
    };
    let activity = match json["activity"]["kind"].as_str().unwrap() {
        "idle" => Activity::Idle,
        "thinking" => Activity::Thinking,
        "answering" => Activity::Answering,
        "working" => Activity::Working {
            work: work(json["activity"]["work"].as_str().unwrap()),
        },
        other => panic!("unknown activity {other}"),
    };
    let ended_turn = json["endedTurn"].as_object().map(|ended| EndedTurn {
        serial: ended["serial"].as_u64().unwrap(),
        ending: match ended["ending"].as_str().unwrap() {
            "answer" => TurnEnding::Answer,
            "aborted" => TurnEnding::Aborted,
            "refusal" | "error" => TurnEnding::Error,
            other => panic!("unknown ending {other}"),
        },
    });
    let question = json["question"].as_object().and_then(|question| {
        let questions = question["questions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|asked| Question {
                question: text(&asked["question"]),
                header: text(&asked["header"]),
                multi_select: asked["multiSelect"].as_bool().unwrap_or_default(),
                options: asked["options"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|option| QuestionOption {
                        label: text(&option["label"]),
                        description: text(&option["description"]),
                    })
                    .collect(),
            })
            .collect();
        PendingQuestion::try_new(
            mimux_models::agents::AgentActivityRevision::new(
                question
                    .get("revision")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(1),
            ),
            text(&question["sessionLabel"]),
            questions,
        )
    });
    let cache = json["cache"].as_object().map(|cache| PromptCache {
        ttl: match cache["ttl"].as_str().unwrap() {
            "5m" => CacheTtl::FiveMinutes,
            "1h" => CacheTtl::OneHour,
            other => panic!("unknown ttl {other}"),
        },
        expires_at: UNIX_EPOCH + Duration::from_millis(cache["expiresAtMs"].as_u64().unwrap()),
        context_tokens: cache
            .get("contextTokens")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or_default(),
    });
    Report {
        activity,
        prompt_serial: json["promptSerial"].as_u64().unwrap_or_default(),
        ended_turn,
        question,
        session: HostSession::from_key(json["session"].as_str().unwrap_or(TEST_SESSION_KEY))
            .unwrap(),
        session_label: text(&json["sessionLabel"]),
        session_title: json["sessionTitle"].as_str().map(str::to_owned),
        cache,
        live_agent_count: json["liveAgentCount"]
            .as_u64()
            .map_or(0, |count| u32::try_from(count).unwrap()),
        claude_home: json["claudeHome"]
            .as_str()
            .and_then(|home| ClaudeHome::try_new(home.to_owned()).ok()),
        harness: AgentHarness::ClaudeCode,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::RemoteHost;

    use super::*;

    #[test]
    fn session_ids_name_the_agents_harness_and_host_and_read_back_as_their_agent() {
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
            assert_eq!(id.as_str(), text);
            assert_eq!(SessionId::parse(text).and_then(|id| id.agent()), Some(key));
        }
    }
}
