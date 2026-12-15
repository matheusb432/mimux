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
    system_settings::KeepAwake,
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

#[cfg(target_os = "linux")]
async fn read_settings(
    database: &sqlx::SqlitePool,
) -> anyhow::Result<mimux_models::system_settings::KeepAwakeSettings> {
    use mimux_application::system_settings::get_system_settings;

    let mut connection = database.acquire().await?;
    let settings =
        get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
            .await?;
    Ok(settings.keep_awake())
}

#[cfg(target_os = "linux")]
pub(crate) async fn follow_settings(
    database: sqlx::SqlitePool,
    mut changes: tokio::sync::broadcast::Receiver<crate::state::CommittedChange>,
    desktop: mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor,
    mode: watch::Sender<KeepAwake>,
    cancellation: CancellationToken,
) {
    use mimux_models::system_settings::KeepAwakeSettings;
    use tokio::sync::broadcast::error::RecvError;

    use crate::state::CommittedChange;

    const POWER_RECHECK: Duration = Duration::from_secs(15);
    let mut settings: Option<KeepAwakeSettings> = None;
    let mut recheck = tokio::time::interval(POWER_RECHECK);
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            () = cancellation.cancelled() => return,
            _ = recheck.tick(), if settings.is_none_or(|saved| saved.plugged_in != saved.on_battery) => {},
            change = changes.recv() => match change {
                Ok(CommittedChange::SystemSettings) | Err(RecvError::Lagged(_)) => settings = None,
                Ok(_) => continue,
                Err(RecvError::Closed) => return,
            },
        }
        if settings.is_none() {
            let result = tokio::select! {
                () = cancellation.cancelled() => return,
                result = read_settings(&database) => result,
            };
            match result {
                Ok(saved) => settings = Some(saved),
                Err(error) => tracing::warn!(%error, "could not read sleep settings"),
            }
        }
        let Some(saved) = settings else {
            continue;
        };
        let next = if saved.plugged_in == saved.on_battery {
            saved.plugged_in
        } else {
            tokio::select! {
                () = cancellation.cancelled() => return,
                source = desktop.power_source() => saved.mode(source),
            }
        };
        mode.send_if_modified(|current| std::mem::replace(current, next) != next);
    }
}

