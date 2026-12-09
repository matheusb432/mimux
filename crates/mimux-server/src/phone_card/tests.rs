use mimux_models::{
    agents::{AgentStatus, RemoteHostAgentsObservation},
    phone_card::{PhoneCardBudget, PhoneCardCounts, PhoneCardFailure, PhoneCardKeyProblem},
};
use tokio::{task::JoinHandle, time::Instant};

use super::{
    stand_in::{
        Answer, Request, StandInAgents, StandInPublisher, local, observed, waiting, with_laptop,
        working,
    },
    *,
};

const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);
const START: AgentTime = AgentTime::from_unix_micros(1_800_000_000_000_000);

/// A worker on paused time, whose clock reads the time passed since [`START`].
struct Fixture {
    monitor: PhoneCardMonitor,
    publisher: StandInPublisher,
    requests: mpsc::UnboundedReceiver<Request>,
    agents: StandInAgents,
    cancellation: CancellationToken,
    worker: JoinHandle<()>,
    started: Instant,
}

impl Fixture {
    fn start(snapshot: mimux_models::agents::AgentsSnapshot) -> Self {
        let monitor = PhoneCardMonitor::new(None);
        let (publisher, requests) = StandInPublisher::new();
        let agents = StandInAgents::new(snapshot);
        let cancellation = CancellationToken::new();
        let started = Instant::now();
        let worker = tokio::spawn(monitor.clone().run(
            publisher.clone(),
            agents.clone(),
            move || START.saturating_add(started.elapsed()),
            cancellation.clone(),
        ));
        Self {
            monitor,
            publisher,
            requests,
            agents,
            cancellation,
            worker,
            started,
        }
    }

    fn show(&self, agents: Vec<AgentStatus>) {
        self.agents.snapshot.send_replace(local(agents));
    }

    /// The next request, and how long after the start it came.
    async fn next(&mut self) -> (Request, Duration) {
        let request = self.requests.recv().await.unwrap();
        (request, self.started.elapsed())
    }

    /// The requests taken since the last look.
    fn taken(&mut self) -> Vec<Request> {
        std::iter::from_fn(|| self.requests.try_recv().ok()).collect()
    }

    async fn off(&self) -> PhoneCardState {
        *self
            .monitor
            .subscribe()
            .wait_for(|state| matches!(state, PhoneCardState::Off { .. }))
            .await
            .unwrap()
    }

    async fn turn_on(&mut self) -> PhoneCardState {
        let state = self.monitor.turn_on().await.unwrap();
        assert!(state.is_on(), "{state:?}");
        assert!(matches!(self.taken()[..], [Request::Start(_)]));
        state
    }
}

fn counts(waiting: u32) -> PhoneCardCounts {
    PhoneCardCounts {
        waiting,
        ..PhoneCardCounts::default()
    }
}

fn left(left: u32) -> PhoneCardBudget {
    PhoneCardBudget::Limited {
        left,
        resets_at: None,
    }
}

fn off(last_failure: Option<PhoneCardFailure>, budget: PhoneCardBudget) -> PhoneCardState {
    PhoneCardState::Off {
        last_failure,
        budget: Some(budget),
    }
}

const QUOTA_SPENT: PhoneCardFailure = PhoneCardFailure::QuotaSpent { resets_at: None };

#[tokio::test(start_paused = true)]
async fn the_card_shows_and_agents_are_followed_until_it_is_turned_off() {
    let mut fixture = Fixture::start(local(vec![waiting("a")]));
    fixture.publisher.set_usage(Ok(left(100)));

    assert_eq!(
        fixture.monitor.turn_on().await,
        Ok(PhoneCardState::On {
            until: START.saturating_add(2 * HOUR),
            budget: left(98),
            last_failure: None,
        })
    );
    assert_eq!(fixture.taken(), [Request::Start(counts(1))]);
    assert!(fixture.agents.demand.is_wanted());
    fixture.monitor.turn_on().await.unwrap();
    assert_eq!(fixture.taken(), [], "turning on a card that shows");

    assert_eq!(fixture.monitor.turn_off().await, Ok(off(None, left(97))));
    assert_eq!(fixture.taken(), [Request::End]);
    assert!(!fixture.agents.demand.is_wanted());
    assert_eq!(fixture.monitor.turn_off().await, Ok(off(None, left(97))));
    assert_eq!(fixture.taken(), [], "turning off a card that does not show");
}

