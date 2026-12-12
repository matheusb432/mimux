//! Live agents with what they wait on, or the closed threads of every host.

use std::fmt::Write as _;

use mimux_client::{MimuxClient, request};
use mimux_models::{
    RemoteHost,
    agents::{
        AGENT_CLOSED_THREADS_PAGE_MAX, AgentActivity, AgentClosedThreadsPage, AgentHarness,
        AgentPending, AgentQuestions, AgentStatus, AgentThreadListing, AgentThreadReviewState,
        AgentTime, AgentTurnQuestion, AgentTurnQuestions, AgentsSnapshot,
        RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::pb;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, caller::Caller, connection::Server, panes, vocabulary};

const CLOSED_LIMIT_DEFAULT: usize = 10;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// List closed threads, newest first, instead of live agents; defaults to false.
    closed: Option<bool>,
    /// At most this many closed threads, up to 50; defaults to 10.
    limit: Option<usize>,
}

pub(crate) async fn execute(
    server: &Server,
    caller: &Caller<'_>,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let limit = match parameters.limit {
        None => CLOSED_LIMIT_DEFAULT,
        Some(limit @ 1..=AGENT_CLOSED_THREADS_PAGE_MAX) => limit,
        Some(_) => {
            return Err(ToolError::InvalidInput(format!(
                "limit is 1 to {AGENT_CLOSED_THREADS_PAGE_MAX}"
            )));
        }
    };
    let connection = server.connect().await?;
    if parameters.closed.unwrap_or(false) {
        let response = connection
            .client
            .agents()
            .list_closed_agent_threads(request(pb::ListClosedAgentThreadsRequest {
                // The limit is at most a page, far below `u32::MAX`.
                page_size: u32::try_from(limit).unwrap_or(u32::MAX),
                page_token: None,
                query: None,
            }))
            .await
            .map_err(ToolError::rpc)?
            .into_inner();
        let page = AgentClosedThreadsPage::try_from(response).map_err(|source| {
            ToolError::InvalidResponse {
                what: "closed threads",
                source,
            }
        })?;
        return Ok(render_closed(&page, vocabulary::now()));
    }
    let feeds = connection.feeds().await?;
    let (snapshot, panes) = tokio::join!(
        feeds.agents(false),
        inherited_pane_listing(&connection.client, caller)
    );
    feeds.close().await;
    let snapshot = snapshot?;
    let caller_pane = caller.pane_on(&snapshot.local, &panes);
    Ok(render_live(&snapshot, caller_pane))
}

/// This machine's panes, which name the multiplexer server whose agents it tracks, when the
/// caller inherited a pane; a caller in another server's pane has none there.
async fn inherited_pane_listing(client: &MimuxClient, caller: &Caller<'_>) -> panes::PaneListing {
    if caller.environment_pane().is_none() {
        return panes::PaneListing::default();
    }
    panes::list(client, None).await.unwrap_or_default()
}

/// The agents `snapshot` lists for this machine, or for `host`; none while a host is pending or
/// unreachable.
pub(crate) fn host_agents<'a>(
    snapshot: &'a AgentsSnapshot,
    host: Option<&RemoteHost>,
) -> &'a [AgentStatus] {
    match host {
        None => snapshot.local.as_slice(),
        Some(host) => snapshot
            .remote_hosts
            .iter()
            .find(|observed| &observed.host == host)
            .map_or_default(|observed| observed_agents(&observed.observation)),
    }
}

/// The agents a host's observation lists; none while it is pending or unreachable.
pub(crate) fn observed_agents(observation: &RemoteHostAgentsObservation) -> &[AgentStatus] {
    match observation {
        RemoteHostAgentsObservation::Observed(agents) => agents.as_slice(),
        RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Unreachable(_) => &[],
    }
}

