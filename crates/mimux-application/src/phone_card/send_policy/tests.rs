use super::*;

fn at(seconds: u64) -> AgentTime {
    AgentTime::from_unix_micros(0).saturating_add(Duration::from_secs(seconds))
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;

fn counts(to_review: u32, waiting: u32, failed: u32) -> PhoneCardCounts {
    PhoneCardCounts {
        to_review,
        waiting,
        failed,
    }
}

fn working(counts: PhoneCardCounts) -> PhoneCardObservation {
    PhoneCardObservation {
        counts,
        agents_work: true,
    }
}

fn idle(counts: PhoneCardCounts) -> PhoneCardObservation {
    PhoneCardObservation {
        counts,
        agents_work: false,
    }
}

fn run(observed: PhoneCardObservation) -> PhoneCardRun {
    PhoneCardRun::new(observed, at(0))
}

/// What `run` does when no earlier send matters.
fn decide(run: &PhoneCardRun, now: AgentTime, budget: PhoneCardBudget) -> PhoneCardDecision {
    super::decide(run, now, budget, &PhoneCardSends::default())
}

fn sends_at(minutes: impl IntoIterator<Item = u64>) -> PhoneCardSends {
    let mut sends = PhoneCardSends::default();
    for minute in minutes {
        sends.record(at(minute * MINUTE));
    }
    sends
}

fn rate_limited(retry_after: Option<Duration>, now: AgentTime) -> PhoneCardSends {
    let mut sends = PhoneCardSends::default();
    sends.record_rate_limit(retry_after, now);
    sends
}

fn left(left: u32) -> PhoneCardBudget {
    PhoneCardBudget::Limited {
        left,
        resets_at: None,
    }
}

fn attempts(count: u32) -> PhoneCardAttempts {
    PhoneCardAttempts::from_affordable(count).unwrap()
}

fn send(counts: PhoneCardCounts) -> PhoneCardDecision {
    PhoneCardDecision::Send {
        card: PhoneCard::new(counts),
        attempts: attempts(3),
    }
}

fn end(reason: PhoneCardEndReason) -> PhoneCardDecision {
    PhoneCardDecision::End(reason)
}

fn wait(seconds: u64) -> PhoneCardDecision {
    PhoneCardDecision::WaitUntil(at(seconds))
}

#[test]
fn an_unchanged_card_is_not_sent_again() {
    let run = run(working(counts(1, 0, 0)));
    assert_eq!(decide(&run, at(HOUR), left(250)), wait(2 * HOUR));
}

#[test]
fn an_ordinary_change_waits_out_five_minutes_from_the_last_send() {
    let mut run = run(working(counts(1, 1, 0)));
    let change = counts(2, 0, 0);
    run.observe(working(change), at(10));
    assert_eq!(decide(&run, at(10), left(250)), wait(5 * MINUTE));
    assert_eq!(
        decide(&run, at(5 * MINUTE - 1), left(250)),
        wait(5 * MINUTE)
    );
    assert_eq!(decide(&run, at(5 * MINUTE), left(250)), send(change));
    run.record_sent(&PhoneCard::new(change), at(5 * MINUTE));
    assert_eq!(decide(&run, at(5 * MINUTE), left(250)), wait(2 * HOUR));
}

#[test]
fn a_newly_waiting_or_failed_agent_waits_out_one_minute() {
    for change in [counts(1, 2, 0), counts(1, 0, 1)] {
        let mut run = run(working(counts(1, 1, 0)));
        run.observe(working(change), at(10));
        assert_eq!(decide(&run, at(10), left(250)), wait(MINUTE));
        assert_eq!(decide(&run, at(MINUTE), left(250)), send(change));
    }
}

#[test]
fn a_change_that_reverts_before_it_is_due_is_not_sent() {
    let mut run = run(working(counts(1, 0, 0)));
    run.observe(working(counts(2, 0, 0)), at(10));
    run.observe(working(counts(1, 0, 0)), at(20));
    assert_eq!(decide(&run, at(5 * MINUTE), left(250)), wait(2 * HOUR));
}

#[test]
fn at_most_twelve_sends_go_out_in_an_hour_whatever_run_made_them() {
    let mut run = PhoneCardRun::new(working(counts(0, 0, 0)), at(11 * MINUTE));
    let change = counts(0, 1, 0);
    run.observe(working(change), at(12 * MINUTE));
    let decided = |now, sends| super::decide(&run, at(now), left(250), &sends);
    assert_eq!(decided(12 * MINUTE, sends_at(1..=11)), send(change));
    assert_eq!(decided(12 * MINUTE, sends_at(0..=11)), wait(HOUR));
    assert_eq!(decided(HOUR, sends_at(0..=11)), send(change));
}

#[test]
fn no_card_starts_before_the_hour_has_room_for_one() {
    let full = sends_at(0..=11);
    let refused = Some(PhoneCardFailure::HourlyLimit {
        retry_after: Duration::from_mins(48),
    });
    assert_eq!(full.start_refusal(at(12 * MINUTE)), refused);
    assert_eq!(full.start_refusal(at(HOUR)), None);
    assert_eq!(sends_at(0..=10).start_refusal(at(12 * MINUTE)), None);
}

#[test]
fn no_card_starts_before_the_wait_the_provider_asked_for() {
    let wait = Duration::from_mins(30);
    let mut sends = rate_limited(Some(wait), at(0));
    let refused = |seconds| PhoneCardFailure::RateLimited {
        retry_after: Some(Duration::from_secs(seconds)),
    };
    assert_eq!(sends.start_refusal(at(0)), Some(refused(30 * MINUTE)));
    sends.record_rate_limit(None, at(10 * MINUTE));
    assert_eq!(
        sends.start_refusal(at(29 * MINUTE)),
        Some(refused(MINUTE)),
        "a shorter wait"
    );
    assert_eq!(sends.start_refusal(at(30 * MINUTE)), None);
    let unnamed = rate_limited(None, at(0));
    assert_eq!(unnamed.start_refusal(at(0)), Some(refused(MINUTE)));
}

#[test]
fn the_reserve_is_kept_for_the_end() {
    let mut run = run(working(counts(1, 0, 0)));
    let change = counts(1, 1, 0);
    run.observe(working(change), at(MINUTE));
    assert_eq!(
        decide(&run, at(MINUTE), left(3)),
        PhoneCardDecision::Send {
            card: PhoneCard::new(change),
            attempts: attempts(1),
        }
    );
    assert_eq!(
        decide(&run, at(MINUTE), left(2)),
        end(PhoneCardEndReason::BudgetSpent)
    );
    assert_eq!(
        run.ending()
            .decide(at(MINUTE), left(2), &PhoneCardSends::default()),
        PhoneCardEndDecision::Send(attempts(2))
    );
    assert_eq!(
        decide(&run, at(MINUTE), PhoneCardBudget::Unlimited),
        send(change)
    );
}

#[test]
fn a_start_keeps_the_reserve_for_each_of_its_requests() {
    assert_eq!(start_attempts(left(3)), None);
    assert_eq!(start_attempts(left(4)), Some(attempts(1)));
    assert_eq!(start_attempts(left(7)), Some(attempts(2)));
    assert_eq!(start_attempts(left(250)), Some(attempts(3)));
    assert_eq!(
        start_attempts(PhoneCardBudget::Unlimited),
        Some(attempts(3))
    );
}

#[test]
fn the_card_ends_an_hour_after_its_last_change_while_no_agent_works() {
    let mut run = run(working(counts(1, 0, 0)));
    let change = counts(2, 0, 0);
    run.observe(idle(change), at(20 * MINUTE));
    assert_eq!(decide(&run, at(20 * MINUTE), left(250)), send(change));
    run.record_sent(&PhoneCard::new(change), at(20 * MINUTE));
    assert_eq!(decide(&run, at(21 * MINUTE), left(250)), wait(80 * MINUTE));
    assert_eq!(
        decide(&run, at(80 * MINUTE), left(250)),
        end(PhoneCardEndReason::Idle)
    );

    run.observe(working(change), at(80 * MINUTE));
    assert_eq!(decide(&run, at(80 * MINUTE), left(250)), wait(2 * HOUR));
}

#[test]
fn the_card_ends_after_two_hours_whatever_is_pending() {
    let mut run = run(working(counts(1, 0, 0)));
    run.observe(working(counts(1, 1, 0)), at(2 * HOUR));
    assert_eq!(run.until(), at(2 * HOUR));
    assert_eq!(
        decide(&run, at(2 * HOUR), left(250)),
        end(PhoneCardEndReason::Expired)
    );
}

#[test]
fn a_wait_never_outlasts_the_cards_end() {
    let mut run = run(working(counts(0, 0, 0)));
    let shown = counts(1, 0, 0);
    run.observe(working(shown), at(118 * MINUTE));
    run.record_sent(&PhoneCard::new(shown), at(118 * MINUTE));
    run.observe(working(counts(2, 0, 0)), at(119 * MINUTE));
    assert_eq!(decide(&run, at(119 * MINUTE), left(250)), wait(2 * HOUR));
}

#[test]
fn failed_sends_wait_twice_as_long_each_time_up_to_sixteen_minutes() {
    let mut run = run(working(counts(0, 0, 0)));
    run.observe(working(counts(0, 1, 0)), at(0));
    for (failed_at, retry_at) in [(1, 2), (2, 4), (4, 8), (8, 16), (16, 32), (32, 48)] {
        run.record_failure(at(failed_at * MINUTE));
        assert_eq!(
            decide(&run, at(failed_at * MINUTE), left(250)),
            wait(retry_at * MINUTE)
        );
    }
    run.record_sent(&PhoneCard::new(counts(0, 1, 0)), at(48 * MINUTE));
    run.observe(working(counts(0, 2, 0)), at(48 * MINUTE));
    run.record_failure(at(50 * MINUTE));
    assert_eq!(decide(&run, at(50 * MINUTE), left(250)), wait(51 * MINUTE));
}

#[test]
fn a_rate_limit_holds_sends_and_the_end_back_until_the_card_goes_stale() {
    let mut run = run(working(counts(0, 0, 0)));
    run.observe(working(counts(0, 1, 0)), at(0));
    let sends = rate_limited(Some(Duration::from_hours(24)), at(MINUTE));
    assert_eq!(
        super::decide(&run, at(MINUTE), left(250), &sends),
        wait(2 * HOUR)
    );
    let ending = run.ending();
    let stale_at = 2 * HOUR + 10 * MINUTE;
    for decided in [
        ending.decide(at(2 * HOUR), left(250), &sends),
        ending.decide_last(at(2 * HOUR), left(250), &sends),
    ] {
        assert_eq!(decided, PhoneCardEndDecision::WaitUntil(at(stale_at)));
    }
    assert_eq!(
        ending.decide(at(stale_at), left(250), &sends),
        PhoneCardEndDecision::Stale
    );
}

#[test]
fn failed_updates_and_a_full_hour_hold_no_end_back() {
    let mut run = run(working(counts(0, 0, 0)));
    for minute in [60, 100, 110, 115, 119] {
        run.record_failure(at(minute * MINUTE));
    }
    assert_eq!(
        run.ending()
            .decide(at(2 * HOUR), left(250), &sends_at(108..=119)),
        PhoneCardEndDecision::Send(attempts(3))
    );
}

#[test]
fn a_failed_end_is_tried_again_once_each_time_until_the_card_goes_stale() {
    let mut ending = PhoneCardEnding::new(at(0));
    let sends = PhoneCardSends::default();
    let mut attempts_total = 0;
    let mut now = at(0);
    let stopped = loop {
        match ending.decide(now, left(250), &sends) {
            PhoneCardEndDecision::Send(attempts) => {
                attempts_total += attempts.get();
                ending.record_failure(now);
            }
            PhoneCardEndDecision::WaitUntil(due_at) => now = due_at,
            stopped => break stopped,
        }
    };
    assert_eq!(stopped, PhoneCardEndDecision::Stale);
    assert_eq!(now, at(2 * HOUR + 10 * MINUTE));
    assert_eq!(attempts_total, 14);
}

#[test]
fn an_end_stops_once_no_update_is_left_and_the_last_one_waits_out_no_failure() {
    let mut ending = PhoneCardEnding::new(at(0));
    let sends = PhoneCardSends::default();
    assert_eq!(
        ending.decide(at(0), left(0), &sends),
        PhoneCardEndDecision::BudgetSpent
    );
    ending.record_failure(at(0));
    assert_eq!(
        ending.decide(at(0), left(9), &sends),
        PhoneCardEndDecision::WaitUntil(at(MINUTE))
    );
    assert_eq!(
        ending.decide_last(at(0), left(9), &sends),
        PhoneCardEndDecision::Send(attempts(1))
    );
}