#[tokio::test(start_paused = true)]
async fn without_a_key_the_card_cannot_turn_on_until_one_is_added() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.publisher.set_configured(false);
    assert_eq!(fixture.monitor.state().await, PhoneCardState::Unconfigured);
    assert_eq!(
        fixture.monitor.turn_on().await,
        Err(PhoneCardSwitchError::Unconfigured)
    );
    assert_eq!(fixture.taken(), []);

    fixture.publisher.set_configured(true);
    fixture.monitor.request_refresh();
    assert_eq!(
        fixture.off().await,
        PhoneCardState::Off {
            last_failure: None,
            budget: None,
        }
    );
}

#[tokio::test]
async fn a_server_without_a_worker_is_unconfigured() {
    let monitor = PhoneCardMonitor::new(None);
    assert_eq!(monitor.state().await, PhoneCardState::Unconfigured);
    assert_eq!(
        monitor.turn_on().await,
        Err(PhoneCardSwitchError::Unconfigured)
    );
    assert_eq!(monitor.turn_off().await, Ok(PhoneCardState::Unconfigured));
}

#[tokio::test(start_paused = true)]
async fn a_failed_usage_read_leaves_the_card_off_with_the_reason() {
    let mut fixture = Fixture::start(local(Vec::new()));
    let failure = PhoneCardFailure::Key(PhoneCardKeyProblem::ReadableByOthers);
    fixture.publisher.set_usage(Err(failure));
    assert_eq!(
        fixture.monitor.turn_on().await,
        Ok(PhoneCardState::Off {
            last_failure: Some(failure),
            budget: None,
        })
    );
    assert_eq!(fixture.taken(), []);
    assert!(!fixture.agents.demand.is_wanted());

    fixture.publisher.set_usage(Ok(left(100)));
    assert!(fixture.monitor.turn_on().await.unwrap().is_on());
}

#[tokio::test(start_paused = true)]
async fn the_card_ends_after_two_hours_while_agents_work() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    assert_eq!(fixture.next().await, (Request::End, 2 * HOUR));
    assert_eq!(fixture.off().await.last_failure(), None);
}

#[tokio::test(start_paused = true)]
async fn the_card_ends_an_hour_after_its_last_change_while_no_agent_works() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.turn_on().await;
    tokio::time::advance(10 * MINUTE).await;
    fixture.show(vec![waiting("a")]);
    assert_eq!(
        fixture.next().await,
        (Request::Update(counts(1)), 10 * MINUTE)
    );
    assert_eq!(fixture.next().await, (Request::End, 70 * MINUTE));
    assert_eq!(fixture.off().await.last_failure(), None);
}

#[tokio::test(start_paused = true)]
async fn stopping_the_server_ends_a_card_that_shows() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.turn_on().await;
    fixture.cancellation.cancel();
    fixture.worker.await.unwrap();
    assert_eq!(fixture.requests.try_recv(), Ok(Request::End));
}

#[tokio::test(start_paused = true)]
async fn stopping_the_server_outlasts_no_publisher_that_never_answers() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    tokio::time::advance(10 * MINUTE).await;
    fixture.publisher.answer_next(Answer::Never);
    fixture.publisher.answer_next(Answer::Never);
    fixture.show(vec![waiting("a")]);
    assert_eq!(fixture.next().await.0, Request::Update(counts(1)));

    fixture.cancellation.cancel();
    let stopping = Instant::now();
    fixture.worker.await.unwrap();
    assert_eq!(stopping.elapsed(), Duration::from_secs(3));
    assert_eq!(fixture.requests.try_recv(), Ok(Request::End));
}

#[tokio::test(start_paused = true)]
async fn stopping_the_server_while_the_card_is_off_sends_nothing() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.cancellation.cancel();
    fixture.worker.await.unwrap();
    assert!(fixture.requests.try_recv().is_err());
    assert_eq!(
        fixture.monitor.turn_on().await,
        Err(PhoneCardSwitchError::Stopping)
    );
}

