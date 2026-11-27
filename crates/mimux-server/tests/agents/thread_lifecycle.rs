//! How threads leave and return to review on one server: an exit after a finished turn closes its
//! thread, deleting a session closes the threads that finished in it, the history lists the newest
//! closed threads, and a thread whose agent stopped resumes in a new session.

use mimux_models::{
    SessionName,
    agents::{
        AGENT_THREAD_SEARCH_WORDS_MAX, AGENT_THREADS_CLOSED_SHOWN, AgentConversationId, AgentEvent,
        AgentHarness, AgentReport, AgentResumedSession, AgentResumedSessionKind,
        AgentSessionEndReason, AgentSessionStartSource, AgentTaskIds, AgentThreadKey,
        AgentThreadListing, AgentThreadReviewState, AgentTime, AgentWorkingDirectory, ClaudeHome,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{
    agents::{AgentResumeRequest, session_environment::AgentReportPanes},
    pb::{self, terminal_session_service_client::TerminalSessionServiceClient},
};
use tonic::Code;

use super::{
    AgentFixture, fixture, install, local_agent, snapshot_where,
    sync::{now_micros, threads_where, watch_threads},
    thread, watch,
};

/// Lists the panes in `panes` and the sessions in `sessions` beside it, finds no session by
/// name, and records each session it creates in `created` and typed keys in `keys`.
const RESUME_TMUX_FIXTURE: &str = r#"
root=$(dirname "$0")
case "$*" in
  *list-panes*) cat "$root/panes" ;;
  *list-sessions*) cat "$root/sessions" 2>/dev/null ;;
  *has-session*) exit 1 ;;
  *new-session*) printf '%s\n' "$*" >> "$root/created" ;;
  *send-keys*) printf '%s\n' "$*" >> "$root/keys" ;;
esac
"#;

/// Runs the command after `--` as `systemd-run --scope` would, in place.
const SCOPE_FIXTURE: &str = r#"
while [ "$1" != -- ]; do shift; done
shift
exec "$@"
"#;

fn conversation(raw: &str) -> AgentThreadKey {
    AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new(raw.to_owned()).unwrap(),
    }
}

impl AgentFixture {
    /// Reports `events` for `thread` in pane `pane`, a microsecond apart from `at`.
    async fn report_turn(
        &self,
        thread: &AgentThreadKey,
        pane: u32,
        at: i64,
        events: &[AgentEvent],
    ) {
        for (offset, event) in (0..).zip(events) {
            self.report_as(
                &self.socket(),
                thread.clone(),
                pane,
                at + offset,
                event.clone(),
            )
            .await
            .unwrap();
        }
    }
}

fn finished() -> Vec<AgentEvent> {
    vec![
        AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        AgentEvent::PromptSubmitted,
        AgentEvent::TurnStopped {
            background_subagents: None,
            message: None,
        },
    ]
}

fn state_of(
    listings: &[AgentThreadListing],
    thread: &AgentThreadKey,
) -> Option<AgentThreadReviewState> {
    listings
        .iter()
        .find(|listing| listing.thread.key == *thread)
        .map(|listing| listing.state)
}

