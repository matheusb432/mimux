//! Turns the server's agents into the session reports Clawd, his menu, and his dashboard read,
//! and into the sessions that wait on the owner.

use std::collections::{BTreeMap, HashMap, hash_map::Entry};

use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentHarness, AgentKey, AgentPending, AgentQuestion, AgentStatus, AgentTime,
        AgentTurnEnding, AgentsSnapshot, RemoteHostAgentsObservation,
    },
};

use crate::{
    question::{PendingQuestion, Question, QuestionOption},
    report::{Activity, CacheTtl, EndedTurn, PromptCache, Report, SessionId, TurnEnding, WorkKind},
};

/// What Clawd does for a running call, after the tool the Claude Code mod named it for.
fn work_for_tool(tool: &str) -> WorkKind {
    match tool {
        "Read" | "Grep" | "Glob" | "LSP" | "ToolSearch" => WorkKind::Reading,
        "Edit" | "Write" | "NotebookEdit" => WorkKind::Hammering,
        "WebFetch" | "WebSearch" => WorkKind::Surfing,
        "Agent" | "Task" | "Workflow" => WorkKind::Delegating,
        "Skill" => WorkKind::Studying,
        "AskUserQuestion" => WorkKind::Asking,
        other if other.starts_with("mcp__") => WorkKind::Surfing,
        _ => WorkKind::Typing,
    }
}

/// Maps snapshots onto reports, remembering each agent's last ended turn while it works again:
/// the crowd reads a turn ending's serial as only ever growing.
#[derive(Debug, Default)]
pub struct SessionReports {
    ended_turns: HashMap<AgentKey, EndedTurn>,
}

/// Every agent the snapshot observes, after the host that runs it for another host's agent.
fn observed_agents(
    snapshot: &AgentsSnapshot,
) -> impl Iterator<Item = (Option<&RemoteHost>, &AgentStatus)> {
    let local = snapshot
        .local
        .as_slice()
        .iter()
        .map(|status| (None, status));
    let remote = snapshot.remote_hosts.iter().flat_map(|remote| {
        let statuses = match &remote.observation {
            RemoteHostAgentsObservation::Observed(statuses) => statuses.as_slice(),
            RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Unreachable(_) => {
                &[]
            }
        };
        statuses.iter().map(|status| (Some(&remote.host), status))
    });
    local.chain(remote)
}

/// A multiplexer session one of whose agents waits on the owner: a question, a permission
/// request, or a request for input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WaitingSession {
    pub session: HostSession,
    /// When its agent that has waited longest started waiting.
    pub waiting_since: AgentTime,
}

/// The sessions that wait on the owner, one per session however many of its agents wait, longest
/// waiting first.
pub fn waiting_sessions(snapshot: &AgentsSnapshot) -> Vec<WaitingSession> {
    let mut waiting: HashMap<HostSession, AgentTime> = HashMap::new();
    for (host, status) in observed_agents(snapshot) {
        if !matches!(status.activity, AgentActivity::Waiting(_)) {
            continue;
        }
        let session = match host {
            Some(host) => HostSession::remote(host.clone(), status.session.clone()),
            None => HostSession::local(status.session.clone()),
        };
        match waiting.entry(session) {
            Entry::Occupied(mut since) => {
                *since.get_mut() = (*since.get()).min(status.activity_changed_at);
            }
            Entry::Vacant(since) => {
                since.insert(status.activity_changed_at);
            }
        }
    }
    let mut waiting: Vec<WaitingSession> = waiting
        .into_iter()
        .map(|(session, waiting_since)| WaitingSession {
            session,
            waiting_since,
        })
        .collect();
    waiting.sort_by(|left, right| {
        let order = |waiting: &WaitingSession| {
            (
                waiting.waiting_since,
                waiting.session.host().map(ToString::to_string),
                waiting.session.name().to_string(),
            )
        };
        order(left).cmp(&order(right))
    });
    waiting
}

impl SessionReports {
    pub fn reports(&mut self, snapshot: &AgentsSnapshot) -> BTreeMap<SessionId, Report> {
        let mut reports = BTreeMap::new();
        let mut ended_turns = HashMap::new();
        for (host, status) in observed_agents(snapshot) {
            let key = AgentKey {
                host: host.cloned(),
                thread: status.thread.clone(),
            };
            let ended_turn = ended_turn(status).or_else(|| self.ended_turns.get(&key).copied());
            if let Some(ended_turn) = ended_turn {
                ended_turns.insert(key.clone(), ended_turn);
            }
            let id = SessionId::from_agent(&key);
            reports.insert(id, report(host, status, ended_turn));
        }
        self.ended_turns = ended_turns;
        reports
    }
}