#[tokio::test(start_paused = true)]
async fn a_lost_hosts_agents_stay_counted_for_90_seconds() {
    let laptop_waits = with_laptop(observed(vec![waiting("there")]));
    let mut fixture = Fixture::start(laptop_waits.clone());
    fixture.turn_on().await;
    tokio::time::advance(10 * MINUTE).await;

    for returned in [true, false] {
        fixture
            .agents
            .snapshot
            .send_replace(with_laptop(RemoteHostAgentsObservation::Pending));
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(fixture.taken(), [], "returned {returned}");
        if returned {
            fixture.agents.snapshot.send_replace(laptop_waits.clone());
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
    assert_eq!(
        fixture.next().await,
        (
            Request::Update(counts(0)),
            12 * MINUTE + Duration::from_secs(90)
        )
    );
}

#[tokio::test(start_paused = true)]
async fn the_first_card_waits_for_hosts_that_have_not_answered() {
    let mut fixture = Fixture::start(with_laptop(RemoteHostAgentsObservation::Pending));
    let turning_on = tokio::spawn({
        let monitor = fixture.monitor.clone();
        async move { monitor.turn_on().await }
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(fixture.taken(), []);
    fixture
        .agents
        .snapshot
        .send_replace(with_laptop(observed(vec![waiting("there")])));
    assert!(turning_on.await.unwrap().unwrap().is_on());
    assert_eq!(fixture.taken(), [Request::Start(counts(1))]);
}

#[tokio::test(start_paused = true)]
async fn a_host_that_never_answers_holds_the_first_card_back_for_5_seconds() {
    let mut fixture = Fixture::start(with_laptop(RemoteHostAgentsObservation::Pending));
    fixture.monitor.turn_on().await.unwrap();
    assert_eq!(
        fixture.next().await,
        (Request::Start(counts(0)), Duration::from_secs(5))
    );
}

#[tokio::test(start_paused = true)]
async fn the_card_ends_before_the_months_updates_run_out() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(3)));
    assert_eq!(
        fixture.monitor.turn_on().await,
        Ok(off(Some(QUOTA_SPENT), left(3)))
    );
    assert_eq!(fixture.taken(), []);

    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(4)));
    fixture.turn_on().await;
    fixture.show(vec![waiting("a")]);
    assert_eq!(fixture.next().await.0, Request::End);
    assert_eq!(fixture.off().await, off(Some(QUOTA_SPENT), left(1)));
}

#[tokio::test(start_paused = true)]
async fn a_refusal_for_lack_of_updates_stops_the_card() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(100)));
    fixture.turn_on().await;
    fixture.publisher.answer_next(Answer::Failed(QUOTA_SPENT));
    fixture.show(vec![waiting("a")]);
    assert_eq!(fixture.next().await.0, Request::Update(counts(1)));
    assert_eq!(fixture.off().await, off(Some(QUOTA_SPENT), left(0)));
    assert_eq!(fixture.taken(), []);
}

#[tokio::test(start_paused = true)]
async fn a_passing_failure_is_shown_until_an_update_arrives() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(100)));
    fixture.turn_on().await;
    fixture
        .publisher
        .answer_next(Answer::Failed(PhoneCardFailure::Offline));
    fixture.show(vec![waiting("a")]);
    let (failed, failed_after) = fixture.next().await;
    assert_eq!(failed, Request::Update(counts(1)));
    let mut states = fixture.monitor.subscribe();
    let failing = *states
        .wait_for(|state| state.last_failure().is_some())
        .await
        .unwrap();
    assert!(failing.is_on());
    assert_eq!(failing.last_failure(), Some(PhoneCardFailure::Offline));
    assert_eq!(failing.budget(), Some(left(97)));

    let (retried, retried_after) = fixture.next().await;
    assert_eq!(retried, Request::Update(counts(1)));
    assert_eq!(retried_after, failed_after + MINUTE);
    let recovered = *states
        .wait_for(|state| state.last_failure().is_none())
        .await
        .unwrap();
    assert!(recovered.is_on());
    assert_eq!(recovered.budget(), Some(left(96)));
}