fn render_live(snapshot: &AgentsSnapshot, caller_pane: Option<TerminalPaneId>) -> String {
    let mut text = String::new();
    for host in &snapshot.remote_hosts {
        match &host.observation {
            RemoteHostAgentsObservation::Observed(_) => {}
            RemoteHostAgentsObservation::Pending => {
                let _ = writeln!(text, "host: {} pending", host.host);
            }
            RemoteHostAgentsObservation::Unreachable(reason) => {
                let _ = writeln!(
                    text,
                    "host: {} unreachable: {}",
                    host.host,
                    vocabulary::reason_text(reason)
                );
            }
        }
    }
    let mut listed = false;
    for agent in snapshot.local.as_slice() {
        let caller = caller_pane == Some(agent.pane);
        render_agent(agent, None, caller, &mut text);
        listed = true;
    }
    for host in &snapshot.remote_hosts {
        for agent in observed_agents(&host.observation) {
            render_agent(agent, Some(&host.host), false, &mut text);
            listed = true;
        }
    }
    if !listed {
        text.push_str("no live agents\n");
    }
    text
}

/// One line per agent, then what a waiting or failed agent needs to be answered.
pub(crate) fn render_agent(
    agent: &AgentStatus,
    host: Option<&RemoteHost>,
    caller: bool,
    text: &mut String,
) {
    let _ = write!(
        text,
        "{} {} {} session={}",
        agent.thread.conversation,
        vocabulary::harness_name(agent.thread.harness),
        vocabulary::agent_state(agent),
        agent.session
    );
    if let Some(host) = host {
        let _ = write!(text, " host={host}");
    }
    let _ = write!(
        text,
        " pane=%{} revision={}",
        agent.pane.get(),
        agent.activity_revision.get()
    );
    if let Some(context) = agent.context {
        let _ = write!(text, " context={}%", context.percent());
    }
    if let Some(tool) = &agent.running_tool {
        let _ = write!(text, " tool={tool}");
    }
    if let Some(step) = &agent.step {
        let step = match (step.code_mode_line(), &step.summary) {
            (Some(line), _) => line,
            (None, Some(summary)) => format!("{}: {summary}", step.tool),
            (None, None) => step.tool.to_string(),
        };
        let _ = write!(text, " step={step:?}");
    }
    if agent.live_subagents > 0 {
        let _ = write!(text, " subagents={}", agent.live_subagents);
    }
    if !agent.tasks.is_empty() {
        let tasks = agent
            .tasks
            .iter()
            .map(|task| task.id.to_string())
            .collect::<Vec<_>>();
        let _ = write!(text, " tasks={}", tasks.join(","));
    }
    if let Some(title) = &agent.title {
        let _ = write!(text, " title={:?}", title.as_ref());
    }
    if caller {
        text.push_str(" caller");
    }
    text.push('\n');
    render_prompt(agent, text);
}

fn render_prompt(agent: &AgentStatus, text: &mut String) {
    let answerable = agent.thread.harness == AgentHarness::ClaudeCode;
    let elsewhere = format!("answer it in session {}", agent.session);
    match &agent.activity {
        AgentActivity::Working => {}
        AgentActivity::Done(_) => {
            if let Some(questions) = &agent.turn_questions {
                render_turn_questions(questions, text);
                let _ = writeln!(
                    text,
                    "  its final message asks these; answer by typing a prompt into session {}",
                    agent.session
                );
            }
        }
        AgentActivity::Waiting(AgentPending::Permission(step)) => {
            let _ = write!(text, "  permission: {}", step.tool);
            if let Some(summary) = &step.summary {
                let _ = write!(text, ": {summary}");
            }
            let hint = if answerable {
                "answer allow or deny"
            } else {
                &elsewhere
            };
            let _ = writeln!(text, "; {hint}");
        }
        AgentActivity::Waiting(AgentPending::Questions(questions)) => {
            render_questions(questions, text);
            let hint = match (answerable, questions.single_choice()) {
                _ if agent.typed_answer.is_some() => {
                    "answer typed, dialog still open; read the pane with session_read and finish \
                     it with session_send"
                }
                (false, _) => &elsewhere,
                (true, Some(_)) => "answer option, or questions with one entry",
                (true, None) => "answer questions, one entry per question in order",
            };
            let _ = writeln!(text, "  {hint}");
        }
        AgentActivity::Waiting(AgentPending::Input(message)) => {
            let _ = writeln!(text, "  input: {message}; {elsewhere}");
        }
        AgentActivity::Errored(failure) => {
            let _ = write!(text, "  failed: {}", failure.kind);
            if let Some(message) = &failure.message {
                let _ = write!(text, ": {message}");
            }
            let hint = if answerable {
                "answer retry"
            } else {
                &elsewhere
            };
            let _ = writeln!(text, "; {hint}");
        }
    }
}