/// The ending of the turn that left the agent done or failed, once per activity revision.
fn ended_turn(status: &AgentStatus) -> Option<EndedTurn> {
    let ending = match &status.activity {
        AgentActivity::Done(Some(AgentTurnEnding::Answered)) => TurnEnding::Answer,
        AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => TurnEnding::Aborted,
        AgentActivity::Errored(_) => TurnEnding::Error,
        AgentActivity::Done(None) | AgentActivity::Working | AgentActivity::Waiting(_) => {
            return None;
        }
    };
    Some(EndedTurn {
        serial: status.activity_revision.get(),
        ending,
    })
}

fn activity(status: &AgentStatus) -> Activity {
    match &status.activity {
        AgentActivity::Working if status.answering => Activity::Answering,
        AgentActivity::Working => status
            .running_tool
            .as_ref()
            .map_or(Activity::Thinking, |tool| Activity::Working {
                work: work_for_tool(tool.as_ref()),
            }),
        // A permission or input request asks too, though only questions open the form.
        AgentActivity::Waiting(_) => Activity::Working {
            work: WorkKind::Asking,
        },
        AgentActivity::Done(_) | AgentActivity::Errored(_) => Activity::Idle,
    }
}

fn report(
    host: Option<&RemoteHost>,
    status: &AgentStatus,
    ended_turn: Option<EndedTurn>,
) -> Report {
    let (session, session_label) = match host {
        Some(host) => (
            HostSession::remote(host.clone(), status.session.clone()),
            format!("{host}/{}", status.session),
        ),
        None => (
            HostSession::local(status.session.clone()),
            status.session.to_string(),
        ),
    };
    let first_task_title = || {
        status
            .tasks
            .first()
            .and_then(|task| task.summary.as_ref())
            .map(|summary| summary.title.to_string())
    };
    // Answers type into Claude Code's dialogs, so a Codex agent's questions stay in its session.
    let question = match &status.activity {
        AgentActivity::Waiting(AgentPending::Questions(questions))
            if status.thread.harness == AgentHarness::ClaudeCode =>
        {
            pending_question(&session_label, status, questions.as_slice())
        }
        _ => None,
    };
    Report {
        activity: activity(status),
        prompt_serial: status.turn_started_at.map_or(0, |started| {
            u64::try_from(started.unix_micros()).unwrap_or(0)
        }),
        ended_turn,
        question,
        session,
        session_title: status
            .title
            .as_ref()
            .map(ToString::to_string)
            .or_else(first_task_title),
        session_label,
        cache: status.prompt_cache.map(|cache| PromptCache {
            ttl: match cache.ttl {
                mimux_models::agents::AgentCacheTtl::FiveMinutes => CacheTtl::FiveMinutes,
                mimux_models::agents::AgentCacheTtl::OneHour => CacheTtl::OneHour,
            },
            expires_at: system_time(cache.expires_at),
            context_tokens: status
                .context_tokens
                .map_or(0, mimux_models::agents::AgentContextTokens::get),
        }),
        live_agent_count: status.live_subagents,
        claude_home: status.claude_home.clone(),
        harness: status.thread.harness,
    }
}

fn system_time(time: mimux_models::agents::AgentTime) -> std::time::SystemTime {
    let micros = u64::try_from(time.unix_micros()).unwrap_or(0);
    std::time::UNIX_EPOCH + std::time::Duration::from_micros(micros)
}