#[tokio::test]
async fn deleting_a_session_or_exiting_after_a_finished_turn_closes_a_thread_and_the_rest_wait_for_review()
 {
    let fixture = fixture(None).await;
    fixture.write_panes(
        "%3\twork\t1\tclaude\tClaude\n%4\twork\t0\tclaude\tClaude\n%5\twork\t0\tclaude\tClaude\n%6\tnotes\t1\tclaude\tClaude\n%7\tnotes\t0\tclaude\tClaude\n",
    );
    let (done, working, exited, quit, crashed) = (
        conversation("done-1"),
        conversation("working-1"),
        conversation("exited-1"),
        conversation("quit-1"),
        conversation("crashed-1"),
    );
    let at = now_micros();
    fixture.report_turn(&done, 3, at, &finished()).await;
    fixture
        .report_turn(
            &working,
            4,
            at,
            &[
                AgentEvent::SessionStarted(AgentSessionStartSource::Other),
                AgentEvent::PromptSubmitted,
            ],
        )
        .await;
    let mut exited_turn = finished();
    exited_turn.push(AgentEvent::SessionEnded(AgentSessionEndReason::Other));
    fixture.report_turn(&exited, 5, at, &exited_turn).await;
    // It quits mid-turn, which leaves its unfinished work to review.
    fixture
        .report_turn(
            &quit,
            7,
            at,
            &[
                AgentEvent::SessionStarted(AgentSessionStartSource::Other),
                AgentEvent::PromptSubmitted,
                AgentEvent::SessionEnded(AgentSessionEndReason::Other),
            ],
        )
        .await;
    fixture.report_turn(&crashed, 6, at, &finished()).await;
    let mut agents = watch(&fixture, true).await;
    snapshot_where(&mut agents, |snapshot| snapshot.local.as_slice().len() == 3).await;

    // Its pane closes without anyone deleting its session, as a crash leaves it.
    fixture.write_panes("%3\twork\t1\tclaude\tClaude\n%4\twork\t0\tclaude\tClaude\n");
    snapshot_where(&mut agents, |snapshot| snapshot.local.as_slice().len() == 2).await;
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .delete_terminal_session(pb::DeleteTerminalSessionRequest {
            session_name: "work".to_owned(),
            host: None,
        })
        .await
        .unwrap();
    fixture.write_panes("");
    snapshot_where(&mut agents, |snapshot| local_agent(snapshot).is_none()).await;

    let mut threads = watch_threads(&fixture).await;
    let history = threads_where(&mut threads, |history| {
        [&done, &exited]
            .iter()
            .all(|thread| state_of(&history.closed, thread).is_some())
            && [&working, &quit, &crashed].iter().all(|thread| {
                state_of(&history.unclosed, thread) == Some(AgentThreadReviewState::AwaitingReview)
            })
    })
    .await;
    for thread in [&done, &exited] {
        assert!(
            matches!(
                state_of(&history.closed, thread),
                Some(AgentThreadReviewState::Closed { .. })
            ),
            "{thread:?}"
        );
    }
}

