//! Holds this machine's sleep off while any of its own agents works, and its desktop's idle
//! suspend off while one of its terminals is in use, and keeps what holds it for its peers and
//! clients.
#![cfg_attr(
    not(target_os = "linux"),
    allow(
        dead_code,
        reason = "only Linux has inhibitors for the followers, so elsewhere nothing holds sleep off"
    )
)]

use std::{sync::Arc, time::Duration};

use mimux_application::ports::{IdleSuspendInhibitor, SleepInhibitor};
use mimux_models::{
    agents::{AgentStatuses, AgentsWorking},
    sleep_hold::{IdleSuspend, IdleSuspendCountStart, SleepHolds},
};
use tokio::{sync::watch, time::Instant};
use tokio_util::sync::CancellationToken;

/// Spaces the reads of a desktop that does not idle-suspend this machine, or refused to hold off
/// doing so, so terminal input does not ask it again on every keystroke.
const IDLE_SUSPEND_RECHECK_INTERVAL: Duration = Duration::from_mins(5);

/// What holds this machine's sleep off, and when one of its terminals last got input.
#[derive(Clone)]
pub(crate) struct SleepHoldState {
    terminal_input_at: Arc<watch::Sender<Option<Instant>>>,
    holds: Arc<watch::Sender<SleepHolds>>,
}

impl Default for SleepHoldState {
    fn default() -> Self {
        Self {
            terminal_input_at: Arc::new(watch::Sender::new(None)),
            holds: Arc::new(watch::Sender::new(SleepHolds::default())),
        }
    }
}

impl SleepHoldState {
    /// What records input typed into this machine's terminals.
    pub(crate) fn terminal_use(&self) -> TerminalUse {
        TerminalUse(Arc::clone(&self.terminal_input_at))
    }