fn render_turn_questions(questions: &AgentTurnQuestions, text: &mut String) {
    for (index, question) in questions.as_slice().iter().enumerate() {
        let kind = match question {
            AgentTurnQuestion::Confirmation(_) => "confirm",
            AgentTurnQuestion::Choice { .. } => "choose",
            AgentTurnQuestion::Open(_) => "open",
        };
        let _ = writeln!(
            text,
            "  turn question {index} ({kind}): {}",
            question.text()
        );
        for (option, label) in question.options().iter().enumerate() {
            let _ = writeln!(text, "    option {option}: {label}");
        }
    }
}

fn render_questions(questions: &AgentQuestions, text: &mut String) {
    for (index, question) in questions.as_slice().iter().enumerate() {
        let _ = write!(text, "  question {index}");
        if question.multi_select() {
            text.push_str(" (several options)");
        }
        if question.shows_previews() {
            text.push_str(" (options only, no text)");
        }
        text.push_str(": ");
        if let Some(header) = question.header() {
            let _ = write!(text, "{header}: ");
        }
        let _ = writeln!(text, "{}", question.text());
        for (option, (label, description)) in question
            .options()
            .iter()
            .zip(question.descriptions())
            .enumerate()
        {
            let _ = write!(text, "    option {option}: {label}");
            if let Some(description) = description {
                let _ = write!(text, " - {description}");
            }
            text.push('\n');
        }
    }
}

fn render_closed(page: &AgentClosedThreadsPage, now: AgentTime) -> String {
    let mut text = String::new();
    for listing in &page.threads {
        render_closed_thread(listing, now, &mut text);
    }
    if page.threads.is_empty() {
        text.push_str("no closed threads\n");
    }
    if page.next.is_some() {
        let _ = writeln!(
            text,
            "more: older closed threads exist; raise limit up to {AGENT_CLOSED_THREADS_PAGE_MAX}"
        );
    }
    text
}