#[tokio::test]
async fn the_history_lists_the_newest_closed_threads_and_marks_older_ones_unlisted() {
    let fixture = fixture(None).await;
    let at = now_micros();
    let threads: Vec<_> = (0..=AGENT_THREADS_CLOSED_SHOWN)
        .map(|index| conversation(&format!("closed-{index}")))
        .collect();
    for (offset, thread) in (0..).zip(&threads) {
        // Each takes the pane over from the one before, which ends it.
        fixture
            .report_turn(thread, 3, at + offset * 10, &finished())
            .await;
    }
    for thread in &threads {
        fixture
            .agents()
            .close_agent_thread(pb::CloseAgentThreadRequest {
                thread: Some(thread.into()),
            })
            .await
            .unwrap();
    }

    let mut watch = watch_threads(&fixture).await;
    let history = threads_where(&mut watch, |history| {
        history.closed.len() == AGENT_THREADS_CLOSED_SHOWN && history.hosts[0].closed_unlisted
    })
    .await;
    assert_eq!(history.unclosed, []);
    // Closed one after the other, the first is the one left unlisted.
    assert_eq!(state_of(&history.closed, &threads[0]), None);

    let search = |query: String| {
        let mut agents = fixture.agents();
        async move {
            agents
                .list_closed_agent_threads(pb::ListClosedAgentThreadsRequest {
                    page_size: 0,
                    page_token: None,
                    query: Some(query),
                })
                .await
        }
    };
    let host = history.hosts[0].host.to_string();
    let found = search(host.to_uppercase()).await.unwrap().into_inner();
    assert_eq!(found.threads.len(), threads.len());
    let missed = search(format!("{host} elsewhere"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(missed.threads, []);
    let refused = search("w ".repeat(AGENT_THREAD_SEARCH_WORDS_MAX + 1))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument);
}

/// Asks to resume the fixture thread once its agent shows and the store committed its row,
/// which follows the report: until then a resume finds no thread.
async fn assert_resume_of_the_live_thread_is_refused(fixture: &AgentFixture) {
    let mut agents = watch(fixture, true).await;
    snapshot_where(&mut agents, |snapshot| local_agent(snapshot).is_some()).await;
    let mut threads = watch_threads(fixture).await;
    threads_where(&mut threads, |history| {
        state_of(&history.unclosed, &thread()).is_some()
    })
    .await;
    let resume = AgentResumeRequest {
        host: None,
        thread: thread(),
    };
    let refused = fixture
        .agents()
        .resume_agent_thread(pb::ResumeAgentThreadRequest::from(&resume))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
}

#[tokio::test]
async fn a_stopped_thread_resumes_once_in_its_last_session_with_its_command_and_a_live_one_is_refused()
 {
    let fixture = fixture(None).await;
    std::fs::write(fixture.bin().join("tmux.fixture"), RESUME_TMUX_FIXTURE).unwrap();
    // Starts tmux directly, so a new session never reaches the user's service manager.
    install(&fixture.bin(), "systemd-run", SCOPE_FIXTURE);
    let directory = fixture.root.path().join("orchard");
    std::fs::create_dir(&directory).unwrap();
    let directory = directory.to_str().unwrap().to_owned();
    let at = now_micros();
    let mut finished = finished();
    finished.push(AgentEvent::SessionEnded(AgentSessionEndReason::Other));
    for (offset, event) in (0..).zip(finished) {
        let request = AgentReport {
            thread: thread(),
            pane: AgentReportPanes::tmux(fixture.socket(), TerminalPaneId::new(3)),
            observed_at: AgentTime::from_unix_micros(at + offset),
            tasks: AgentTaskIds::default(),
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            working_directory: AgentWorkingDirectory::try_new(directory.clone()).ok(),
            event,
        };
        if matches!(request.event, AgentEvent::SessionEnded(_)) {
            assert_resume_of_the_live_thread_is_refused(&fixture).await;
        }
        fixture
            .agents()
            .report_agent_event(pb::ReportAgentEventRequest::from(&request))
            .await
            .unwrap();
    }
    // Its exit after a finished turn closed it, and a closed thread resumes too.
    let mut threads = watch_threads(&fixture).await;
    threads_where(&mut threads, |history| {
        history
            .closed
            .iter()
            .any(|listing| listing.thread.key == thread() && listing.thread.ended.is_some())
    })
    .await;

    let resumed = fixture
        .agents()
        .resume_agent_thread(pb::ResumeAgentThreadRequest::from(&AgentResumeRequest {
            host: None,
            thread: thread(),
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        AgentResumedSession::try_from(resumed).unwrap(),
        AgentResumedSession {
            session: SessionName::try_new("work".to_owned()).unwrap(),
            kind: AgentResumedSessionKind::Scratch,
        }
    );
    let again = fixture
        .agents()
        .resume_agent_thread(pb::ResumeAgentThreadRequest::from(&AgentResumeRequest {
            host: None,
            thread: thread(),
        }))
        .await
        .unwrap_err();
    assert_eq!(again.code(), Code::FailedPrecondition, "{again:?}");
    let created = fixture.file("created");
    assert!(
        created.contains(&format!("new-session -d -s work -c {directory}")),
        "{created}"
    );
    assert_eq!(
        fixture.file("keys").lines().collect::<Vec<_>>(),
        [
            "send-keys -t =work: -l -- CLAUDE_CONFIG_DIR=/home/ana/.claude-work claude --resume conversation-1 ; send-keys -t =work: Enter"
        ]
    );
}
