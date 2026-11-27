//! Every agent a client shows, grouped by what it needs from its owner, as the mimux-gui Agents
//! panel and the phone's Agents screen present them.

use super::{
    AgentActivity, AgentHarness, AgentPending, AgentStatus, AgentText, AgentThreadKey, AgentTime,
    AgentTurnsTaken, AgentsSnapshot, RemoteHostAgentsObservation,
};
use crate::{HostSession, RemoteHost};

const MICROS_PER_MINUTE: i64 = 60 * 1_000_000;
const MINUTES_PER_HOUR: i64 = 60;
const MINUTES_PER_DAY: i64 = 24 * MINUTES_PER_HOUR;

/// An agent on this machine, without a host, or on a configured host.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentKey {
    pub host: Option<RemoteHost>,
    pub thread: AgentThreadKey,
}

/// An agent with the configured host that runs it, or none for this machine.
#[derive(Clone, Copy, Debug)]
pub struct HostedAgent<'a> {
    pub host: Option<&'a RemoteHost>,
    pub status: &'a AgentStatus,
}

impl HostedAgent<'_> {
    #[must_use]
    pub fn key(self) -> AgentKey {
        AgentKey {
            host: self.host.cloned(),
            thread: self.status.thread.clone(),
        }
    }

    #[must_use]
    pub fn session(self) -> HostSession {
        match self.host {
            Some(host) => HostSession::remote(host.clone(), self.status.session.clone()),
            None => HostSession::local(self.status.session.clone()),
        }
    }

    /// When its turn started while it works, otherwise when it entered its activity.
    #[must_use]
    pub fn since(self) -> AgentTime {
        match self.status.activity {
            AgentActivity::Working => self
                .status
                .turn_started_at
                .unwrap_or(self.status.activity_changed_at),
            AgentActivity::Waiting(_) | AgentActivity::Done(_) | AgentActivity::Errored(_) => {
                self.status.activity_changed_at
            }
        }
    }
}

impl AgentsSnapshot {
    /// This machine's agents, then each observed host's in configuration order.
    pub fn hosted_agents(&self) -> impl Iterator<Item = HostedAgent<'_>> {
        let local = self
            .local
            .as_slice()
            .iter()
            .map(|status| HostedAgent { host: None, status });
        let remote = self.remote_hosts.iter().flat_map(|remote| {
            let statuses = match &remote.observation {
                RemoteHostAgentsObservation::Observed(statuses) => statuses.as_slice(),
                RemoteHostAgentsObservation::Pending
                | RemoteHostAgentsObservation::Unreachable(_) => &[],
            };
            statuses.iter().map(move |status| HostedAgent {
                host: Some(&remote.host),
                status,
            })
        });
        local.chain(remote)
    }
}

/// A snapshot's agents in the order a client lists them.
#[derive(Clone, Debug, Default)]
pub struct AgentsOverview<'a> {
    /// Waiting agents, longest waiting first, then failed ones in the same order.
    pub needs_owner: Vec<HostedAgent<'a>>,
    /// Longest running first.
    pub working: Vec<HostedAgent<'a>>,
    /// Most recently done first.
    pub done: Vec<HostedAgent<'a>>,
    /// Done without having taken a turn, as a session started without a prompt, so nothing to
    /// review; in no particular order.
    pub unprompted: Vec<HostedAgent<'a>>,
    /// Hosts whose agents are unknown, and why.
    pub unreachable: Vec<(&'a RemoteHost, &'a str)>,
}

impl<'a> AgentsOverview<'a> {
    #[must_use]
    pub fn new(snapshot: &'a AgentsSnapshot) -> Self {
        let mut overview = Self::default();
        for agent in snapshot.hosted_agents() {
            match agent.status.activity {
                AgentActivity::Working => overview.working.push(agent),
                AgentActivity::Done(_) if agent.status.is_delegating() => {
                    overview.working.push(agent);
                }
                AgentActivity::Done(_) if agent.status.turns_taken() == AgentTurnsTaken::None => {
                    overview.unprompted.push(agent);
                }
                AgentActivity::Done(_) => overview.done.push(agent),
                AgentActivity::Waiting(_) | AgentActivity::Errored(_) => {
                    overview.needs_owner.push(agent);
                }
            }
        }
        overview.needs_owner.sort_by_key(|agent| {
            (
                matches!(agent.status.activity, AgentActivity::Errored(_)),
                agent.since(),
            )
        });
        overview.working.sort_by_key(|agent| agent.since());
        overview
            .done
            .sort_by_key(|agent| std::cmp::Reverse(agent.since()));
        overview.unreachable = snapshot
            .remote_hosts
            .iter()
            .filter_map(|remote| match &remote.observation {
                RemoteHostAgentsObservation::Unreachable(reason) => {
                    Some((&remote.host, reason.as_str()))
                }
                RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Observed(_) => {
                    None
                }
            })
            .collect();
        overview
    }
}

