//! Resume: which ended threads offer it, its confirmation, and the session it opens.

use super::*;
use crate::window_shell::agents::AgentRequestId;

#[test]
fn an_ended_thread_offers_resume_even_while_its_last_session_runs() {
    let orbit = || {
        ended(
            thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
            AgentThreadEndReason::SessionEnd,
            12,
        )
    };
    let resumable = |panel: &AgentsPanel| {
        view(panel, 20)
            .to_review
            .into_iter()
            .find(|row| row.key == local_key("orbit"))
            .unwrap()
            .resumable
    };
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(vec![awaiting(orbit())], Vec::new()));
    assert!(resumable(&panel));

    let mut without_directory = orbit();
    without_directory.working_directory = None;
    panel.observe_threads(history(vec![awaiting(without_directory)], Vec::new()));
    assert!(!resumable(&panel));

    let not_ended = thread("orbit", "tower", AgentActivity::Done(None), 5, 10);
    panel.observe_threads(history(vec![awaiting(not_ended)], Vec::new()));
    assert!(!resumable(&panel));

    // Another agent took over the session after the thread's agent left it.
    let mut neighbor = done("other", 15);
    neighbor.session = session_name("orbit");
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![neighbor]).unwrap(),
        remote_hosts: Vec::new(),
    });
    panel.observe_threads(history(vec![awaiting(orbit())], Vec::new()));
    assert!(
        resumable(&panel),
        "its host resumes it in another session while this one runs"
    );
}

#[test]
fn a_thread_row_names_its_working_directory_for_a_shell_there() {
    let orbit = || thread("orbit", "tower", AgentActivity::Done(None), 5, 10);
    let directory = |panel: &AgentsPanel| {
        view(panel, 20)
            .to_review
            .into_iter()
            .find(|row| row.key == local_key("orbit"))
            .unwrap()
            .working_directory
            .map(|directory| directory.to_string())
    };
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(vec![awaiting(orbit())], Vec::new()));
    assert_eq!(directory(&panel).as_deref(), Some("/work/orbit"));

    let mut without_directory = orbit();
    without_directory.working_directory = None;
    panel.observe_threads(history(vec![awaiting(without_directory)], Vec::new()));
    assert_eq!(directory(&panel), None);
}

#[test]
fn a_closed_thread_that_ended_offers_resume_from_its_menu() {
    let exited = ended(
        thread(
            "orbit",
            "tower",
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            5,
            10,
        ),
        AgentThreadEndReason::SessionEnd,
        12,
    );
    let settled = thread("ember", "tower", AgentActivity::Done(None), 3, 5);
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(exited, 12), closed_at(settled, 6)],
    ));
    panel.toggle_closed();
    let view = view(&panel, 20);
    let resumable: Vec<(String, bool)> = view
        .closed
        .iter()
        .map(|row| (row.session.key(), row.resumable))
        .collect();
    assert_eq!(
        resumable,
        [("orbit".to_owned(), true), ("ember".to_owned(), false)],
        "only a thread that ended can resume"
    );
    assert!(panel.ask_resume(&local_key("orbit")));
    assert_eq!(
        panel.resume_prompt().unwrap().command,
        "claude --resume conversation-orbit"
    );
}

/// A panel listing two ended threads: this machine's orbit, titled, and gus's Codex tide.
fn resumable_threads() -> AgentsPanel {
    let mut panel = panel(Vec::new(), Vec::new());
    let mut orbit = ended(
        thread("orbit", "tower", AgentActivity::Done(None), 5, 10),
        AgentThreadEndReason::ProcessGone,
        12,
    );
    orbit.title = mimux_models::agents::AgentText::from_text("Profile the sync worker");
    let mut tide = ended(
        thread("tide", "gus", AgentActivity::Done(None), 5, 10),
        AgentThreadEndReason::PaneClosed,
        11,
    );
    tide.key.harness = AgentHarness::Codex;
    panel.observe_threads(history(vec![awaiting(orbit), awaiting(tide)], Vec::new()));
    panel
}