    /// What holds this machine's sleep off now.
    pub(crate) fn current(&self) -> SleepHolds {
        *self.holds.borrow()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<SleepHolds> {
        self.holds.subscribe()
    }

    fn hold_agents(&self, working: Option<AgentsWorking>) {
        self.holds.send_if_modified(|holds| {
            std::mem::replace(&mut holds.agents_working, working) != working
        });
    }

    fn hold_terminal_until(&self, until: Option<jiff::Timestamp>) {
        self.holds.send_if_modified(|holds| {
            std::mem::replace(&mut holds.terminal_in_use_until, until) != until
        });
    }
}

/// Records input a client types into a terminal of this machine, which holds its idle suspend off.
#[derive(Clone)]
pub(crate) struct TerminalUse(Arc<watch::Sender<Option<Instant>>>);

impl TerminalUse {
    pub(crate) fn record_input(&self) {
        self.0.send_replace(Some(Instant::now()));
    }
}

/// Follows `agents` until `cancellation` or until their sender closes, keeping one hold whose
/// reason names how many agents work, and dropping it once none do; `published` names the agents
/// a hold exists for.
pub(crate) async fn follow_agents<I: SleepInhibitor>(
    inhibitor: I,
    mut agents: watch::Receiver<AgentStatuses>,
    published: SleepHoldState,
    cancellation: CancellationToken,
) {
    let mut current: Option<(AgentsWorking, I::Hold)> = None;
    let mut failing = false;
    loop {
        let working = AgentsWorking::from_statuses(&agents.borrow_and_update());
        match working {
            None => {
                if current.take().is_some() {
                    tracing::info!("no agent works, so this machine may sleep again");
                }
            }
            Some(working)
                if current
                    .as_ref()
                    .is_some_and(|(reason, _)| *reason == working) => {}
            Some(working) => match inhibitor.inhibit(working).await {
                Ok(new_hold) => {
                    if current.is_none() {
                        tracing::info!(agents = working.count().get(), "holding sleep off");
                    }
                    // Replacing the earlier hold only after this one exists leaves no gap.
                    current = Some((working, new_hold));
                    failing = false;
                }
                Err(error) => {
                    let error = format!("{:#}", anyhow::Error::from(error));
                    if failing {
                        tracing::debug!(error = %error, "sleep is still not held off");
                    } else {
                        tracing::warn!(error = %error, "could not hold sleep off while agents work");
                    }
                    failing = true;
                }
            },
        }
        published.hold_agents(current.as_ref().map(|(working, _)| *working));
        tokio::select! {
            () = cancellation.cancelled() => break,
            changed = agents.changed() => if changed.is_err() { break },
        }
    }
    drop(current);
    published.hold_agents(None);
}

/// Follows the input typed into this machine's terminals until `cancellation`, holding its
/// desktop's idle suspend off from an input for [`IdleSuspend::hold_after_input`] after the last
/// one, telling peers and clients the machine stays awake until its desktop may idle-suspend it,
/// and holding nothing while the desktop does not idle-suspend the machine.
pub(crate) async fn follow_terminal_use<I: IdleSuspendInhibitor>(
    inhibitor: I,
    published: SleepHoldState,
    cancellation: CancellationToken,
) {
    let mut inputs = published.terminal_input_at.subscribe();
    // Input recorded before this follower first ran counts too.
    inputs.mark_changed();
    let mut quiet_until: Option<Instant> = None;
    loop {
        let input_at = tokio::select! {
            () = cancellation.cancelled() => return,
            changed = inputs.changed() => match changed {
                Ok(()) => *inputs.borrow_and_update(),
                Err(_) => return,
            },
        };
        let Some(input_at) = input_at else {
            continue;
        };
        if quiet_until.is_some_and(|until| input_at < until) {
            continue;
        }
        let Some(idle_suspend) = inhibitor.idle_suspend().await else {
            tracing::debug!(
                "this machine's desktop does not idle-suspend it, so terminal input holds nothing"
            );
            quiet_until = Some(Instant::now() + IDLE_SUSPEND_RECHECK_INTERVAL);
            continue;
        };
        let hold = match inhibitor.inhibit().await {
            Ok(hold) => hold,
            Err(error) => {
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::from(error)),
                    "could not hold idle suspend off while a terminal is in use"
                );
                quiet_until = Some(Instant::now() + IDLE_SUSPEND_RECHECK_INTERVAL);
                continue;
            }
        };
        quiet_until = None;
        let idle_suspend_delay_s = idle_suspend.delay.get().as_secs();
        tracing::info!(
            idle_suspend_delay_s,
            hold_after_input_s = idle_suspend.hold_after_input().as_secs(),
            "holding idle suspend off while a terminal is in use"
        );
        let in_use = hold_while_in_use(&mut inputs, idle_suspend, &published, &cancellation).await;
        drop(hold);
        let Ok(last_input_at) = in_use else {
            published.hold_terminal_until(None);
            return;
        };
        match idle_suspend.count_start {
            IdleSuspendCountStart::LocalInputOrHoldEnd
            | IdleSuspendCountStart::HoldSeenOrLocalInput { .. } => tracing::info!(
                idle_suspend_delay_s,
                "no terminal was used for a while, so the desktop counts its idle-suspend delay \
                 again from now"
            ),
            IdleSuspendCountStart::LocalInput => tracing::info!(
                "no terminal was used for the idle-suspend delay, so this machine may idle-suspend \
                 again"
            ),
        }
        let awake_until = last_input_at + idle_suspend.awake_after_input_min();
        match wait_until_input(&mut inputs, awake_until, &cancellation).await {
            Waited::Lapsed => published.hold_terminal_until(None),
            // The next hold names its own end, so what peers were told stands until then.
            Waited::Input => inputs.mark_changed(),
            Waited::Stopped => {
                published.hold_terminal_until(None);
                return;
            }
        }
    }
}

/// The follower was stopped, or the sender of terminal input closed.
#[derive(Debug, Eq, PartialEq)]
struct FollowerStopped;

