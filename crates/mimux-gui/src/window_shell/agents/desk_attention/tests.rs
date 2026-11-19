use mimux_models::agents::{
    AgentActivity, AgentFailure, AgentPending, AgentQuestion, AgentQuestions, AgentStatus,
    AgentStatuses, AgentStep, AgentText, AgentToolName, AgentTypedAnswer, AgentsSnapshot,
};

use super::*;
use crate::{
    server_link::ServerReach,
    test_fixtures::{HeadlessWindow, agent_status, session_tab},
    window_capabilities::WindowCapabilities,
    window_shell::{
        ShellCommand, ShellEvent,
        agents::{AgentRequestKind, inbox::InboxCommand},
    },
};

const MINUTE: i64 = 60 * 1_000_000;

fn text(raw: &str) -> AgentText {
    AgentText::from_text(raw).unwrap()
}

fn agent(name: &str, activity: AgentActivity, changed_minute: i64) -> AgentStatus {
    AgentStatus {
        activity,
        activity_revision: AgentActivityRevision::new(3),
        activity_changed_at: AgentTime::from_unix_micros(changed_minute * MINUTE),
        ..agent_status(name)
    }
}

fn permission() -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Permission(AgentStep {
        tool: AgentToolName::from_text("Bash").unwrap(),
        summary: AgentText::from_text("just test"),
    }))
}

fn question() -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Questions(
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                None,
                text("How should pipelines move?"),
                false,
                vec![text("Shim"), text("Rewrite")],
            )
            .unwrap(),
        ])
        .unwrap(),
    ))
}

fn failed() -> AgentActivity {
    AgentActivity::Errored(AgentFailure {
        kind: text("overloaded"),
        message: None,
    })
}

/// A shown quake holding `atlas` and `quill`, which reports `agents`.
fn quake(agents: Vec<AgentStatus>) -> HeadlessWindow {
    let mut window = HeadlessWindow::new(WindowCapabilities::QUAKE);
    window.restore(vec![session_tab("atlas", None), session_tab("quill", None)]);
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(agents).unwrap(),
        remote_hosts: Vec::new(),
    }));
    window.sent();
    window
}

fn id(window: &HeadlessWindow, session: &str) -> DeskAttentionId {
    window
        .shell
        .desk_attention()
        .entries
        .into_iter()
        .find(|entry| entry.session.key() == session)
        .unwrap()
        .id
}