#[tokio::test(start_paused = true)]
async fn a_publisher_that_never_answers_costs_every_call_it_may_have_made() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(100)));
    fixture.turn_on().await;
    fixture.publisher.answer_next(Answer::Never);
    fixture.show(vec![waiting("a")]);
    fixture.next().await;
    let mut states = fixture.monitor.subscribe();
    let failing = *states
        .wait_for(|state| state.last_failure().is_some())
        .await
        .unwrap();
    assert_eq!(failing.last_failure(), Some(PhoneCardFailure::Offline));
    assert_eq!(failing.budget(), Some(left(95)));
}

#[tokio::test(start_paused = true)]
async fn a_lasting_failure_stops_the_card_with_its_reason() {
    for (failure, taken_after) in [
        (PhoneCardFailure::KeyRefused, vec![]),
        (PhoneCardFailure::CardGone, vec![]),
        (PhoneCardFailure::Rejected, vec![Request::End]),
    ] {
        let mut fixture = Fixture::start(local(vec![working("a")]));
        fixture.turn_on().await;
        fixture.publisher.answer_next(Answer::Failed(failure));
        fixture.show(vec![waiting("a")]);
        assert_eq!(fixture.next().await.0, Request::Update(counts(1)));
        assert_eq!(fixture.off().await.last_failure(), Some(failure));
        assert_eq!(fixture.taken(), taken_after, "{failure}");
    }
}

const OFFLINE: Answer = Answer::Failed(PhoneCardFailure::Offline);

fn rate_limited(retry_after: Duration) -> PhoneCardFailure {
    PhoneCardFailure::RateLimited {
        retry_after: Some(retry_after),
    }
}

#[tokio::test(start_paused = true)]
async fn a_start_that_may_have_arrived_is_ended() {
    let limited = rate_limited(Duration::ZERO);
    for (answer, failure, taken_after) in [
        (OFFLINE, PhoneCardFailure::Offline, vec![Request::End]),
        (Answer::FailedLater(limited), limited, vec![Request::End]),
        (Answer::FailedLater(QUOTA_SPENT), QUOTA_SPENT, vec![]),
        (Answer::Failed(limited), limited, vec![]),
        (
            Answer::Failed(PhoneCardFailure::KeyRefused),
            PhoneCardFailure::KeyRefused,
            vec![],
        ),
    ] {
        let mut fixture = Fixture::start(local(Vec::new()));
        fixture.publisher.set_usage(Ok(left(100)));
        fixture.publisher.answer_next(answer);
        let state = fixture.monitor.turn_on().await.unwrap();
        assert_eq!(state.last_failure(), Some(failure), "{answer:?}");
        assert_eq!(fixture.next().await.0, Request::Start(counts(0)));
        assert_eq!(fixture.taken(), taken_after, "{answer:?}");
        let state = fixture.monitor.state().await;
        assert_eq!(state.last_failure(), Some(failure), "{answer:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_started_cards_end_is_retried_until_it_arrives() {
    let mut fixture = Fixture::start(local(Vec::new()));
    for _ in 0..2 {
        fixture.publisher.answer_next(OFFLINE);
    }
    fixture.monitor.turn_on().await.unwrap();
    assert_eq!(fixture.next().await.0, Request::Start(counts(0)));
    assert_eq!(fixture.next().await, (Request::End, Duration::ZERO));
    assert_eq!(fixture.next().await, (Request::End, MINUTE));
    tokio::time::sleep(3 * HOUR).await;
    assert_eq!(fixture.taken(), []);
}

#[tokio::test(start_paused = true)]
async fn a_failed_end_answers_with_its_reason_and_is_retried_until_it_arrives() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.turn_on().await;
    fixture.publisher.answer_next(OFFLINE);
    fixture.publisher.answer_next(OFFLINE);
    assert_eq!(
        fixture.monitor.turn_off().await,
        Ok(off(
            Some(PhoneCardFailure::Offline),
            PhoneCardBudget::Unlimited
        ))
    );
    for after in [0, 1, 3] {
        assert_eq!(fixture.next().await, (Request::End, after * MINUTE));
    }
    let state = fixture.monitor.state().await;
    assert_eq!(state, off(None, PhoneCardBudget::Unlimited));
    tokio::time::sleep(3 * HOUR).await;
    assert_eq!(fixture.taken(), []);
}

#[tokio::test(start_paused = true)]
async fn an_end_that_never_arrives_is_given_up_once_the_card_is_stale() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    for _ in 0..100 {
        fixture.publisher.answer_next(OFFLINE);
    }
    fixture.monitor.turn_off().await.unwrap();
    tokio::time::sleep(2 * HOUR + 10 * MINUTE).await;
    assert_eq!(fixture.taken().len(), 12);
    tokio::time::sleep(24 * HOUR).await;
    assert_eq!(fixture.taken(), []);
    assert_eq!(
        fixture.monitor.state().await.last_failure(),
        Some(PhoneCardFailure::Offline)
    );
}