/// The form answers what the pet's form can show: every question of the call with 2 to 4
/// options; a call it cannot show is answered in the terminal.
fn pending_question(
    session_label: &str,
    status: &AgentStatus,
    questions: &[AgentQuestion],
) -> Option<PendingQuestion> {
    let questions = questions
        .iter()
        .map(|question| Question {
            question: question.text().to_string(),
            header: question
                .header()
                .map(ToString::to_string)
                .unwrap_or_default(),
            multi_select: question.multi_select(),
            options: question
                .options()
                .iter()
                .zip(question.descriptions())
                .map(|(label, description)| QuestionOption {
                    label: label.to_string(),
                    description: description
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                })
                .collect(),
        })
        .collect();
    PendingQuestion::try_new(
        status.activity_revision,
        session_label.to_owned(),
        questions,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{
            AgentActivityRevision, AgentCacheTtl, AgentContextTokens, AgentConversationId,
            AgentFailure, AgentPromptCache, AgentStatuses, AgentTask, AgentTaskId,
            AgentTaskSummary, AgentText, AgentThreadKey, AgentTime, AgentToolName, ClaudeHome,
            RemoteHostAgents,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn agent(conversation: &str, activity: AgentActivity, revision: u64) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
            },
            session: SessionName::try_new("garden".to_owned()).unwrap(),
            pane: TerminalPaneId::new(3),
            activity,
            activity_revision: AgentActivityRevision::new(revision),
            step: None,
            turn_started_at: Some(AgentTime::from_unix_micros(7)),
            activity_changed_at: AgentTime::from_unix_micros(9),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
        }
    }

    fn snapshot(local: Vec<AgentStatus>) -> AgentsSnapshot {
        AgentsSnapshot {
            local: AgentStatuses::try_new(local).unwrap(),
            remote_hosts: Vec::new(),
        }
    }

    fn only(reports: &BTreeMap<SessionId, Report>) -> &Report {
        assert_eq!(reports.len(), 1);
        reports.values().next().unwrap()
    }

    #[test]
    fn working_agents_think_write_or_act_after_their_running_tool() {
        let mut mapper = SessionReports::default();
        let working = |configure: fn(&mut AgentStatus)| {
            let mut status = agent("c1", AgentActivity::Working, 1);
            configure(&mut status);
            snapshot(vec![status])
        };

        let thinking = working(|_| {});
        assert_eq!(
            only(&mapper.reports(&thinking)).activity,
            Activity::Thinking
        );
        let answering = working(|status| status.answering = true);
        assert_eq!(
            only(&mapper.reports(&answering)).activity,
            Activity::Answering
        );
        for (tool, work) in [
            ("Bash", WorkKind::Typing),
            ("Edit", WorkKind::Hammering),
            ("Agent", WorkKind::Delegating),
            ("mcp__pwf__task_get", WorkKind::Surfing),
        ] {
            let mut status = agent("c1", AgentActivity::Working, 1);
            status.running_tool = AgentToolName::from_text(tool);
            assert_eq!(
                only(&mapper.reports(&snapshot(vec![status]))).activity,
                Activity::Working { work },
                "{tool}"
            );
        }
    }

    #[test]
    fn a_done_agent_with_live_subagents_delegates_and_an_ending_shows_once_per_revision() {
        let mut mapper = SessionReports::default();
        let mut done = agent(
            "c1",
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            4,
        );
        done.live_subagents = 2;

        let reports = mapper.reports(&snapshot(vec![done]));
        let report = only(&reports);
        assert_eq!(
            report.activity_shown(),
            Activity::Working {
                work: WorkKind::Delegating
            }
        );
        assert_eq!(
            report.ended_turn,
            Some(EndedTurn {
                serial: 4,
                ending: TurnEnding::Answer
            })
        );

        let working = agent("c1", AgentActivity::Working, 5);
        assert_eq!(
            only(&mapper.reports(&snapshot(vec![working]))).ended_turn,
            Some(EndedTurn {
                serial: 4,
                ending: TurnEnding::Answer
            }),
            "a working agent keeps its last ending"
        );
        let failure = AgentFailure {
            kind: text("rate_limit"),
            message: None,
        };
        let errored = agent("c1", AgentActivity::Errored(failure), 6);
        assert_eq!(
            only(&mapper.reports(&snapshot(vec![errored]))).ended_turn,
            Some(EndedTurn {
                serial: 6,
                ending: TurnEnding::Error
            })
        );
    }

    #[test]
    fn questions_open_the_form_and_other_waits_still_ask() {
        let mut mapper = SessionReports::default();
        let question = AgentQuestion::try_new(
            Some(text("Lunch")),
            text("Which soup?"),
            false,
            vec![text("Pea"), text("Leek")],
        )
        .unwrap();
        let questions = mimux_models::agents::AgentQuestions::try_new(vec![question]).unwrap();
        let asking = agent(
            "c1",
            AgentActivity::Waiting(AgentPending::Questions(questions)),
            8,
        );

        let reports = mapper.reports(&snapshot(vec![asking]));
        let pending = only(&reports).question.clone().unwrap();
        assert_eq!(pending.revision, AgentActivityRevision::new(8));
        assert_eq!(pending.session_label, "garden");
        assert_eq!(pending.questions[0].header, "Lunch");
        assert_eq!(pending.questions[0].options[1].label, "Leek");

        let permission = agent(
            "c1",
            AgentActivity::Waiting(AgentPending::Input(text("Claude needs your input"))),
            9,
        );
        let reports = mapper.reports(&snapshot(vec![permission]));
        assert_eq!(
            only(&reports).activity,
            Activity::Working {
                work: WorkKind::Asking
            }
        );
        assert_eq!(only(&reports).question, None);
    }

    #[test]
    fn every_kind_of_wait_lists_its_session_once_longest_waiting_first() {
        let questions = mimux_models::agents::AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                None,
                text("Which soup?"),
                false,
                vec![text("Pea"), text("Leek")],
            )
            .unwrap(),
        ])
        .unwrap();
        let permission = AgentPending::Permission(mimux_models::agents::AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("rm -rf target"),
        });
        let agent_in = |conversation: &str, session: &str, activity, waiting_since_micros| {
            let mut status = agent(conversation, activity, 1);
            status.session = SessionName::try_new(session.to_owned()).unwrap();
            status.activity_changed_at = AgentTime::from_unix_micros(waiting_since_micros);
            status
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![
                agent_in("c1", "orchard", AgentActivity::Waiting(permission), 30),
                agent_in("c2", "shed", AgentActivity::Working, 5),
                agent_in(
                    "c3",
                    "garden",
                    AgentActivity::Waiting(AgentPending::Questions(questions)),
                    20,
                ),
                agent_in(
                    "c4",
                    "garden",
                    AgentActivity::Waiting(AgentPending::Input(text("Claude needs your input"))),
                    10,
                ),
                agent_in("c5", "barn", AgentActivity::Done(None), 1),
            ])
            .unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                connection: mimux_models::RemoteHostConnection::default(),
                host: RemoteHost::try_new("gus".to_owned()).unwrap(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![agent_in(
                        "c6",
                        "garden",
                        AgentActivity::Waiting(AgentPending::Input(text("Approve?"))),
                        20,
                    )])
                    .unwrap(),
                ),
            }],
        };

        let waiting: Vec<(String, i64)> = waiting_sessions(&snapshot)
            .into_iter()
            .map(|waiting| (waiting.session.key(), waiting.waiting_since.unix_micros()))
            .collect();

        assert_eq!(
            waiting,
            [
                ("garden".to_owned(), 10),
                ("gus:garden".to_owned(), 20),
                ("orchard".to_owned(), 30),
            ]
        );
    }

    #[test]
    fn sessions_are_named_by_host_and_titled_by_title_or_first_task() {
        let mut mapper = SessionReports::default();
        let mut local = agent("c1", AgentActivity::Working, 1);
        local.tasks = vec![AgentTask {
            id: AgentTaskId::try_new("MUX-0324".to_owned()).unwrap(),
            summary: Some(AgentTaskSummary {
                title: text("Run Clawd on mimux"),
                status: text("active"),
            }),
        }];
        local.prompt_cache = Some(AgentPromptCache {
            ttl: AgentCacheTtl::OneHour,
            expires_at: AgentTime::from_unix_micros(1_000_000),
        });
        local.context_tokens = Some(AgentContextTokens::new(150_000));
        local.claude_home = ClaudeHome::try_new("/home/ana/.claude-alt".to_owned()).ok();
        let mut remote = agent("c2", AgentActivity::Working, 1);
        remote.title = Some(text("orchard"));
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![local]).unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                connection: mimux_models::RemoteHostConnection::default(),
                host: RemoteHost::try_new("gus".to_owned()).unwrap(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![remote]).unwrap(),
                ),
            }],
        };

        let reports = mapper.reports(&snapshot);
        let shown: Vec<_> = reports
            .iter()
            .map(|(id, report)| {
                (
                    id.as_str().to_owned(),
                    report.session_label.clone(),
                    report.session_title.clone(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "c1".to_owned(),
                    "garden".to_owned(),
                    Some("Run Clawd on mimux".to_owned())
                ),
                (
                    "gus/c2".to_owned(),
                    "gus/garden".to_owned(),
                    Some("orchard".to_owned())
                ),
            ]
        );
        let cache = reports.values().next().unwrap().cache.unwrap();
        assert_eq!(cache.ttl, CacheTtl::OneHour);
        assert_eq!(cache.context_tokens, 150_000);
        assert_eq!(
            cache.expires_at,
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1)
        );
    }
}
