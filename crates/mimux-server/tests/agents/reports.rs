//! Reported agents on this host: hooks drive their status, Clawd's signals ride along, and
//! answers are typed into their panes.

use std::time::Duration;

use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentAnswer, AgentContextTokens, AgentEvent, AgentFailure, AgentPending,
        AgentQuestion, AgentQuestions, AgentSessionStartSource, AgentStatusLine, AgentSubagent,
        AgentSubagentId, AgentText, AgentToolUseId, AgentTurnEnding,
    },
};
use mimux_wire::pb;
use prost::Message as _;
use tonic::Code;

use super::{AgentFixture, AgentsWatch, fixture, local_agent, snapshot_where, step, watch};

#[tokio::test]
async fn reported_agents_follow_their_hooks_and_take_answers() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    fixture
        .report(
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        )
        .await
        .unwrap();
    fixture
        .report(2, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            3,
            AgentEvent::PermissionRequested(step("Bash", "just test")),
        )
        .await
        .unwrap();
    let waiting = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| {
            matches!(agent.activity, AgentActivity::Waiting(_))
                && agent
                    .tasks
                    .first()
                    .is_some_and(|task| task.summary.is_some())
        })
    })
    .await;
    let agent = local_agent(&waiting).unwrap();
    assert_eq!(
        agent.session,
        SessionName::try_new("work".to_owned()).unwrap()
    );
    assert_eq!(
        agent.activity,
        AgentActivity::Waiting(AgentPending::Permission(step("Bash", "just test")))
    );
    assert_eq!(
        agent.tasks[0].summary.as_ref().unwrap().title.as_ref(),
        "agents: report state"
    );
    let revision = agent.activity_revision.get();

    let stale = fixture
        .answer(None, revision - 1, AgentAnswer::AllowOnce)
        .await;
    assert_eq!(stale.unwrap_err().code(), Code::FailedPrecondition);
    let mismatched = fixture.answer(None, revision, AgentAnswer::Retry).await;
    assert_eq!(mismatched.unwrap_err().code(), Code::FailedPrecondition);
    fixture
        .answer(None, revision, AgentAnswer::AllowOnce)
        .await
        .unwrap();
    assert!(
        fixture.file("keys").contains("send-keys -t %3 1"),
        "{}",
        fixture.file("keys")
    );
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity == AgentActivity::Working)
    })
    .await;

    let elsewhere = fixture
        .report_from(
            "/tmp/other/default",
            4,
            AgentEvent::TurnStopped {
                background_subagents: None,
                message: None,
            },
        )
        .await;
    assert_eq!(elsewhere.unwrap_err().code(), Code::FailedPrecondition);

    fixture.write_panes("%4\twork\t1\tzsh\t\n");
    snapshot_where(&mut stream, |snapshot| snapshot.local.as_slice().is_empty()).await;
    let gone = fixture.answer(None, revision, AgentAnswer::Deny).await;
    assert_eq!(gone.unwrap_err().code(), Code::NotFound);
}

#[tokio::test]
async fn a_turn_that_lost_its_connection_continues_once_its_wait_passed() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    fixture
        .report(1, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    // Reported long ago, so the wait after the failure has passed.
    fixture
        .report(
            2,
            AgentEvent::TurnFailed(AgentFailure {
                kind: AgentText::from_text("server_error").unwrap(),
                message: AgentText::from_text("API Error: Connection error."),
            }),
        )
        .await
        .unwrap();
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity == AgentActivity::Working)
    })
    .await;
    assert!(
        fixture.file("keys").contains("continue"),
        "{}",
        fixture.file("keys")
    );
}

#[tokio::test]
async fn reported_agents_carry_clawds_signals() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    fixture
        .report(1, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            2,
            AgentEvent::ToolStarted {
                step: step("Agent", "Survey"),
                tool_use: AgentToolUseId::try_new("toolu_1".to_owned()).ok(),
                subagent: None,
            },
        )
        .await
        .unwrap();
    fixture
        .report(
            3,
            AgentEvent::SubagentStarted(AgentSubagent {
                id: AgentSubagentId::try_new("a1".to_owned()).unwrap(),
                agent_type: None,
            }),
        )
        .await
        .unwrap();
    fixture
        .report(
            4,
            AgentEvent::StatusMeasured(AgentStatusLine {
                context_tokens: Some(AgentContextTokens::new(150_000)),
                session_name: AgentText::from_text("orchard"),
                ..AgentStatusLine::default()
            }),
        )
        .await
        .unwrap();
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.title.is_some())
    })
    .await;
    let agent = local_agent(&snapshot).unwrap();
    assert_eq!(
        agent.running_tool.as_ref().map(AsRef::as_ref),
        Some("Agent")
    );
    assert_eq!(agent.live_subagents, 1);
    assert_eq!(agent.context_tokens, Some(AgentContextTokens::new(150_000)));

    fixture
        .report(
            5,
            AgentEvent::TurnStopped {
                background_subagents: None,
                message: None,
            },
        )
        .await
        .unwrap();
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.running_tool.is_none())
    })
    .await;
    let agent = local_agent(&snapshot).unwrap();
    assert_eq!(
        agent.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    assert!(agent.is_delegating());
}