#[tokio::test(start_paused = true)]
async fn turning_on_replaces_a_pending_end_once_the_card_shows() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    fixture.publisher.answer_next(OFFLINE);
    fixture.monitor.turn_off().await.unwrap();
    assert_eq!(fixture.taken(), [Request::End]);

    fixture
        .publisher
        .set_usage(Err(PhoneCardFailure::KeyRefused));
    assert!(!fixture.monitor.turn_on().await.unwrap().is_on());
    fixture.publisher.answer_next(OFFLINE);
    assert_eq!(fixture.next().await, (Request::End, MINUTE));

    fixture.publisher.set_usage(Ok(PhoneCardBudget::Unlimited));
    fixture.turn_on().await;
    tokio::time::sleep(HOUR).await;
    assert_eq!(fixture.taken(), []);
    assert!(fixture.monitor.state().await.is_on());
}

#[tokio::test(start_paused = true)]
async fn stopping_the_server_tries_a_pending_end_again() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.turn_on().await;
    fixture.publisher.answer_next(OFFLINE);
    fixture.monitor.turn_off().await.unwrap();
    assert_eq!(fixture.taken(), [Request::End]);
    fixture.cancellation.cancel();
    fixture.worker.await.unwrap();
    assert_eq!(fixture.requests.try_recv(), Ok(Request::End));
}

#[tokio::test(start_paused = true)]
async fn an_end_cancelled_by_the_servers_stop_costs_every_call_it_may_have_made() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.publisher.set_usage(Ok(left(4)));
    fixture.turn_on().await;
    fixture.publisher.answer_next(Answer::Never);
    let turning_off = tokio::spawn({
        let monitor = fixture.monitor.clone();
        async move { monitor.turn_off().await }
    });
    assert_eq!(fixture.next().await.0, Request::End);
    fixture.cancellation.cancel();
    fixture.worker.await.unwrap();
    assert!(fixture.requests.try_recv().is_err());
    assert!(turning_off.await.unwrap().is_ok());
}

#[tokio::test(start_paused = true)]
async fn an_expired_cards_end_waits_out_no_earlier_failure() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    tokio::time::advance(119 * MINUTE).await;
    for _ in 0..4 {
        fixture.publisher.answer_next(OFFLINE);
    }
    fixture.show(vec![waiting("a"), working("b")]);
    assert_eq!(fixture.next().await.0, Request::Update(counts(1)));
    let (end, ended_after) = fixture.next().await;
    assert_eq!((end, ended_after), (Request::End, 2 * HOUR));
}

#[tokio::test(start_paused = true)]
async fn a_rate_limit_outlasts_its_run_and_holds_the_end_and_the_next_start_back() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.turn_on().await;
    tokio::time::advance(10 * MINUTE).await;
    let limit = rate_limited(30 * MINUTE);
    fixture.publisher.answer_next(Answer::Failed(limit));
    fixture.show(vec![waiting("a")]);
    assert_eq!(fixture.next().await.0, Request::Update(counts(1)));

    let turned_off = fixture.monitor.turn_off().await.unwrap();
    assert_eq!(turned_off, off(Some(limit), PhoneCardBudget::Unlimited));
    assert_eq!(fixture.taken(), []);
    tokio::time::sleep(10 * MINUTE).await;
    assert_eq!(
        fixture.monitor.turn_on().await,
        Ok(off(
            Some(rate_limited(20 * MINUTE)),
            PhoneCardBudget::Unlimited
        ))
    );
    assert_eq!(fixture.next().await, (Request::End, 40 * MINUTE));
    assert_eq!(fixture.off().await.last_failure(), None);
    fixture.turn_on().await;
}