fn resumed(
    panel: &mut AgentsPanel,
    id: AgentRequestId,
    session: &str,
    kind: AgentResumedSessionKind,
    minute: i64,
) -> AgentReplyEffect {
    panel.reply(
        AgentReply {
            id,
            outcome: AgentOutcome::Resumed(AgentResumedSession {
                session: session_name(session),
                kind,
            }),
        },
        at(minute),
    )
}

/// Confirms the Resume confirmation, which asks to resume its thread.
fn confirm_resume(panel: &mut AgentsPanel) -> AgentRequest {
    panel.confirm_resume().unwrap()
}

#[test]
fn resuming_asks_first_naming_where_and_how_then_opens_the_session_it_resumed_in() {
    let mut panel = resumable_threads();
    assert!(!panel.ask_resume(&local_key("missing")));
    assert!(panel.resume_prompt().is_none());
    assert!(panel.ask_resume(&local_key("orbit")));
    let prompt = panel.resume_prompt().unwrap();
    assert_eq!(prompt.title, "Profile the sync worker");
    assert_eq!(prompt.host, "this machine (tower)");
    assert_eq!(prompt.directory, "/work/orbit");
    assert_eq!(prompt.command, "claude --resume conversation-orbit");
    assert_eq!(prompt.stage, AgentResumeStage::Ready { error: None });
    assert_eq!(
        view(&panel, 20).resume.as_ref(),
        Some(&prompt),
        "the view carries the confirmation"
    );

    let request = confirm_resume(&mut panel);
    assert_eq!(
        request.kind,
        AgentRequestKind::Resume(mimux_wire::agents::AgentResumeRequest {
            host: None,
            thread: thread_key("orbit"),
        })
    );
    assert!(panel.confirm_resume().is_none(), "one resume at a time");
    assert_eq!(
        panel.resume_prompt().unwrap().stage,
        AgentResumeStage::Resuming
    );
    let effect = resumed(
        &mut panel,
        request.id,
        "orbit-3",
        AgentResumedSessionKind::Project,
        20,
    );
    assert_eq!(
        effect,
        AgentReplyEffect::OpenResumed {
            session: HostSession::from_key("orbit-3").unwrap(),
            kind: AgentResumedSessionKind::Project,
        }
    );
    assert!(panel.resume_prompt().is_none());
    let row = view(&panel, 20)
        .to_review
        .into_iter()
        .find(|row| row.key == local_key("orbit"))
        .unwrap();
    assert_eq!(row.activity, "Resumed in orbit-3");
    assert!(
        !row.resumable,
        "its server refuses another resume for a while"
    );
}

#[test]
fn a_failed_resume_leaves_another_try_and_another_hosts_opens_there() {
    let mut panel = resumable_threads();
    let tide = AgentKey {
        host: Some(host("gus")),
        thread: AgentThreadKey {
            harness: AgentHarness::Codex,
            ..thread_key("tide")
        },
    };
    assert!(panel.ask_resume(&tide));
    let prompt = panel.resume_prompt().unwrap();
    assert_eq!(prompt.host, "gus");
    assert_eq!(prompt.command, "codex resume conversation-tide");
    let request = confirm_resume(&mut panel);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("gus did not answer".to_owned()),
        },
        at(21),
    );
    assert_eq!(
        panel.resume_prompt().unwrap().stage,
        AgentResumeStage::Ready {
            error: Some("gus did not answer".to_owned())
        }
    );

    let request = confirm_resume(&mut panel);
    panel.cancel_resume();
    assert!(panel.resume_prompt().is_none());
    let effect = resumed(
        &mut panel,
        request.id,
        "codex-1",
        AgentResumedSessionKind::Scratch,
        22,
    );
    assert_eq!(
        effect,
        AgentReplyEffect::OpenResumed {
            session: HostSession::from_key("gus:codex-1").unwrap(),
            kind: AgentResumedSessionKind::Scratch,
        },
        "a resume the owner dismissed still opens its session"
    );
}