fn answers(window: &mut HeadlessWindow) -> Vec<(String, AgentAnswer)> {
    window
        .sent()
        .into_iter()
        .filter_map(|event| match event {
            ShellEvent::Agent(request) => match request.kind {
                AgentRequestKind::Answer(answer) => {
                    Some((answer.thread.conversation.to_string(), answer.answer))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn entries_follow_the_inbox_order_with_their_kind_answers_and_whether_they_show() {
    let window = quake(vec![
        agent("lumen", failed(), 1),
        agent("quill", question(), 20),
        agent("atlas", permission(), 10),
    ]);
    let attention = window.shell.desk_attention();
    assert_eq!(attention.mark, Some(SessionMark::NeedsOwner));
    let summary: Vec<_> = attention
        .entries
        .iter()
        .map(|entry| {
            (
                entry.session.key(),
                entry.kind,
                entry.detail.clone(),
                entry
                    .answers
                    .iter()
                    .map(|choice| choice.answer.clone())
                    .collect::<Vec<_>>(),
                entry.since,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "atlas".to_owned(),
                DeskAttentionKind::Permission,
                "just test".to_owned(),
                vec![AgentAnswer::AllowOnce, AgentAnswer::Deny],
                AgentTime::from_unix_micros(10 * MINUTE),
            ),
            (
                "quill".to_owned(),
                DeskAttentionKind::Question,
                "How should pipelines move?".to_owned(),
                vec![AgentAnswer::Option(0), AgentAnswer::Option(1)],
                AgentTime::from_unix_micros(20 * MINUTE),
            ),
            (
                "lumen".to_owned(),
                DeskAttentionKind::Failed,
                "overloaded".to_owned(),
                vec![AgentAnswer::Retry],
                AgentTime::from_unix_micros(MINUTE),
            ),
        ]
    );
    let shown: Vec<_> = attention.entries.iter().map(|entry| entry.shown).collect();
    assert_eq!(shown, [true, false, false], "the quake shows atlas");
    assert_eq!(
        attention.entries[0].id,
        DeskAttentionId::from_request("/claude/conversation-atlas".to_owned()).unwrap()
    );

    let failed_only = quake(vec![agent("lumen", failed(), 1)]);
    assert_eq!(
        failed_only.shell.desk_attention().mark,
        Some(SessionMark::Failed)
    );
    assert_eq!(
        quake(Vec::new()).shell.desk_attention(),
        DeskAttention {
            available: true,
            ..DeskAttention::default()
        }
    );
    assert!(
        !HeadlessWindow::new(WindowCapabilities::QUAKE)
            .shell
            .desk_attention()
            .available,
        "a quake that has not heard its agents cannot say what waits"
    );
}

#[test]
fn a_hidden_quake_shows_no_entry_and_a_lost_server_publishes_none_unavailable() {
    let mut window = quake(vec![agent("atlas", permission(), 10)]);
    window.shell.set_window_visible(false);
    assert!(!window.shell.desk_attention().entries[0].shown);
    window.shell.set_window_visible(true);
    assert!(window.shell.desk_attention().entries[0].shown);

    window.shell.set_server_reach(ServerReach::Lost {
        cause: "connection refused".to_owned(),
        retry_at: std::time::Instant::now(),
    });
    assert_eq!(window.shell.desk_attention(), DeskAttention::default());
    let atlas = DeskAttentionId::from_request("/claude/conversation-atlas".to_owned()).unwrap();
    assert_eq!(
        window.shell.show_desk_attention(&atlas),
        Err(DeskAttentionRefusal::Unavailable)
    );
}

#[test]
fn answers_reach_the_current_wait_only_when_its_row_offers_them() {
    let mut window = quake(vec![
        agent("atlas", permission(), 10),
        agent("quill", question(), 20),
    ]);
    let atlas = id(&window, "atlas");
    let quill = id(&window, "quill");
    let current = AgentActivityRevision::new(3);
    let shell = &mut window.shell;
    assert_eq!(
        shell.answer_desk_attention(
            &atlas,
            AgentActivityRevision::new(2),
            AgentAnswer::AllowOnce
        ),
        Err(DeskAttentionRefusal::Stale)
    );
    assert_eq!(
        shell.answer_desk_attention(&atlas, current, AgentAnswer::Retry),
        Err(DeskAttentionRefusal::NotOffered)
    );
    let unknown = DeskAttentionId::from_request("/claude/conversation-gone".to_owned()).unwrap();
    assert_eq!(
        shell.answer_desk_attention(&unknown, current, AgentAnswer::Deny),
        Err(DeskAttentionRefusal::Absent)
    );
    assert_eq!(
        shell.answer_desk_attention(&atlas, current, AgentAnswer::Deny),
        Ok(())
    );
    assert_eq!(
        shell.answer_desk_attention(&quill, current, AgentAnswer::Option(1)),
        Ok(())
    );
    assert_eq!(
        answers(&mut window),
        [
            ("conversation-atlas".to_owned(), AgentAnswer::Deny),
            ("conversation-quill".to_owned(), AgentAnswer::Option(1)),
        ]
    );
    assert!(DeskAttentionId::from_request("x".repeat(2000)).is_none());
}

#[test]
fn a_typed_answer_offers_no_answers_and_points_to_its_terminal() {
    let mut window = quake(vec![AgentStatus {
        typed_answer: Some(AgentTypedAnswer::new(AgentTime::from_unix_micros(
            21 * MINUTE,
        ))),
        ..agent("quill", question(), 20)
    }]);
    let attention = window.shell.desk_attention();
    assert_eq!(attention.entries.len(), 1);
    let entry = &attention.entries[0];
    assert_eq!(
        (
            entry.kind,
            entry.detail.as_str(),
            entry.answers.as_slice(),
            entry.answer_typed
        ),
        (
            DeskAttentionKind::Question,
            "How should pipelines move?",
            &[][..],
            true
        )
    );
    let quill = entry.id.clone();
    assert_eq!(
        window.shell.answer_desk_attention(
            &quill,
            AgentActivityRevision::new(3),
            AgentAnswer::Option(1)
        ),
        Err(DeskAttentionRefusal::NotOffered)
    );
    assert_eq!(answers(&mut window), []);
}

#[test]
fn showing_an_entry_closes_the_sheet_and_shows_its_session() {
    let mut window = quake(vec![
        agent("atlas", permission(), 10),
        agent("quill", question(), 20),
    ]);
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    let quill = id(&window, "quill");
    assert_eq!(window.shell.show_desk_attention(&quill), Ok(()));
    assert!(!window.shell.agents_inbox_strip().unwrap().open);
    let shown: Vec<_> = window
        .shell
        .desk_attention()
        .entries
        .iter()
        .map(|entry| (entry.session.key(), entry.shown))
        .collect();
    assert_eq!(
        shown,
        [("atlas".to_owned(), false), ("quill".to_owned(), true)]
    );
}