/// Holds while `idle_suspend` says input keeps the desktop held, returning when the latest of
/// `inputs` arrived once that has passed since it, and keeping in `published` when the desktop
/// may idle-suspend the machine.
async fn hold_while_in_use(
    inputs: &mut watch::Receiver<Option<Instant>>,
    idle_suspend: IdleSuspend,
    published: &SleepHoldState,
    cancellation: &CancellationToken,
) -> Result<Instant, FollowerStopped> {
    loop {
        let input_at = inputs.borrow_and_update().unwrap_or_else(Instant::now);
        let ends_at = input_at + idle_suspend.hold_after_input();
        published.hold_terminal_until(Some(hold_end_on_clock(
            input_at + idle_suspend.awake_after_input_min(),
        )));
        tokio::select! {
            () = cancellation.cancelled() => return Err(FollowerStopped),
            () = tokio::time::sleep_until(ends_at) => return Ok(input_at),
            changed = inputs.changed() => if changed.is_err() { return Err(FollowerStopped) },
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Waited {
    Lapsed,
    Input,
    Stopped,
}

/// Waits until `until`, or until more of `inputs` arrives.
async fn wait_until_input(
    inputs: &mut watch::Receiver<Option<Instant>>,
    until: Instant,
    cancellation: &CancellationToken,
) -> Waited {
    tokio::select! {
        () = cancellation.cancelled() => Waited::Stopped,
        () = tokio::time::sleep_until(until) => Waited::Lapsed,
        changed = inputs.changed() => if changed.is_ok() { Waited::Input } else { Waited::Stopped },
    }
}

/// When a hold that ends at `ends_at` ends on this machine's clock, rounded up to the minute, so
/// what the peers and clients are told changes at most once a minute while input goes on.
fn hold_end_on_clock(ends_at: Instant) -> jiff::Timestamp {
    let remaining = ends_at.saturating_duration_since(Instant::now());
    let ends = jiff::Timestamp::now()
        .checked_add(remaining)
        .unwrap_or(jiff::Timestamp::MAX);
    rounded_up_to_minute(ends)
}

fn rounded_up_to_minute(at: jiff::Timestamp) -> jiff::Timestamp {
    at.round(
        jiff::TimestampRound::new()
            .smallest(jiff::Unit::Minute)
            .mode(jiff::RoundMode::Ceil),
    )
    .unwrap_or(at)
}

/// Tells this machine's peers what holds its sleep off, through `publish`, each time it changes
/// from the first hold on, until `cancellation`; a machine nothing held tells them nothing.
pub(crate) async fn tell_peers(
    published: SleepHoldState,
    publish: impl Fn(SleepHolds) + Send,
    cancellation: CancellationToken,
) {
    let mut holds = published.subscribe();
    let mut told = false;
    loop {
        let current = *holds.borrow_and_update();
        if told || !current.is_empty() {
            publish(current);
            told = true;
        }
        tokio::select! {
            () = cancellation.cancelled() => return,
            changed = holds.changed() => if changed.is_err() { return },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use mimux_application::ports::SleepInhibitorError;
    use mimux_models::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentStatus,
            AgentThreadKey, AgentTime,
        },
        sleep_hold::IdleSuspendDelay,
        terminal_activity::TerminalPaneId,
    };
    use tokio::sync::mpsc;

    use super::*;

    #[derive(Debug, Eq, PartialEq)]
    enum Event {
        Held(String),
        Released(String),
        Failed,
    }

    struct FakeHold {
        reason: String,
        events: mpsc::UnboundedSender<Event>,
    }

    impl Drop for FakeHold {
        fn drop(&mut self) {
            let _ = self
                .events
                .send(Event::Released(std::mem::take(&mut self.reason)));
        }
    }

    struct FakeInhibitor {
        events: mpsc::UnboundedSender<Event>,
        failures_left: AtomicUsize,
    }

    impl SleepInhibitor for FakeInhibitor {
        type Hold = FakeHold;

        fn inhibit(
            &self,
            reason: AgentsWorking,
        ) -> impl Future<Output = Result<FakeHold, SleepInhibitorError>> + Send {
            let fail = self
                .failures_left
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            let outcome = if fail {
                let _ = self.events.send(Event::Failed);
                Err(SleepInhibitorError(anyhow::anyhow!("no logind")))
            } else {
                let reason = reason.to_string();
                let _ = self.events.send(Event::Held(reason.clone()));
                Ok(FakeHold {
                    reason,
                    events: self.events.clone(),
                })
            };
            std::future::ready(outcome)
        }
    }

    fn agent(name: &str, activity: AgentActivity, revision: u64) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(name.to_owned()).unwrap(),
            },
            session: SessionName::try_new(name.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(revision),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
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

    fn statuses(agents: Vec<AgentStatus>) -> AgentStatuses {
        AgentStatuses::try_new(agents).unwrap()
    }

    struct Follower {
        agents: watch::Sender<AgentStatuses>,
        events: mpsc::UnboundedReceiver<Event>,
        published: SleepHoldState,
        cancellation: CancellationToken,
        task: tokio::task::JoinHandle<()>,
    }

    impl Follower {
        fn start(initial: AgentStatuses, failures: usize) -> Self {
            let (events_sender, events) = mpsc::unbounded_channel();
            let (agents, receiver) = watch::channel(initial);
            let cancellation = CancellationToken::new();
            let inhibitor = FakeInhibitor {
                events: events_sender,
                failures_left: AtomicUsize::new(failures),
            };
            let published = SleepHoldState::default();
            let task = tokio::spawn(follow_agents(
                inhibitor,
                receiver,
                published.clone(),
                cancellation.clone(),
            ));
            Self {
                agents,
                events,
                published,
                cancellation,
                task,
            }
        }

        async fn next(&mut self) -> Event {
            tokio::time::timeout(Duration::from_secs(5), self.events.recv())
                .await
                .unwrap()
                .unwrap()
        }

        async fn stop(self) {
            self.cancellation.cancel();
            self.task.await.unwrap();
        }
    }

    fn held(reason: &str) -> Event {
        Event::Held(reason.to_owned())
    }

    fn released(reason: &str) -> Event {
        Event::Released(reason.to_owned())
    }

    async fn published_agents(published: &SleepHoldState, count: Option<usize>) {
        let mut holds = published.subscribe();
        let seen = tokio::time::timeout(
            Duration::from_secs(5),
            holds.wait_for(|holds| {
                holds.agents_working.map(|working| working.count().get()) == count
            }),
        )
        .await;
        assert!(seen.is_ok(), "the hold never named {count:?} agents");
    }

    #[tokio::test]
    async fn the_hold_follows_the_working_count_and_ends_once_every_agent_rests() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 0);
        assert_eq!(follower.next().await, held("1 agent working"));
        published_agents(&follower.published, Some(1)).await;

        follower.agents.send_replace(statuses(vec![
            agent("a", AgentActivity::Working, 2),
            agent("b", AgentActivity::Working, 1),
        ]));
        assert_eq!(follower.next().await, held("2 agents working"));
        assert_eq!(follower.next().await, released("1 agent working"));

        follower.agents.send_replace(statuses(vec![
            agent("a", AgentActivity::Done(None), 3),
            agent("b", AgentActivity::Done(None), 2),
        ]));
        assert_eq!(follower.next().await, released("2 agents working"));
        published_agents(&follower.published, None).await;
        follower.stop().await;
    }

    #[tokio::test]
    async fn stopping_the_server_releases_the_hold() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 0);
        assert_eq!(follower.next().await, held("1 agent working"));

        follower.cancellation.cancel();

        assert_eq!(follower.next().await, released("1 agent working"));
        follower.task.await.unwrap();
    }

    #[tokio::test]
    async fn a_failed_hold_is_tried_again_on_the_next_agent_change() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 1);
        assert_eq!(follower.next().await, Event::Failed);

        follower
            .agents
            .send_replace(statuses(vec![agent("a", AgentActivity::Working, 2)]));

        assert_eq!(follower.next().await, held("1 agent working"));
        follower.stop().await;
    }

    /// Stands in for a desktop that idle-suspends as `idle_suspend` says, or never without it.
    struct FakeDesktop {
        idle_suspend: Option<IdleSuspend>,
        reads: Arc<AtomicUsize>,
        events: mpsc::UnboundedSender<Event>,
    }

    impl IdleSuspendInhibitor for FakeDesktop {
        type Hold = FakeHold;

        fn idle_suspend(&self) -> impl Future<Output = Option<IdleSuspend>> + Send {
            self.reads.fetch_add(1, Ordering::Relaxed);
            std::future::ready(self.idle_suspend)
        }

        fn inhibit(&self) -> impl Future<Output = Result<FakeHold, SleepInhibitorError>> + Send {
            let _ = self.events.send(held("terminal"));
            std::future::ready(Ok(FakeHold {
                reason: "terminal".to_owned(),
                events: self.events.clone(),
            }))
        }
    }

    struct TerminalFollower {
        published: SleepHoldState,
        events: mpsc::UnboundedReceiver<Event>,
        reads: Arc<AtomicUsize>,
        cancellation: CancellationToken,
        task: tokio::task::JoinHandle<()>,
    }

    impl TerminalFollower {
        fn start(idle_suspend: Option<IdleSuspend>) -> Self {
            let (events_sender, events) = mpsc::unbounded_channel();
            let reads = Arc::default();
            let published = SleepHoldState::default();
            let cancellation = CancellationToken::new();
            let desktop = FakeDesktop {
                idle_suspend,
                reads: Arc::clone(&reads),
                events: events_sender,
            };
            let task = tokio::spawn(follow_terminal_use(
                desktop,
                published.clone(),
                cancellation.clone(),
            ));
            Self {
                published,
                events,
                reads,
                cancellation,
                task,
            }
        }

        async fn settle(&self) {
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }

        async fn input(&self) {
            self.published.terminal_use().record_input();
            self.settle().await;
        }
    }

    fn idle_suspend(delay: Duration, count_start: IdleSuspendCountStart) -> IdleSuspend {
        IdleSuspend {
            delay: IdleSuspendDelay::new(delay).unwrap(),
            count_start,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn terminal_input_holds_idle_suspend_off_until_the_delay_passes_after_the_last_input() {
        let mut follower = TerminalFollower::start(Some(idle_suspend(
            Duration::from_mins(60),
            IdleSuspendCountStart::LocalInput,
        )));
        follower.input().await;
        assert_eq!(follower.events.try_recv(), Ok(held("terminal")));
        assert!(follower.published.current().terminal_in_use_until.is_some());

        tokio::time::sleep(Duration::from_mins(40)).await;
        follower.input().await;
        tokio::time::sleep(Duration::from_mins(59)).await;
        follower.settle().await;
        assert!(
            follower.events.try_recv().is_err(),
            "input renews the hold, without taking another"
        );

        tokio::time::sleep(Duration::from_mins(1)).await;
        follower.settle().await;
        assert_eq!(follower.events.try_recv(), Ok(released("terminal")));
        assert_eq!(follower.published.current(), SleepHolds::default());

        follower.input().await;
        assert_eq!(
            follower.events.try_recv(),
            Ok(held("terminal")),
            "input after the hold ended takes a new one"
        );
        follower.cancellation.cancel();
        follower.task.await.unwrap();
        assert_eq!(follower.events.try_recv(), Ok(released("terminal")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_desktop_that_counts_from_the_holds_end_is_held_a_minute_and_reported_awake_its_delay_after()
     {
        let mut follower = TerminalFollower::start(Some(idle_suspend(
            Duration::from_mins(45),
            IdleSuspendCountStart::LocalInputOrHoldEnd,
        )));
        follower.input().await;
        assert_eq!(follower.events.try_recv(), Ok(held("terminal")));
        tokio::time::sleep(Duration::from_secs(30)).await;
        follower.input().await;
        tokio::time::sleep(Duration::from_secs(59)).await;
        follower.settle().await;
        assert!(
            follower.events.try_recv().is_err(),
            "input renews the hold, without taking another"
        );

        tokio::time::sleep(Duration::from_secs(1)).await;
        follower.settle().await;
        assert_eq!(
            follower.events.try_recv(),
            Ok(released("terminal")),
            "the hold ends a minute after the last input, and the desktop's delay runs from there"
        );
        assert!(
            follower.published.current().terminal_in_use_until.is_some(),
            "the machine is still said to stay awake while the desktop's delay runs"
        );

        tokio::time::sleep(Duration::from_mins(10)).await;
        follower.input().await;
        assert_eq!(
            follower.events.try_recv(),
            Ok(held("terminal")),
            "input while the delay runs takes a new hold"
        );
        tokio::time::sleep(Duration::from_mins(1)).await;
        follower.settle().await;
        assert_eq!(follower.events.try_recv(), Ok(released("terminal")));
        tokio::time::sleep(Duration::from_mins(44)).await;
        follower.settle().await;
        assert!(follower.published.current().terminal_in_use_until.is_some());
        tokio::time::sleep(Duration::from_mins(1)).await;
        follower.settle().await;
        assert_eq!(
            follower.published.current(),
            SleepHolds::default(),
            "once the delay has passed since the hold ended, nothing keeps the machine awake"
        );
        follower.cancellation.cancel();
        follower.task.await.unwrap();
        assert!(follower.events.try_recv().is_err(), "no hold was left");
    }

    #[tokio::test(start_paused = true)]
    async fn a_desktop_that_does_not_idle_suspend_holds_nothing_and_is_asked_again_only_later() {
        let mut follower = TerminalFollower::start(None);
        follower.input().await;
        tokio::time::sleep(Duration::from_mins(4)).await;
        follower.input().await;
        assert_eq!(follower.reads.load(Ordering::Relaxed), 1);

        tokio::time::sleep(IDLE_SUSPEND_RECHECK_INTERVAL).await;
        follower.input().await;
        assert_eq!(follower.reads.load(Ordering::Relaxed), 2);
        assert!(follower.events.try_recv().is_err(), "no hold was taken");
        assert_eq!(follower.published.current(), SleepHolds::default());
        follower.cancellation.cancel();
        follower.task.await.unwrap();
    }

    #[test]
    fn the_end_a_terminal_hold_names_is_rounded_up_to_the_minute() {
        let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap();
        assert_eq!(
            rounded_up_to_minute(at("2026-11-29T15:02:00.001Z")),
            at("2026-11-29T15:03:00Z")
        );
        assert_eq!(
            rounded_up_to_minute(at("2026-11-29T15:02:00Z")),
            at("2026-11-29T15:02:00Z")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn peers_hear_of_holds_from_the_first_one_on() {
        let published = SleepHoldState::default();
        let told = Arc::new(std::sync::Mutex::new(Vec::new()));
        let cancellation = CancellationToken::new();
        let task = tokio::spawn(tell_peers(
            published.clone(),
            {
                let told = Arc::clone(&told);
                move |holds| told.lock().unwrap().push(holds)
            },
            cancellation.clone(),
        ));
        tokio::task::yield_now().await;
        assert!(
            told.lock().unwrap().is_empty(),
            "a machine nothing held tells nothing"
        );

        let working = AgentsWorking::new(std::num::NonZeroUsize::MIN);
        published.hold_agents(Some(working));
        tokio::task::yield_now().await;
        published.hold_agents(None);
        tokio::task::yield_now().await;
        assert_eq!(
            *told.lock().unwrap(),
            [
                SleepHolds {
                    agents_working: Some(working),
                    terminal_in_use_until: None,
                },
                SleepHolds::default(),
            ]
        );
        cancellation.cancel();
        task.await.unwrap();
    }
}