/// Follows `agents` until `cancellation` or until their sender closes, keeping one hold whose
/// reason names how many agents work, and dropping it once none do; `published` names the agents
/// a hold exists for.
pub(crate) async fn follow_agents<I: SleepInhibitor>(
    inhibitor: I,
    mut agents: watch::Receiver<AgentStatuses>,
    mut mode: watch::Receiver<KeepAwake>,
    published: SleepHoldState,
    cancellation: CancellationToken,
) {
    let mut current: Option<(AgentsWorking, I::Hold)> = None;
    let mut failing = false;
    loop {
        let working = if mode.borrow_and_update().holds_for_agents() {
            AgentsWorking::from_statuses(&agents.borrow_and_update())
        } else {
            None
        };
        match working {
            None => {
                if current.take().is_some() {
                    tracing::info!("agents no longer hold sleep off");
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
            changed = mode.changed() => if changed.is_err() { break },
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
    mut mode: watch::Receiver<KeepAwake>,
    published: SleepHoldState,
    cancellation: CancellationToken,
) {
    let mut inputs = published.terminal_input_at.subscribe();
    // Input recorded before this follower first ran counts too.
    inputs.mark_changed();
    loop {
        if !mode.borrow_and_update().holds_for_terminals() {
            tokio::select! {
                () = cancellation.cancelled() => return,
                changed = mode.changed() => if changed.is_err() { return },
            }
            // Ignore input typed while the hold was off.
            inputs.mark_unchanged();
            continue;
        }
        let stopped = tokio::select! {
            () = cancellation.cancelled() => true,
            () = hold_for_terminal_input(&inhibitor, &mut inputs, &published) => true,
            disabled = mode.wait_for(|mode| !mode.holds_for_terminals()) => disabled.is_err(),
        };
        published.hold_terminal_until(None);
        if stopped {
            return;
        }
    }
}

async fn hold_for_terminal_input(
    inhibitor: &impl IdleSuspendInhibitor,
    inputs: &mut watch::Receiver<Option<Instant>>,
    published: &SleepHoldState,
) {
    let mut quiet_until: Option<Instant> = None;
    loop {
        if inputs.changed().await.is_err() {
            return;
        }
        let Some(input_at) = *inputs.borrow_and_update() else {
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
        let Some(last_input_at) = hold_while_in_use(inputs, idle_suspend, published).await else {
            return;
        };
        drop(hold);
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
        tokio::select! {
            () = tokio::time::sleep_until(awake_until) => published.hold_terminal_until(None),
            // The next hold names its own end, so what peers were told stands until then.
            changed = inputs.changed() => match changed {
                Ok(()) => inputs.mark_changed(),
                Err(_) => return,
            },
        }
    }
}

/// Holds while `idle_suspend` says input keeps the desktop held, returning when the latest of
/// `inputs` arrived once that has passed since it, and keeping in `published` when the desktop
/// may idle-suspend the machine.
async fn hold_while_in_use(
    inputs: &mut watch::Receiver<Option<Instant>>,
    idle_suspend: IdleSuspend,
    published: &SleepHoldState,
) -> Option<Instant> {
    loop {
        let input_at = inputs.borrow_and_update().unwrap_or_else(Instant::now);
        let ends_at = input_at + idle_suspend.hold_after_input();
        published.hold_terminal_until(Some(hold_end_on_clock(
            input_at + idle_suspend.awake_after_input_min(),
        )));
        tokio::select! {
            () = tokio::time::sleep_until(ends_at) => return Some(input_at),
            changed = inputs.changed() => changed.ok()?,
        }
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
        mode: watch::Sender<KeepAwake>,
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
            let (mode, active) = watch::channel(KeepAwake::AgentsAndTerminals);
            let task = tokio::spawn(follow_agents(
                inhibitor,
                receiver,
                active,
                published.clone(),
                cancellation.clone(),
            ));
            Self {
                mode,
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
    async fn changing_modes_releases_and_resumes_an_already_working_agents_hold() {
        let mut follower =
            Follower::start(statuses(vec![agent("a", AgentActivity::Working, 1)]), 0);
        assert_eq!(follower.next().await, held("1 agent working"));
        follower.mode.send_replace(KeepAwake::Terminals);
        assert_eq!(follower.next().await, released("1 agent working"));
        published_agents(&follower.published, None).await;
        follower.mode.send_replace(KeepAwake::AgentsAndTerminals);
        assert_eq!(follower.next().await, held("1 agent working"));
        follower.stop().await;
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
        mode: watch::Sender<KeepAwake>,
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
            let (mode, active) = watch::channel(KeepAwake::AgentsAndTerminals);
            let task = tokio::spawn(follow_terminal_use(
                desktop,
                active,
                published.clone(),
                cancellation.clone(),
            ));
            Self {
                mode,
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
    async fn off_drops_a_terminal_hold_and_discards_input_until_reenabled() {
        let mut follower = TerminalFollower::start(Some(idle_suspend(
            Duration::from_mins(5),
            IdleSuspendCountStart::LocalInput,
        )));
        follower.input().await;
        assert_eq!(follower.events.try_recv(), Ok(held("terminal")));
        follower.mode.send_replace(KeepAwake::Off);
        follower.settle().await;
        assert_eq!(follower.events.try_recv(), Ok(released("terminal")));
        assert_eq!(follower.published.current(), SleepHolds::default());
        follower.input().await;
        follower.mode.send_replace(KeepAwake::Terminals);
        follower.settle().await;
        assert!(follower.events.try_recv().is_err());
        follower.input().await;
        assert_eq!(follower.events.try_recv(), Ok(held("terminal")));
        follower.cancellation.cancel();
        follower.task.await.unwrap();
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