/// The answers a client offers an agent that needs its owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentAnswerChoices<'a> {
    /// Allow the pending call once, or deny it.
    Permission,
    /// One option of the call's only single-select question.
    Options(&'a [AgentText]),
    /// Continue the failed turn.
    Retry,
    /// Only the agent's session can answer.
    InSession,
    /// An answer was typed into the question dialog, which stays open, so only the agent's
    /// session can finish it; another answer would retype into a half-answered dialog.
    Typed,
}

impl AgentActivity {
    /// What a client offers to answer; `None` while the agent does not need its owner.
    #[must_use]
    pub fn answer_choices(&self) -> Option<AgentAnswerChoices<'_>> {
        match self {
            Self::Working | Self::Done(_) => None,
            Self::Waiting(AgentPending::Permission(_)) => Some(AgentAnswerChoices::Permission),
            Self::Waiting(AgentPending::Questions(questions)) => Some(
                questions
                    .single_choice()
                    .map_or(AgentAnswerChoices::InSession, |question| {
                        AgentAnswerChoices::Options(question.options())
                    }),
            ),
            Self::Waiting(AgentPending::Input(_)) => Some(AgentAnswerChoices::InSession),
            Self::Errored(_) => Some(AgentAnswerChoices::Retry),
        }
    }
}

impl AgentStatus {
    /// What a client offers to answer; `None` while the agent does not need its owner. Answers
    /// type into Claude Code's dialogs, so a Codex agent answers only in its session.
    #[must_use]
    pub fn answer_choices(&self) -> Option<AgentAnswerChoices<'_>> {
        let choices = self.activity.answer_choices()?;
        Some(match self.thread.harness {
            AgentHarness::ClaudeCode
                if self.typed_answer.is_some()
                    && matches!(self.activity, AgentActivity::Waiting(_)) =>
            {
                AgentAnswerChoices::Typed
            }
            AgentHarness::ClaudeCode => choices,
            AgentHarness::Codex => AgentAnswerChoices::InSession,
        })
    }
}

/// How long an agent has been in its state, in the units clients abbreviate it to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentElapsed {
    UnderMinute,
    Minutes(u32),
    Hours { hours: u32, minutes: u32 },
    Days { days: u32, hours: u32 },
}

impl AgentElapsed {
    /// The time from `since` to `now`; a clock behind the agent's reads as under a minute.
    #[must_use]
    pub fn between(since: AgentTime, now: AgentTime) -> Self {
        let minutes =
            now.unix_micros().saturating_sub(since.unix_micros()).max(0) / MICROS_PER_MINUTE;
        let part = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
        match minutes {
            0 => Self::UnderMinute,
            1..MINUTES_PER_HOUR => Self::Minutes(part(minutes)),
            MINUTES_PER_HOUR..MINUTES_PER_DAY => Self::Hours {
                hours: part(minutes / MINUTES_PER_HOUR),
                minutes: part(minutes % MINUTES_PER_HOUR),
            },
            _ => Self::Days {
                days: part(minutes / MINUTES_PER_DAY),
                hours: part(minutes % MINUTES_PER_DAY / MINUTES_PER_HOUR),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        agents::{
            AgentConversationId, AgentFailure, AgentQuestion, AgentQuestions, AgentStatuses,
            AgentStep, AgentToolName, AgentTypedAnswer, RemoteHostAgents,
        },
        terminal_activity::TerminalPaneId,
    };

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn host(raw: &str) -> RemoteHost {
        RemoteHost::try_new(raw.to_owned()).unwrap()
    }

    fn at(minutes: i64) -> AgentTime {
        AgentTime::from_unix_micros(minutes * MICROS_PER_MINUTE)
    }

    fn agent(name: &str, activity: AgentActivity, changed_minute: i64) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(format!("conversation-{name}")).unwrap(),
            },
            session: SessionName::try_new(name.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: crate::agents::AgentActivityRevision::new(1),
            step: None,
            turn_started_at: Some(at(changed_minute)),
            activity_changed_at: at(changed_minute),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            silent_since: None,
            typed_answer: None,
            retrying: false,
            turn_questions: None,
        }
    }