const QUESTION_TOOL_USE: &str = "toolu_q";
/// Claude Code's dialog for the call `ask_questions` reports, on its first question.
const QUESTION_SCREEN: &str = "● Planting\n──────────\n  │ Which?\n  ❯ 1. Loam\n    2. Clay\n";

/// Reports a turn that asks a single-select and a multi-select question in one call, and returns
/// the revision its wait shows.
pub(super) async fn ask_questions(fixture: &AgentFixture, stream: &mut AgentsWatch) -> u64 {
    let text = |raw: &str| AgentText::from_text(raw).unwrap();
    let question = |multi_select, options: &[&str]| {
        AgentQuestion::try_new(
            None,
            text("Which?"),
            multi_select,
            options.iter().map(|option| text(option)).collect(),
        )
        .unwrap()
    };
    fixture
        .report(1, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            2,
            AgentEvent::QuestionsAsked {
                questions: AgentQuestions::try_new(vec![
                    question(false, &["Loam", "Clay"]),
                    question(true, &["Beans", "Corn"]),
                ])
                .unwrap(),
                tool_use: AgentToolUseId::try_new(QUESTION_TOOL_USE.to_owned()).ok(),
            },
        )
        .await
        .unwrap();
    fixture.show_screen(QUESTION_SCREEN);
    let waiting = snapshot_where(stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity.needs_owner())
    })
    .await;
    local_agent(&waiting).unwrap().activity_revision.get()
}

/// Reports Claude Code's hook for the question call's end, as submitting its dialog fires.
async fn finish_question_call(fixture: &AgentFixture, at: i64) {
    fixture
        .report(
            at,
            AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new(QUESTION_TOOL_USE.to_owned()).ok(),
                interrupted: false,
                subagent: None,
            },
        )
        .await
        .unwrap();
}

async fn keys_typed(fixture: &AgentFixture, count: usize) {
    while fixture.file("keys").lines().count() < count {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub(super) fn whole_call(text: &str) -> AgentAnswer {
    AgentAnswer::Questions(text.parse().unwrap())
}

pub(super) fn dialog_open(status: &tonic::Status) -> bool {
    status.code() == Code::FailedPrecondition
        && pb::ErrorDetail::decode(status.details())
            .is_ok_and(|detail| detail.reason() == pb::ErrorReason::AgentDialogOpen)
}

#[tokio::test]
async fn a_whole_question_call_is_typed_one_key_at_a_time_and_answered_once_its_call_ends() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    let revision = ask_questions(&fixture, &mut stream).await;

    let mismatched = fixture.answer(None, revision, whole_call("1")).await;
    assert_eq!(mismatched.unwrap_err().code(), Code::FailedPrecondition);
    let submitted = async {
        tokio::time::timeout(Duration::from_secs(10), keys_typed(&fixture, 8))
            .await
            .unwrap();
        finish_question_call(&fixture, 3).await;
    };
    let (answered, ()) = tokio::join!(
        fixture.answer(None, revision, whole_call("1;0:Peas%20early")),
        submitted
    );
    answered.unwrap();
    assert_eq!(
        fixture.file("keys").lines().collect::<Vec<_>>(),
        [
            "send-keys -t %3 2",
            "send-keys -t %3 1",
            "send-keys -t %3 Down",
            "send-keys -t %3 Down",
            "send-keys -t %3 -l -- Peas early",
            "send-keys -t %3 Down",
            "send-keys -t %3 Enter",
            "send-keys -t %3 1",
        ]
    );
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| {
            agent.activity == AgentActivity::Working && agent.typed_answer.is_none()
        })
    })
    .await;
}

#[tokio::test]
async fn an_answer_to_a_dialog_the_terminal_does_not_show_types_nothing() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    let revision = ask_questions(&fixture, &mut stream).await;
    fixture.show_screen("──────────\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n");

    let refused = fixture
        .answer(None, revision, whole_call("1;0"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition);
    assert_eq!(
        pb::ErrorDetail::decode(refused.details()).unwrap().reason(),
        pb::ErrorReason::AgentDialogNotShown
    );
    assert_eq!(fixture.file("keys"), "");
}

#[tokio::test]
async fn a_question_dialog_left_open_keeps_its_prompt_and_refuses_another_answer() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    let revision = ask_questions(&fixture, &mut stream).await;

    let still_open = fixture
        .answer(None, revision, whole_call("1;0"))
        .await
        .unwrap_err();
    assert!(dialog_open(&still_open), "{still_open:?}");
    let typed = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.typed_answer.is_some())
    })
    .await;
    let agent = local_agent(&typed).unwrap();
    assert!(matches!(
        agent.activity,
        AgentActivity::Waiting(AgentPending::Questions(_))
    ));
    assert_eq!(agent.activity_revision.get(), revision);
    let keys = fixture.file("keys");

    let retyped = fixture
        .answer(None, revision, whole_call("0;1"))
        .await
        .unwrap_err();
    assert!(dialog_open(&retyped), "{retyped:?}");
    assert_eq!(fixture.file("keys"), keys, "a refused answer types nothing");

    finish_question_call(&fixture, 3).await;
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| {
            agent.activity == AgentActivity::Working && agent.typed_answer.is_none()
        })
    })
    .await;
}