#[tokio::test(start_paused = true)]
async fn a_rate_limited_usage_read_holds_the_next_start_back() {
    let mut fixture = Fixture::start(local(Vec::new()));
    fixture.publisher.set_usage(Err(rate_limited(30 * MINUTE)));
    fixture.monitor.turn_on().await.unwrap();
    fixture.publisher.set_usage(Ok(PhoneCardBudget::Unlimited));
    tokio::time::advance(10 * MINUTE).await;
    assert_eq!(
        fixture.monitor.turn_on().await.unwrap().last_failure(),
        Some(rate_limited(20 * MINUTE))
    );
    tokio::time::advance(20 * MINUTE).await;
    fixture.turn_on().await;
}

#[tokio::test(start_paused = true)]
async fn starts_and_ends_count_toward_an_hourly_limit_that_spans_runs() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    for _ in 0..6 {
        fixture.turn_on().await;
        fixture.monitor.turn_off().await.unwrap();
        assert_eq!(fixture.taken(), [Request::End]);
    }
    tokio::time::advance(10 * MINUTE).await;
    assert_eq!(
        fixture.monitor.turn_on().await.unwrap().last_failure(),
        Some(PhoneCardFailure::HourlyLimit {
            retry_after: 50 * MINUTE
        })
    );
    assert_eq!(fixture.taken(), []);
    tokio::time::advance(50 * MINUTE).await;
    fixture.turn_on().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_hour_holds_no_end_back() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    for _ in 0..5 {
        fixture.turn_on().await;
        fixture.monitor.turn_off().await.unwrap();
        fixture.taken();
    }
    fixture.turn_on().await;
    fixture.show(vec![waiting("a")]);
    assert_eq!(fixture.next().await.0, Request::Update(counts(1)));
    fixture.monitor.turn_off().await.unwrap();
    assert_eq!(fixture.taken(), [Request::End]);
}

#[tokio::test(start_paused = true)]
async fn turning_on_again_does_not_forget_calls_the_service_has_yet_to_count() {
    let mut fixture = Fixture::start(local(vec![working("a")]));
    fixture.publisher.set_usage(Ok(left(100)));
    fixture.turn_on().await;
    fixture.monitor.turn_off().await.unwrap();
    fixture.taken();
    assert_eq!(fixture.turn_on().await.budget(), Some(left(95)));
}

/// A `config.toml` in `directory` that holds `text`, and an empty home beside it.
fn configuration(directory: &Path, text: &str) -> (ServerConfigPath, std::path::PathBuf) {
    let config_path = directory.join("config/config.toml");
    std::fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    std::fs::write(&config_path, text).unwrap();
    let config_path = ServerConfigPath::from_override(false, Some(config_path.into())).unwrap();
    (config_path, directory.join("home"))
}

#[tokio::test]
async fn the_publisher_reads_the_key_file_the_configuration_names() {
    let directory = tempfile::tempdir().unwrap();
    let (config_path, home) = configuration(
        directory.path(),
        "[phone_card]\nkey_file = \"~/keys/pushward\"\n",
    );
    let publisher = compose_publisher(false, &config_path, &home).unwrap();
    assert!(!publisher.is_configured().await);

    std::fs::create_dir_all(home.join("keys")).unwrap();
    std::fs::write(home.join("keys/pushward"), "hlk_unused").unwrap();
    assert!(publisher.is_configured().await);
}

#[test]
fn a_malformed_phone_card_table_leaves_the_server_without_a_publisher() {
    let directory = tempfile::tempdir().unwrap();
    let (config_path, home) = configuration(
        directory.path(),
        "[phone_card]\nkeyfile = \"~/keys/pushward\"\n",
    );
    assert!(compose_publisher(false, &config_path, &home).is_none());
}
