//! Close and Reopen: rows move while the server saves the review, and the thread history settles
//! them.

use super::{super::needing, *};

#[test]
fn closing_moves_a_row_immediately_and_the_history_settles_it() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    panel.observe_threads(history(
        vec![awaiting(thread(
            "ember",
            "tower",
            AgentActivity::Done(None),
            3,
            20,
        ))],
        Vec::new(),
    ));
    let row = view(&panel, 30).to_review[0].clone();

    assert_eq!(panel.to_review(), 1);
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Close(row.key.thread.clone())
    );
    assert!(
        panel.close_thread(&row.key, row.revision, at(30)).is_none(),
        "one review at a time"
    );
    let pending = view(&panel, 30);
    assert_eq!(pending.to_review, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&pending.closed), ["ember"]);
    assert!(pending.closed[0].reviewing);
    assert_eq!(panel.to_review(), 0);
    assert!(panel.reopen_thread(&row.key).is_none());
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );
    let moved = view(&panel, 32);
    assert_eq!(moved.to_review.len(), 0);
    assert_eq!(sessions(&moved.closed), ["ember"]);
    assert_eq!(moved.closed[0].elapsed, "2m ago");
    assert!(!moved.closed[0].reviewing);

    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(
            thread("ember", "tower", AgentActivity::Done(None), 3, 20),
            31,
        )],
    ));
    assert_eq!(sessions(&view(&panel, 33).closed), ["ember"]);

    // A new turn bumps its revision past the review, so it works again.
    let mut working = agent("ember", AgentActivity::Working, 40);
    working.activity_revision = AgentActivityRevision::new(4);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![working]).unwrap(),
        remote_hosts: Vec::new(),
    });
    let reopened = view(&panel, 41);
    assert_eq!(sessions(&reopened.working), ["ember"]);
    assert_eq!(reopened.closed.len(), 0);
}

#[test]
fn a_close_the_history_has_not_confirmed_still_yields_to_a_new_turn() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let row = view(&panel, 30).to_review[0].clone();
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );
    assert_eq!(sessions(&view(&panel, 31).closed), ["ember"]);
    let mut answered = done("ember", 45);
    answered.activity_revision = AgentActivityRevision::new(5);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![answered]).unwrap(),
        remote_hosts: Vec::new(),
    });
    assert_eq!(sessions(&view(&panel, 46).to_review), ["ember"]);
}

#[test]
fn a_failed_close_restores_its_row_and_says_why() {
    let mut panel = panel(vec![agent("fern", failed(), 20)], Vec::new());
    let row = needing(&view(&panel, 30))[0].clone();
    assert_eq!(row.review_action(), Some(AgentReviewAction::Close));
    assert_eq!(panel.needs_owner(), 1);
    let request = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    assert_eq!(sessions(&view(&panel, 30).closed), ["fern"]);
    assert_eq!(panel.needs_owner(), 0);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Failed("the server is restarting".to_owned()),
        },
        at(30),
    );
    let view = view(&panel, 30);
    let row = &needing(&view)[0];
    assert_eq!(
        row.ask.as_ref().and_then(|ask| ask.notice.as_deref()),
        Some("Couldn't close it: the server is restarting")
    );
    assert_eq!(view.closed.len(), 0);
    assert_eq!(panel.needs_owner(), 1);
}