    fn permission() -> AgentActivity {
        AgentActivity::Waiting(AgentPending::Permission(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        }))
    }

    fn questions(multi_select: bool) -> AgentActivity {
        let question = AgentQuestion::try_new(
            None,
            text("Which?"),
            multi_select,
            vec![text("A"), text("B")],
        )
        .unwrap();
        AgentActivity::Waiting(AgentPending::Questions(
            AgentQuestions::try_new(vec![question]).unwrap(),
        ))
    }

    fn failed() -> AgentActivity {
        AgentActivity::Errored(AgentFailure {
            kind: text("overloaded"),
            message: None,
        })
    }

    fn sessions(agents: &[HostedAgent<'_>]) -> Vec<String> {
        agents.iter().map(|agent| agent.session().key()).collect()
    }

    #[test]
    fn agents_that_need_the_owner_come_first_then_the_longest_running_and_delegating_then_the_latest_done()
     {
        let mut working_long = agent("atlas", AgentActivity::Working, 50);
        working_long.turn_started_at = Some(at(10));
        let mut working_short = agent("quill", AgentActivity::Working, 55);
        working_short.turn_started_at = Some(at(40));
        let mut delegating = agent("ember", AgentActivity::Done(None), 57);
        delegating.live_subagents = 2;
        let mut unprompted = agent("scratch", AgentActivity::Done(None), 59);
        unprompted.turn_started_at = None;
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![
                agent("lumen", failed(), 20),
                agent("atlas-2", permission(), 45),
                working_short,
                working_long,
                delegating,
                agent("harbor", AgentActivity::Done(None), 5),
                agent("harbor-2", AgentActivity::Done(None), 58),
                unprompted,
            ])
            .unwrap(),
            remote_hosts: vec![
                RemoteHostAgents {
                    connection: crate::RemoteHostConnection::default(),
                    host: host("gus"),
                    observation: RemoteHostAgentsObservation::Observed(
                        AgentStatuses::try_new(vec![agent("lumen-2", questions(false), 30)])
                            .unwrap(),
                    ),
                },
                RemoteHostAgents {
                    connection: crate::RemoteHostConnection::default(),
                    host: host("build"),
                    observation: RemoteHostAgentsObservation::Unreachable("refused".to_owned()),
                },
                RemoteHostAgents {
                    connection: crate::RemoteHostConnection::default(),
                    host: host("spare"),
                    observation: RemoteHostAgentsObservation::Pending,
                },
            ],
        };

        let overview = AgentsOverview::new(&snapshot);

        assert_eq!(
            sessions(&overview.needs_owner),
            ["gus:lumen-2", "atlas-2", "lumen"]
        );
        assert_eq!(sessions(&overview.working), ["atlas", "quill", "ember"]);
        assert_eq!(sessions(&overview.done), ["harbor-2", "harbor"]);
        assert_eq!(sessions(&overview.unprompted), ["scratch"]);
        assert_eq!(overview.unreachable, [(&host("build"), "refused")]);
        assert_eq!(overview.needs_owner[0].key().host, Some(host("gus")));
        assert_eq!(overview.working[0].since(), at(10));
    }

    #[test]
    fn a_codex_agent_answers_only_in_its_session() {
        let codex = |activity| {
            let mut agent = agent("orchard", activity, 1);
            agent.thread.harness = AgentHarness::Codex;
            agent
        };
        assert_eq!(
            codex(permission()).answer_choices(),
            Some(AgentAnswerChoices::InSession)
        );
        assert_eq!(codex(AgentActivity::Working).answer_choices(), None);
        assert_eq!(
            agent("lumen", permission(), 1).answer_choices(),
            Some(AgentAnswerChoices::Permission)
        );
    }

    #[test]
    fn a_typed_answer_leaves_its_dialog_to_the_session() {
        let mut typed = agent("lumen", questions(false), 1);
        typed.typed_answer = Some(AgentTypedAnswer::new(at(2)));
        assert_eq!(typed.answer_choices(), Some(AgentAnswerChoices::Typed));
        typed.activity = AgentActivity::Working;
        assert_eq!(typed.answer_choices(), None);
    }

    #[test]
    fn only_single_choice_questions_offer_their_options() {
        assert_eq!(
            permission().answer_choices(),
            Some(AgentAnswerChoices::Permission)
        );
        assert_eq!(
            questions(false).answer_choices(),
            Some(AgentAnswerChoices::Options(&[text("A"), text("B")]))
        );
        assert_eq!(
            questions(true).answer_choices(),
            Some(AgentAnswerChoices::InSession)
        );
        assert_eq!(
            AgentActivity::Waiting(AgentPending::Input(text("Pick a file"))).answer_choices(),
            Some(AgentAnswerChoices::InSession)
        );
        assert_eq!(failed().answer_choices(), Some(AgentAnswerChoices::Retry));
        assert_eq!(AgentActivity::Working.answer_choices(), None);
        assert_eq!(AgentActivity::Done(None).answer_choices(), None);
    }

    #[test]
    fn elapsed_time_reads_in_minutes_hours_and_days() {
        let elapsed = |minutes| AgentElapsed::between(at(0), AgentTime::from_unix_micros(minutes));
        assert_eq!(elapsed(-5 * MICROS_PER_MINUTE), AgentElapsed::UnderMinute);
        assert_eq!(elapsed(59 * 1_000_000), AgentElapsed::UnderMinute);
        assert_eq!(elapsed(4 * MICROS_PER_MINUTE), AgentElapsed::Minutes(4));
        assert_eq!(
            elapsed(65 * MICROS_PER_MINUTE),
            AgentElapsed::Hours {
                hours: 1,
                minutes: 5
            }
        );
        assert_eq!(
            elapsed((2 * 1440 + 180) * MICROS_PER_MINUTE),
            AgentElapsed::Days { days: 2, hours: 3 }
        );
    }
}
