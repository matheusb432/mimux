use super::*;
use crate::{
    RemoteHost, RemoteHostConnection, SessionName,
    agents::{
        AgentActivityRevision, AgentConversationId, AgentFailure, AgentHarness, AgentPending,
        AgentStatuses, AgentText, AgentThreadKey, AgentTime, AgentTurnEnding, RemoteHostAgents,
        RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};

fn agent(conversation: &str, activity: AgentActivity) -> AgentStatus {
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        },
        session: SessionName::try_new("orchard".to_owned()).unwrap(),
        pane: TerminalPaneId::new(1),
        activity,
        activity_revision: AgentActivityRevision::new(1),
        step: None,
        turn_started_at: Some(AgentTime::from_unix_micros(1)),
        activity_changed_at: AgentTime::from_unix_micros(2),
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

fn waiting() -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Input(
        AgentText::from_text("Continue?").unwrap(),
    ))
}

fn errored() -> AgentActivity {
    AgentActivity::Errored(AgentFailure {
        kind: AgentText::from_text("overloaded").unwrap(),
        message: None,
    })
}

fn snapshot(local: Vec<AgentStatus>, remote: Vec<AgentStatus>) -> AgentsSnapshot {
    AgentsSnapshot {
        local: AgentStatuses::try_new(local).unwrap(),
        remote_hosts: vec![RemoteHostAgents {
            host: RemoteHost::try_new("laptop".to_owned()).unwrap(),
            observation: RemoteHostAgentsObservation::Observed(
                AgentStatuses::try_new(remote).unwrap(),
            ),
            connection: RemoteHostConnection::default(),
        }],
    }
}

fn counts(to_review: u32, waiting: u32, failed: u32) -> PhoneCardCounts {
    PhoneCardCounts {
        to_review,
        waiting,
        failed,
    }
}

fn kinds(card: &PhoneCard) -> [(PhoneCardTileKind, u32); 3] {
    card.tiles().map(|tile| (tile.kind, tile.count))
}

#[test]
fn counts_span_every_machine_and_leave_retried_agents_out_of_failed() {
    let retried = AgentStatus {
        retrying: true,
        ..agent("retried", errored())
    };
    let answered = || AgentActivity::Done(Some(AgentTurnEnding::Answered));
    let snapshot = snapshot(
        vec![
            agent("a", answered()),
            agent("b", waiting()),
            retried,
            agent("c", AgentActivity::Working),
        ],
        vec![
            agent("d", answered()),
            agent("e", errored()),
            agent("f", waiting()),
        ],
    );
    let observed = PhoneCardObservation::new(&snapshot, None);
    assert_eq!(observed.counts, counts(2, 2, 1));
    assert!(observed.agents_work);
}

#[test]
fn an_idle_snapshot_shows_no_work() {
    let observed = PhoneCardObservation::new(
        &snapshot(vec![agent("a", waiting())], vec![agent("b", errored())]),
        None,
    );
    assert!(!observed.agents_work);
}

#[test]
fn tiles_that_need_the_owner_move_to_the_front_and_set_the_tone() {
    use PhoneCardTileKind::{Failed, ToReview, Waiting};
    for (counts, tiles, tone) in [
        (
            counts(4, 0, 0),
            [(ToReview, 4), (Waiting, 0), (Failed, 0)],
            PhoneCardTone::Calm,
        ),
        (
            counts(4, 1, 0),
            [(Waiting, 1), (ToReview, 4), (Failed, 0)],
            PhoneCardTone::NeedsOwner,
        ),
        (
            counts(4, 0, 2),
            [(Failed, 2), (ToReview, 4), (Waiting, 0)],
            PhoneCardTone::NeedsOwner,
        ),
        (
            counts(0, 1, 2),
            [(Waiting, 1), (Failed, 2), (ToReview, 0)],
            PhoneCardTone::NeedsOwner,
        ),
    ] {
        let card = PhoneCard::new(counts);
        assert_eq!(kinds(&card), tiles);
        assert_eq!(card.tone(), tone);
    }
}

#[test]
fn a_budget_counts_calls_down_to_nothing_and_an_uncapped_one_stays_so() {
    let budget =
        PhoneCardBudget::from_usage(245, Some(250), None).after_calls(PhoneCardCalls::new(3));
    assert_eq!(budget.updates_left(), Some(2));
    assert_eq!(
        budget.after_calls(PhoneCardCalls::new(9)).updates_left(),
        Some(0)
    );
    assert_eq!(
        PhoneCardBudget::from_usage(300, Some(250), None).updates_left(),
        Some(0)
    );
    let unlimited =
        PhoneCardBudget::from_usage(9_000, None, None).after_calls(PhoneCardCalls::new(9));
    assert_eq!(unlimited.updates_left(), None);
}

#[test]
fn a_budget_read_again_is_lowered_to_the_count_of_the_same_month() {
    let limited = |left, month| PhoneCardBudget::Limited {
        left,
        resets_at: Some(AgentTime::from_unix_micros(month)),
    };
    for (read, counted, expected) in [
        (limited(200, 1), None, limited(200, 1)),
        (limited(200, 1), Some(limited(190, 1)), limited(190, 1)),
        (limited(180, 1), Some(limited(190, 1)), limited(180, 1)),
        (limited(250, 2), Some(limited(0, 1)), limited(250, 2)),
        (
            PhoneCardBudget::Unlimited,
            Some(limited(0, 1)),
            PhoneCardBudget::Unlimited,
        ),
        (
            limited(9, 1),
            Some(PhoneCardBudget::Unlimited),
            limited(9, 1),
        ),
    ] {
        assert_eq!(read.lowered_to_counted(counted), expected);
    }
}