#[test]
fn reopening_moves_a_closed_row_back_to_review() {
    let mut panel = panel(Vec::new(), Vec::new());
    let ember = thread("ember", "tower", AgentActivity::Done(None), 3, 20);
    panel.observe_threads(history(Vec::new(), vec![closed_at(ember.clone(), 25)]));
    let row = view(&panel, 30).closed[0].clone();
    assert_eq!(row.review_action(), Some(AgentReviewAction::Reopen));
    assert!(!row.resumable);

    let request = panel.reopen_thread(&row.key).unwrap();
    assert_eq!(
        request.kind,
        AgentRequestKind::Reopen(row.key.thread.clone())
    );
    assert_eq!(sessions(&view(&panel, 30).to_review), ["ember"]);
    assert!(view(&panel, 30).to_review[0].reviewing);
    panel.reply(
        AgentReply {
            id: request.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    assert_eq!(sessions(&view(&panel, 30).to_review), ["ember"]);
    panel.observe_threads(history(vec![awaiting(ember)], Vec::new()));
    let view = view(&panel, 31);
    assert_eq!(sessions(&view.to_review), ["ember"]);
    assert_eq!(view.closed.len(), 0);
}

#[test]
fn pending_reviews_survive_history_updates_and_yield_to_new_activity() {
    let mut panel = panel(vec![done("ember", 20), done("orbit", 21)], Vec::new());
    let initial = || {
        history(
            vec![
                awaiting(thread("ember", "tower", AgentActivity::Done(None), 3, 20)),
                awaiting(thread("orbit", "tower", AgentActivity::Done(None), 3, 21)),
            ],
            Vec::new(),
        )
    };
    panel.observe_threads(initial());
    let rows = view(&panel, 30).to_review;
    let ember = rows
        .iter()
        .find(|row| row.key == local_key("ember"))
        .unwrap();
    let orbit = rows
        .iter()
        .find(|row| row.key == local_key("orbit"))
        .unwrap();
    let ember_close = panel
        .close_thread(&ember.key, ember.revision, at(30))
        .unwrap();
    let orbit_close = panel
        .close_thread(&orbit.key, orbit.revision, at(31))
        .unwrap();
    panel.observe_threads(initial());
    assert_eq!(sessions(&view(&panel, 31).closed), ["orbit", "ember"]);
    assert_eq!(panel.to_review(), 0);

    let mut next_turn = done("ember", 32);
    next_turn.activity_revision = AgentActivityRevision::new(4);
    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![next_turn, done("orbit", 21)]).unwrap(),
        remote_hosts: Vec::new(),
    });
    assert_eq!(sessions(&view(&panel, 32).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);

    panel.reply(
        AgentReply {
            id: ember_close.id,
            outcome: AgentOutcome::Done,
        },
        at(33),
    );
    panel.reply(
        AgentReply {
            id: orbit_close.id,
            outcome: AgentOutcome::Failed("review was not saved".to_owned()),
        },
        at(33),
    );
    let settled = view(&panel, 33);
    assert_eq!(settled.closed, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&settled.to_review), ["ember", "orbit"]);
    assert_eq!(panel.to_review(), 2);
    assert!(settled.to_review.iter().all(|row| !row.reviewing));
}

#[test]
fn a_failed_reopen_restores_the_previously_confirmed_close() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let row = view(&panel, 30).to_review[0].clone();
    let close = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: close.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    let reopen = panel.reopen_thread(&row.key).unwrap();
    assert_eq!(sessions(&view(&panel, 31).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);

    panel.reply(
        AgentReply {
            id: reopen.id,
            outcome: AgentOutcome::Failed("the server is restarting".to_owned()),
        },
        at(31),
    );
    let restored = view(&panel, 31);
    assert_eq!(restored.to_review, [] as [AgentRowView; 0]);
    assert_eq!(sessions(&restored.closed), ["ember"]);
    assert_eq!(panel.to_review(), 0);
    assert_eq!(
        restored.closed[0].notice.as_deref(),
        Some("Couldn't reopen it: the server is restarting")
    );
}

#[test]
fn a_reopen_acknowledgement_survives_the_previous_closes_delayed_history() {
    let mut panel = panel(vec![done("ember", 20)], Vec::new());
    let ember = thread("ember", "tower", AgentActivity::Done(None), 3, 20);
    panel.observe_threads(history(vec![awaiting(ember.clone())], Vec::new()));
    let row = view(&panel, 30).to_review[0].clone();
    let close = panel.close_thread(&row.key, row.revision, at(30)).unwrap();
    panel.reply(
        AgentReply {
            id: close.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    let reopen = panel.reopen_thread(&row.key).unwrap();
    panel.reply(
        AgentReply {
            id: reopen.id,
            outcome: AgentOutcome::Done,
        },
        at(31),
    );

    panel.observe(mimux_models::agents::AgentsSnapshot {
        local: AgentStatuses::try_new(vec![done("ember", 20)]).unwrap(),
        remote_hosts: Vec::new(),
    });
    panel.observe_threads(history(Vec::new(), vec![closed_at(ember.clone(), 30)]));
    assert_eq!(sessions(&view(&panel, 31).to_review), ["ember"]);
    assert_eq!(panel.to_review(), 1);
    assert_eq!(view(&panel, 31).closed, [] as [AgentRowView; 0]);

    panel.observe_threads(history(vec![awaiting(ember)], Vec::new()));
    assert_eq!(sessions(&view(&panel, 32).to_review), ["ember"]);
}
