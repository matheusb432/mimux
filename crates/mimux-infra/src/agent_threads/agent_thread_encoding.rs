//! The encoding of a thread's durable state beyond its queried columns, which only this adapter
//! reads.

use std::collections::BTreeMap;

use anyhow::Context as _;
use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentContextTokens, AgentContextUse, AgentFailure, AgentHarness,
        AgentPending, AgentQuestion, AgentQuestions, AgentStep, AgentSubagent, AgentSubagentId,
        AgentSubagentStop, AgentSubagentType, AgentSubagents, AgentTaskId, AgentTaskIds, AgentText,
        AgentThread, AgentThreadEndReason, AgentTime, AgentToolName, AgentTurnEnding,
        AgentTypedAnswer, AgentWorkingDirectory, ClaudeHome,
    },
    terminal_activity::TerminalPaneId,
};
use serde::{Deserialize, Serialize};

pub(super) const fn encode_harness(harness: AgentHarness) -> &'static str {
    match harness {
        AgentHarness::ClaudeCode => "claude_code",
        AgentHarness::Codex => "codex",
    }
}

pub(super) fn decode_harness(raw: &str) -> anyhow::Result<AgentHarness> {
    match raw {
        "claude_code" => Ok(AgentHarness::ClaudeCode),
        "codex" => Ok(AgentHarness::Codex),
        _ => anyhow::bail!("unknown stored agent harness `{raw}`"),
    }
}

/// SQLite integers are signed; counters stay far below `i64::MAX`.
pub(super) fn encode_counter(value: u64) -> anyhow::Result<i64> {
    i64::try_from(value).context("an agent thread counter exceeds SQLite's integer range")
}

pub(super) fn decode_counter(value: i64) -> anyhow::Result<u64> {
    u64::try_from(value).context("a stored agent thread counter is negative")
}