fn render_closed_thread(listing: &AgentThreadListing, now: AgentTime, text: &mut String) {
    let thread = &listing.thread;
    let state = match listing.state {
        AgentThreadReviewState::Closed { at } => {
            format!("closed {}", vocabulary::time_text(at, now))
        }
        AgentThreadReviewState::Open => "open".to_owned(),
        AgentThreadReviewState::AwaitingReview => "awaiting review".to_owned(),
    };
    let _ = write!(
        text,
        "{} {} {state} host={}",
        thread.key.conversation,
        vocabulary::harness_name(thread.key.harness),
        thread.owner
    );
    if let Some(session) = &thread.session {
        let _ = write!(text, " session={session}");
    }
    if let Some(directory) = &thread.working_directory {
        let _ = write!(
            text,
            " directory={}",
            vocabulary::token_value(directory.as_ref())
        );
    }
    let tasks = thread
        .tasks
        .as_slice()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    if !tasks.is_empty() {
        let _ = write!(text, " tasks={}", tasks.join(","));
    }
    if let Some(title) = &thread.title {
        let _ = write!(text, " title={:?}", title.as_ref());
    }
    if listing.stale {
        text.push_str(" stale");
    }
    text.push('\n');
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        RemoteHostConnection, SessionName,
        agents::{
            AgentContextUse, AgentConversationId, AgentFailure, AgentHostName, AgentQuestion,
            AgentStatuses, AgentStep, AgentSubagents, AgentTask, AgentTaskId, AgentTaskIds,
            AgentText, AgentThread, AgentThreadKey, AgentThreadVersion, AgentToolName,
            AgentWorkingDirectory, RemoteHostAgents,
        },
    };

    use super::*;
    use crate::fixtures;

    fn text(value: &str) -> AgentText {
        AgentText::from_text(value).unwrap()
    }

    fn host(name: &str, observation: RemoteHostAgentsObservation) -> RemoteHostAgents {
        RemoteHostAgents {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            observation,
            connection: RemoteHostConnection::default(),
        }
    }

    #[test]
    fn the_limit_doc_states_the_bounds_decoding_applies() {
        assert!(
            fixtures::field_doc::<Parameters>("limit").contains(&format!(
                "up to {AGENT_CLOSED_THREADS_PAGE_MAX}; defaults to {CLOSED_LIMIT_DEFAULT}."
            ))
        );
    }

    #[test]
    fn a_typed_answer_points_to_the_pane_instead_of_another_answer() {
        let question =
            AgentQuestion::try_new(None, text("Which?"), false, vec![text("A"), text("B")])
                .unwrap();
        let typed = AgentStatus {
            typed_answer: Some(mimux_models::agents::AgentTypedAnswer::new(
                AgentTime::from_unix_micros(1),
            )),
            ..fixtures::agent(
                "c-1",
                "mux",
                4,
                AgentActivity::Waiting(AgentPending::Questions(
                    AgentQuestions::try_new(vec![question.clone(), question]).unwrap(),
                )),
            )
        };
        let mut text = String::new();
        render_prompt(&typed, &mut text);
        assert!(
            text.ends_with(
                "  answer typed, dialog still open; read the pane with session_read and finish \
                 it with session_send\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_finished_turns_detected_questions_follow_its_line() {
        use mimux_models::agents::{AgentTurnEnding, AgentTurnQuestionOptions};

        let done = AgentStatus {
            turn_questions: Some(
                AgentTurnQuestions::try_new(vec![
                    AgentTurnQuestion::Choice {
                        text: text("Which store?"),
                        options: AgentTurnQuestionOptions::try_new(vec![
                            text("SQLite"),
                            text("Files"),
                        ])
                        .unwrap(),
                    },
                    AgentTurnQuestion::Confirmation(text("Should I start on step 1?")),
                ])
                .unwrap(),
            ),
            ..fixtures::agent(
                "c-1",
                "mux",
                4,
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            )
        };
        let mut text = String::new();
        render_prompt(&done, &mut text);
        assert_eq!(
            text,
            "  turn question 0 (choose): Which store?\n    option 0: SQLite\n    option 1: \
             Files\n  turn question 1 (confirm): Should I start on step 1?\n  its final message \
             asks these; answer by typing a prompt into session mux\n"
        );
    }

    #[test]
    fn live_agents_show_their_signals_and_what_answers_them() {
        let working = AgentStatus {
            step: Some(AgentStep {
                tool: AgentToolName::from_text("Bash").unwrap(),
                summary: Some(text("cargo test")),
            }),
            running_tool: Some(AgentToolName::from_text("Bash").unwrap()),
            context: Some(AgentContextUse::try_new(42).unwrap()),
            tasks: vec![AgentTask {
                id: AgentTaskId::try_new("MUX-0367".to_owned()).unwrap(),
                summary: None,
            }],
            title: Some(text("Ship the \"MCP\" server")),
            ..fixtures::agent("c-1", "mux", 3, AgentActivity::Working)
        };
        let question = AgentQuestion::try_new(
            Some(text("Scope")),
            text("Which crate?"),
            false,
            vec![text("mimux-mcp"), text("mimux-cli")],
        )
        .unwrap()
        .with_descriptions(vec![Some(text("the new one")), None])
        .unwrap()
        .with_option_previews();
        let asking = fixtures::agent(
            "c-2",
            "mux",
            4,
            AgentActivity::Waiting(AgentPending::Questions(
                AgentQuestions::try_new(vec![question]).unwrap(),
            )),
        );
        let failed = AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::Codex,
                ..fixtures::agent("c-3", "mux", 1, AgentActivity::Working).thread
            },
            ..fixtures::agent(
                "c-3",
                "mux",
                1,
                AgentActivity::Errored(AgentFailure {
                    kind: text("rate_limit"),
                    message: None,
                }),
            )
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![working, asking]).unwrap(),
            remote_hosts: vec![
                host(
                    "gus",
                    RemoteHostAgentsObservation::Observed(
                        AgentStatuses::try_new(vec![failed]).unwrap(),
                    ),
                ),
                host(
                    "nas",
                    RemoteHostAgentsObservation::Unreachable("refused".to_owned()),
                ),
            ],
        };

        assert_eq!(
            render_live(&snapshot, Some(TerminalPaneId::new(3))),
            "host: nas unreachable: refused\n\
             c-1 claude working session=mux pane=%3 revision=7 context=42% tool=Bash \
             step=\"Bash: cargo test\" tasks=MUX-0367 title=\"Ship the \\\"MCP\\\" server\" caller\n\
             c-2 claude waiting session=mux pane=%4 revision=7\n\
             \x20 question 0 (options only, no text): Scope: Which crate?\n\
             \x20   option 0: mimux-mcp - the new one\n\
             \x20   option 1: mimux-cli\n\
             \x20 answer option, or questions with one entry\n\
             c-3 codex failed session=mux host=gus pane=%1 revision=7\n\
             \x20 failed: rate_limit; answer it in session mux\n"
        );
        assert_eq!(
            render_live(&AgentsSnapshot::default(), None),
            "no live agents\n"
        );
    }

    #[test]
    fn closed_threads_show_where_they_ran_and_whether_older_ones_exist() {
        let now = AgentTime::from_unix_micros(1_762_600_000_000_000);
        let thread = AgentThread {
            key: AgentThreadKey {
                harness: AgentHarness::Codex,
                conversation: AgentConversationId::try_new("c-9".to_owned()).unwrap(),
            },
            owner: AgentHostName::try_new("gus".to_owned()).unwrap(),
            version: AgentThreadVersion::default(),
            session: Some(SessionName::try_new("mux".to_owned()).unwrap()),
            pane: TerminalPaneId::new(2),
            working_directory: Some(
                AgentWorkingDirectory::try_new("/src/my mimux".to_owned()).unwrap(),
            ),
            claude_home: None,
            title: Some(text("Review the gate")),
            tasks: AgentTaskIds::try_new(vec![
                AgentTaskId::try_new("MUX-0367".to_owned()).unwrap(),
            ])
            .unwrap(),
            activity: AgentActivity::Done(None),
            typed_answer: None,
            turn_started_at: None,
            activity_changed_at: now,
            reported_at: now,
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: now,
            ended: None,
        };
        let closed_at = AgentTime::from_unix_micros(now.unix_micros() - 90 * 60_000_000);
        let page = AgentClosedThreadsPage {
            threads: vec![AgentThreadListing {
                thread,
                state: AgentThreadReviewState::Closed { at: closed_at },
                stale: true,
            }],
            next: None,
        };

        assert_eq!(
            render_closed(&page, now),
            "c-9 codex closed 2025-11-08 09:36 UTC (1h 30m ago) host=gus session=mux \
             directory=\"/src/my mimux\" tasks=MUX-0367 title=\"Review the gate\" stale\n"
        );
        assert_eq!(
            render_closed(
                &AgentClosedThreadsPage {
                    threads: Vec::new(),
                    next: None,
                },
                now
            ),
            "no closed threads\n"
        );
    }
}