#[derive(Deserialize, Serialize)]
pub(super) struct ThreadState {
    session: Option<String>,
    pane: u32,
    working_directory: Option<String>,
    claude_home: Option<String>,
    title: Option<String>,
    tasks: Vec<String>,
    activity: Activity,
    turn_started_at: Option<i64>,
    activity_changed_at: i64,
    reported_at: i64,
    context_percent: Option<u8>,
    context_tokens: Option<u64>,
    subagents: Subagents,
    first_seen_at: i64,
    ended_reason: Option<EndReason>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Activity {
    Working,
    Waiting {
        pending: Pending,
        /// When an answer was typed into the question dialog, which is still open; absent from
        /// rows written before typed answers were stored, and while none was typed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer_typed_at: Option<i64>,
    },
    Done {
        ending: Option<TurnEnding>,
    },
    Errored {
        failure: String,
        message: Option<String>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Pending {
    Permission {
        tool: String,
        summary: Option<String>,
    },
    Questions {
        questions: Vec<Question>,
    },
    Input {
        message: String,
    },
}

#[derive(Deserialize, Serialize)]
struct Question {
    header: Option<String>,
    text: String,
    multi_select: bool,
    options: Vec<String>,
    descriptions: Vec<Option<String>>,
    /// Absent from rows written before previews were recorded, and while no option has one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    option_previews: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum TurnEnding {
    Answered,
    Aborted,
}

#[derive(Deserialize, Serialize)]
struct Subagents {
    live: Vec<String>,
    /// The types of the live subagents whose hooks named one, by ID; absent from states stored
    /// before types were.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    live_types: BTreeMap<String, String>,
    stopped: Vec<String>,
    /// When each stopped one stopped, by ID; absent from states stored before stop times were,
    /// whose stops count from the thread's last report.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    stopped_at: BTreeMap<String, i64>,
    listed_at: Option<i64>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum EndReason {
    SessionEnd,
    Clear,
    PaneClosed,
    ShellReturned,
    ProcessGone,
    Replaced,
}

fn text(value: &impl AsRef<str>) -> String {
    value.as_ref().to_owned()
}

impl ThreadState {
    pub(super) fn encode(thread: &AgentThread) -> anyhow::Result<String> {
        let state = Self {
            session: thread.session.as_ref().map(text),
            pane: thread.pane.get(),
            working_directory: thread.working_directory.as_ref().map(text),
            claude_home: thread.claude_home.as_ref().map(text),
            title: thread.title.as_ref().map(text),
            tasks: thread.tasks.as_slice().iter().map(text).collect(),
            activity: Activity::encode(&thread.activity, thread.typed_answer),
            turn_started_at: thread.turn_started_at.map(AgentTime::unix_micros),
            activity_changed_at: thread.activity_changed_at.unix_micros(),
            reported_at: thread.reported_at.unix_micros(),
            context_percent: thread.context.map(AgentContextUse::percent),
            context_tokens: thread.context_tokens.map(AgentContextTokens::get),
            subagents: Subagents {
                live: thread
                    .subagents
                    .live()
                    .iter()
                    .map(|subagent| text(&subagent.id))
                    .collect(),
                live_types: thread
                    .subagents
                    .live()
                    .iter()
                    .filter_map(|subagent| {
                        Some((text(&subagent.id), text(subagent.agent_type.as_ref()?)))
                    })
                    .collect(),
                stopped: thread
                    .subagents
                    .stopped()
                    .map(|stop| text(&stop.id))
                    .collect(),
                stopped_at: thread
                    .subagents
                    .stopped()
                    .map(|stop| (text(&stop.id), stop.at.unix_micros()))
                    .collect(),
                listed_at: thread.subagents.listed_at().map(AgentTime::unix_micros),
            },
            first_seen_at: thread.first_seen_at.unix_micros(),
            ended_reason: thread.ended.map(|end| EndReason::encode(end.reason)),
        };
        serde_json::to_string(&state).context("encoding an agent thread's state")
    }

    pub(super) fn decode(raw: &str) -> anyhow::Result<Self> {
        serde_json::from_str(raw).context("decoding a stored agent thread's state")
    }

    pub(super) const fn ended_reason(&self) -> Option<AgentThreadEndReason> {
        match self.ended_reason {
            Some(reason) => Some(reason.decode()),
            None => None,
        }
    }

    /// The thread's fields this state holds, around its key, owner, version, and end.
    pub(super) fn into_parts(self) -> anyhow::Result<ThreadParts> {
        let reported_at = AgentTime::from_unix_micros(self.reported_at);
        let tasks = self
            .tasks
            .into_iter()
            .map(|id| AgentTaskId::try_new(id).context("decoding a stored task ID"))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(ThreadParts {
            session: self
                .session
                .map(SessionName::try_new)
                .transpose()
                .context("decoding a stored agent session")?,
            pane: TerminalPaneId::new(self.pane),
            working_directory: self
                .working_directory
                .map(AgentWorkingDirectory::try_new)
                .transpose()
                .context("decoding a stored agent working directory")?,
            claude_home: self
                .claude_home
                .map(ClaudeHome::try_new)
                .transpose()
                .context("decoding a stored Claude home")?,
            title: optional_text(self.title)?,
            tasks: AgentTaskIds::try_new(tasks).context("decoding stored agent tasks")?,
            typed_answer: self.activity.typed_answer(),
            activity: self.activity.decode()?,
            turn_started_at: self.turn_started_at.map(AgentTime::from_unix_micros),
            activity_changed_at: AgentTime::from_unix_micros(self.activity_changed_at),
            reported_at,
            context: self
                .context_percent
                .map(AgentContextUse::try_new)
                .transpose()
                .context("decoding a stored context use")?,
            context_tokens: self.context_tokens.map(AgentContextTokens::new),
            subagents: AgentSubagents::new(
                live_subagents(self.subagents.live, self.subagents.live_types)?,
                subagent_stops(
                    self.subagents.stopped,
                    self.subagents.stopped_at,
                    reported_at,
                )?,
                self.subagents.listed_at.map(AgentTime::from_unix_micros),
            ),
            first_seen_at: AgentTime::from_unix_micros(self.first_seen_at),
        })
    }
}

/// The live subagents a state names, each with the type `types` holds for it by ID.
fn live_subagents(
    ids: Vec<String>,
    mut types: BTreeMap<String, String>,
) -> anyhow::Result<Vec<AgentSubagent>> {
    ids.into_iter()
        .map(|id| {
            let agent_type = types
                .remove(&id)
                .map(AgentSubagentType::try_new)
                .transpose()
                .context("decoding a stored subagent type")?;
            Ok(AgentSubagent {
                id: AgentSubagentId::try_new(id).context("decoding a stored subagent")?,
                agent_type,
            })
        })
        .collect()
}

/// The stops a state names, each at the time `times` holds for it by ID, or at `unrecorded_at`
/// when it holds none, as a state stored before stop times were does.
fn subagent_stops(
    ids: Vec<String>,
    mut times: BTreeMap<String, i64>,
    unrecorded_at: AgentTime,
) -> anyhow::Result<Vec<AgentSubagentStop>> {
    ids.into_iter()
        .map(|id| {
            let at = times
                .remove(&id)
                .map_or(unrecorded_at, AgentTime::from_unix_micros);
            Ok(AgentSubagentStop {
                id: AgentSubagentId::try_new(id).context("decoding a stored subagent")?,
                at,
            })
        })
        .collect()
}

/// The decoded fields of a thread's state.
pub(super) struct ThreadParts {
    pub(super) session: Option<SessionName>,
    pub(super) pane: TerminalPaneId,
    pub(super) working_directory: Option<AgentWorkingDirectory>,
    pub(super) claude_home: Option<ClaudeHome>,
    pub(super) title: Option<AgentText>,
    pub(super) tasks: AgentTaskIds,
    pub(super) activity: AgentActivity,
    pub(super) typed_answer: Option<AgentTypedAnswer>,
    pub(super) turn_started_at: Option<AgentTime>,
    pub(super) activity_changed_at: AgentTime,
    pub(super) reported_at: AgentTime,
    pub(super) context: Option<AgentContextUse>,
    pub(super) context_tokens: Option<AgentContextTokens>,
    pub(super) subagents: AgentSubagents,
    pub(super) first_seen_at: AgentTime,
}

fn agent_text(raw: String) -> anyhow::Result<AgentText> {
    AgentText::try_new(raw).context("decoding stored agent text")
}

fn optional_text(raw: Option<String>) -> anyhow::Result<Option<AgentText>> {
    raw.map(agent_text).transpose()
}

impl Activity {
    /// The activity, with the answer typed into the dialog it waits on, which only a wait keeps.
    fn encode(activity: &AgentActivity, typed_answer: Option<AgentTypedAnswer>) -> Self {
        match activity {
            AgentActivity::Working => Self::Working,
            AgentActivity::Waiting(pending) => Self::Waiting {
                pending: Pending::encode(pending),
                answer_typed_at: typed_answer.map(|typed| typed.typed_at().unix_micros()),
            },
            AgentActivity::Done(ending) => Self::Done {
                ending: ending.map(|ending| match ending {
                    AgentTurnEnding::Answered => TurnEnding::Answered,
                    AgentTurnEnding::Aborted => TurnEnding::Aborted,
                }),
            },
            AgentActivity::Errored(failure) => Self::Errored {
                failure: text(&failure.kind),
                message: failure.message.as_ref().map(text),
            },
        }
    }

    fn typed_answer(&self) -> Option<AgentTypedAnswer> {
        match self {
            Self::Waiting {
                answer_typed_at, ..
            } => answer_typed_at.map(|at| AgentTypedAnswer::new(AgentTime::from_unix_micros(at))),
            Self::Working | Self::Done { .. } | Self::Errored { .. } => None,
        }
    }

    fn decode(self) -> anyhow::Result<AgentActivity> {
        Ok(match self {
            Self::Working => AgentActivity::Working,
            Self::Waiting { pending, .. } => AgentActivity::Waiting(pending.decode()?),
            Self::Done { ending } => AgentActivity::Done(ending.map(|ending| match ending {
                TurnEnding::Answered => AgentTurnEnding::Answered,
                TurnEnding::Aborted => AgentTurnEnding::Aborted,
            })),
            Self::Errored { failure, message } => AgentActivity::Errored(AgentFailure {
                kind: agent_text(failure)?,
                message: optional_text(message)?,
            }),
        })
    }
}

impl Pending {
    fn encode(pending: &AgentPending) -> Self {
        match pending {
            AgentPending::Permission(step) => Self::Permission {
                tool: text(&step.tool),
                summary: step.summary.as_ref().map(text),
            },
            AgentPending::Questions(questions) => Self::Questions {
                questions: questions
                    .as_slice()
                    .iter()
                    .map(|question| Question {
                        header: question.header().map(text),
                        text: text(question.text()),
                        multi_select: question.multi_select(),
                        options: question.options().iter().map(text).collect(),
                        descriptions: question
                            .descriptions()
                            .iter()
                            .map(|description| description.as_ref().map(text))
                            .collect(),
                        option_previews: question.has_option_previews(),
                    })
                    .collect(),
            },
            AgentPending::Input(message) => Self::Input {
                message: text(message),
            },
        }
    }

    fn decode(self) -> anyhow::Result<AgentPending> {
        Ok(match self {
            Self::Permission { tool, summary } => AgentPending::Permission(AgentStep {
                tool: AgentToolName::try_new(tool).context("decoding a stored tool name")?,
                summary: optional_text(summary)?,
            }),
            Self::Questions { questions } => {
                let questions = questions
                    .into_iter()
                    .map(Question::decode)
                    .collect::<anyhow::Result<Vec<_>>>()?;
                AgentPending::Questions(
                    AgentQuestions::try_new(questions).context("decoding stored questions")?,
                )
            }
            Self::Input { message } => AgentPending::Input(agent_text(message)?),
        })
    }
}

impl Question {
    fn decode(self) -> anyhow::Result<AgentQuestion> {
        let options = self
            .options
            .into_iter()
            .map(agent_text)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let descriptions = self
            .descriptions
            .into_iter()
            .map(optional_text)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let question = AgentQuestion::try_new(
            optional_text(self.header)?,
            agent_text(self.text)?,
            self.multi_select,
            options,
        )
        .and_then(|question| question.with_descriptions(descriptions))
        .context("decoding a stored question")?;
        Ok(if self.option_previews {
            question.with_option_previews()
        } else {
            question
        })
    }
}

impl EndReason {
    const fn encode(reason: AgentThreadEndReason) -> Self {
        match reason {
            AgentThreadEndReason::SessionEnd => Self::SessionEnd,
            AgentThreadEndReason::Clear => Self::Clear,
            AgentThreadEndReason::PaneClosed => Self::PaneClosed,
            AgentThreadEndReason::ShellReturned => Self::ShellReturned,
            AgentThreadEndReason::ProcessGone => Self::ProcessGone,
            AgentThreadEndReason::Replaced => Self::Replaced,
        }
    }

    const fn decode(self) -> AgentThreadEndReason {
        match self {
            Self::SessionEnd => AgentThreadEndReason::SessionEnd,
            Self::Clear => AgentThreadEndReason::Clear,
            Self::PaneClosed => AgentThreadEndReason::PaneClosed,
            Self::ShellReturned => AgentThreadEndReason::ShellReturned,
            Self::ProcessGone => AgentThreadEndReason::ProcessGone,
            Self::Replaced => AgentThreadEndReason::Replaced,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use mimux_models::agents::AgentPending;

    use super::*;

    #[test]
    fn a_wait_stored_before_typed_answers_decodes_without_one() {
        let stored: Activity = serde_json::from_str(
            r#"{"kind":"waiting","pending":{"kind":"input","message":"Continue?"}}"#,
        )
        .unwrap();
        assert_eq!(stored.typed_answer(), None);
        assert!(matches!(
            stored.decode().unwrap(),
            AgentActivity::Waiting(AgentPending::Input(_))
        ));
    }
}
