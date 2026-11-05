//! Agent threads: a conversation's durable state with its owner and lifecycle, which outlive a
//! server restart and replicate between hosts.

use std::{collections::VecDeque, fmt};

use super::{
    AGENT_SUBAGENTS_MAX, AgentActivity, AgentActivityRevision, AgentContextTokens, AgentContextUse,
    AgentConversationId, AgentHarness, AgentReport, AgentSubagentId, AgentSubagentIds,
    AgentTaskIds, AgentText, AgentTime, AgentWorkingDirectory, ClaudeHome,
};
use crate::{RemoteHost, RemoteHostError, SessionName, terminal_activity::TerminalPaneId};

/// A conversation's identity on every host: its harness and its conversation ID.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentThreadKey {
    pub harness: AgentHarness,
    pub conversation: AgentConversationId,
}

/// A machine among the hosts that share agent threads, by the name `[remote] name` gives it,
/// which its peers' SSH aliases for it match, such as `tower`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentHostName(RemoteHost);

impl AgentHostName {
    pub fn try_new(value: String) -> Result<Self, RemoteHostError> {
        RemoteHost::try_new(value).map(Self)
    }
}

/// A configured host's alias names the machine it reaches.
impl From<RemoteHost> for AgentHostName {
    fn from(host: RemoteHost) -> Self {
        Self(host)
    }
}

impl AsRef<str> for AgentHostName {
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl fmt::Display for AgentHostName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The epoch a host mints after `held` at `now`: one past it, and no lower than the Unix second
/// `now` falls in. Epochs compare without clocks; the floor only keeps a store that forgot what
/// it minted, being wiped or put back to an older copy, from minting an epoch it gave out before.
pub(super) fn epoch_after(held: u64, now: AgentTime) -> u64 {
    let second = u64::try_from(now.unix_micros().div_euclid(1_000_000)).unwrap_or(0);
    held.saturating_add(1).max(second)
}

/// Orders a thread's takeovers: its registration, a claim by another host, a revival after it
/// ended, and its owner's rename.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentOwnerEpoch(u64);

impl AgentOwnerEpoch {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The epoch a takeover at `now` mints after this one, as [`epoch_after`] does; a thread's
    /// registration mints it after the default.
    #[must_use]
    pub(super) fn after(self, now: AgentTime) -> Self {
        Self(epoch_after(self.0, now))
    }
}

/// Orders one host's stored rows, threads and reviews alike, in the order it wrote them, so a
/// peer that pulled up to one revision asks only for the rows after it.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentSyncRevision(u64);

impl AgentSyncRevision {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Names one life of a host's agent store: a new database, an imported one, or a renamed host
/// starts another, whose sync revisions a peer pulls from the start.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentStoreIncarnation(u64);

impl AgentStoreIncarnation {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Orders a thread's states. A takeover mints a higher epoch, so the new owner's activity reads
/// as newer even when its revision counter restarted or lagged.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentThreadVersion {
    pub owner_epoch: AgentOwnerEpoch,
    pub activity_revision: AgentActivityRevision,
}

/// Why a thread ended.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentThreadEndReason {
    /// Its `SessionEnd` hook reported, for a reason other than `/clear`.
    SessionEnd,
    /// `/clear` replaced it, which closes it.
    Clear,
    PaneClosed,
    /// Its pane's foreground process returned to a shell.
    ShellReturned,
    /// Its agent's process is gone.
    ProcessGone,
    /// Another conversation reported from its pane, without `/clear`.
    Replaced,
}

impl AgentThreadEndReason {
    /// Whether the end closes the thread, as a review by the host it ended on.
    #[must_use]
    pub const fn closes_thread(self) -> bool {
        matches!(self, Self::Clear)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentThreadEnd {
    pub at: AgentTime,
    pub reason: AgentThreadEndReason,
}

impl AgentThreadEnd {
    /// Whether `report` takes up the thread again: activity after its end, such as a resume.
    pub(super) fn revived_by(self, report: &AgentReport) -> bool {
        report.event.registers() && report.observed_at > self.at
    }
}

/// The subagents and background agents a thread runs. Their hooks arrive out of order with the
/// main thread's, so they keep their own order: a stop is final, and a start older than the
/// last turn's list is covered by it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSubagents {
    live: Vec<AgentSubagentId>,
    stopped: VecDeque<AgentSubagentId>,
    listed_at: Option<AgentTime>,
}

impl AgentSubagents {
    /// Subagents as a thread last held them; a stopped one never counts as live.
    #[must_use]
    pub fn new(
        live: &AgentSubagentIds,
        stopped: &AgentSubagentIds,
        listed_at: Option<AgentTime>,
    ) -> Self {
        let stopped: VecDeque<_> = stopped.as_slice().iter().cloned().collect();
        let live = live
            .as_slice()
            .iter()
            .filter(|id| !stopped.contains(id))
            .cloned()
            .collect();
        Self {
            live,
            stopped,
            listed_at,
        }
    }

    /// Still running, in the order they started.
    #[must_use]
    pub fn live(&self) -> &[AgentSubagentId] {
        &self.live
    }

    /// Stopped, oldest first, up to [`AGENT_SUBAGENTS_MAX`].
    pub fn stopped(&self) -> impl ExactSizeIterator<Item = &AgentSubagentId> {
        self.stopped.iter()
    }

    /// When the last stopped turn listed the subagents still running.
    #[must_use]
    pub const fn listed_at(&self) -> Option<AgentTime> {
        self.listed_at
    }

    /// Counts a subagent as running from `at`, unless it stopped, a later list covers it, or the
    /// bound leaves no room. Returns whether it was not counted yet.
    pub(super) fn start(&mut self, id: AgentSubagentId, at: AgentTime) -> bool {
        let covered = self.listed_at.is_some_and(|listed| at < listed);
        if covered
            || self.stopped.contains(&id)
            || self.live.contains(&id)
            || self.live.len() == AGENT_SUBAGENTS_MAX
        {
            return false;
        }
        self.live.push(id);
        true
    }

    pub(super) fn stop(&mut self, id: AgentSubagentId) -> bool {
        let was_live = self.live.len();
        self.live.retain(|live| *live != id);
        if !self.stopped.contains(&id) {
            if self.stopped.len() == AGENT_SUBAGENTS_MAX {
                self.stopped.pop_front();
            }
            self.stopped.push_back(id);
        }
        self.live.len() != was_live
    }

    pub(super) fn list(&mut self, ids: &AgentSubagentIds, at: AgentTime) -> bool {
        if self.listed_at.is_some_and(|listed| at < listed) {
            return false;
        }
        self.listed_at = Some(at);
        let live: Vec<_> = ids
            .as_slice()
            .iter()
            .filter(|id| !self.stopped.contains(id))
            .cloned()
            .collect();
        let changed = live != self.live;
        self.live = live;
        changed
    }

    /// Forgets the running ones, which an ended thread no longer waits on.
    pub(super) fn end(&mut self) {
        self.live.clear();
    }

    pub(super) fn count(&self) -> u32 {
        // The bound keeps the count far below `u32::MAX`.
        u32::try_from(self.live.len()).unwrap_or(u32::MAX)
    }
}

/// A thread's durable state: its agent as the owner's registry holds it, without what only a
/// running turn needs, with its owner and lifecycle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThread {
    pub key: AgentThreadKey,
    pub owner: AgentHostName,
    pub version: AgentThreadVersion,
    /// Absent until a pane inspection named it.
    pub session: Option<SessionName>,
    /// On the owner's default tmux server.
    pub pane: TerminalPaneId,
    pub working_directory: Option<AgentWorkingDirectory>,
    pub claude_home: Option<ClaudeHome>,
    pub title: Option<AgentText>,
    pub tasks: AgentTaskIds,
    pub activity: AgentActivity,
    pub turn_started_at: Option<AgentTime>,
    pub activity_changed_at: AgentTime,
    pub reported_at: AgentTime,
    pub context: Option<AgentContextUse>,
    pub context_tokens: Option<AgentContextTokens>,
    pub subagents: AgentSubagents,
    pub first_seen_at: AgentTime,
    pub ended: Option<AgentThreadEnd>,
}

impl AgentThread {
    /// Whether nothing runs for it: it ended, or it is done or failed with no subagent working
    /// for it.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.ended.is_some()
            || (matches!(
                self.activity,
                AgentActivity::Done(_) | AgentActivity::Errored(_)
            ) && self.subagents.live().is_empty())
    }

    /// When it last did something: its activity's last change, or its end.
    #[must_use]
    pub fn last_activity_at(&self) -> AgentTime {
        self.ended.map_or(self.activity_changed_at, |end| {
            end.at.max(self.activity_changed_at)
        })
    }

    /// Who holds the thread's row, and since which takeover.
    #[must_use]
    pub fn ownership(&self) -> AgentThreadOwnership {
        AgentThreadOwnership {
            owner: self.owner.clone(),
            epoch: self.version.owner_epoch,
        }
    }

    /// How a merge takes `pulled`, a row `peer` sent, over `held`: only a row's owner sends it,
    /// and the held row gives way as [`AgentThreadOwnership::yields_to`] decides.
    #[must_use]
    pub fn merge_pulled(held: Option<&Self>, pulled: &Self, peer: &AgentHostName) -> AgentRowMerge {
        if pulled.owner != *peer {
            return AgentRowMerge::Rejected;
        }
        if held.is_none_or(|held| held.ownership().yields_to(&pulled.ownership())) {
            AgentRowMerge::Taken
        } else {
            AgentRowMerge::Kept
        }
    }

    /// The thread taken up again by its owner after it ended, at `now`: at a later epoch, with
    /// its revision.
    fn revived(self, now: AgentTime) -> Self {
        Self {
            version: AgentThreadVersion {
                owner_epoch: self.version.owner_epoch.after(now),
                ..self.version
            },
            ended: None,
            ..self
        }
    }

    /// The thread taken over by `host` at `now`: at a later epoch, with the revision it
    /// replicated, and no session until this host's inspection names one.
    fn claimed_by(self, host: AgentHostName, now: AgentTime) -> Self {
        Self {
            owner: host,
            session: None,
            ..self.revived(now)
        }
    }

    /// The thread as `owner`'s row once its owner was renamed to `owner` at `now`: at a later
    /// epoch, so the new name's row outranks the old name's wherever peers hold it, whichever
    /// name sorts higher.
    #[must_use]
    pub fn renamed_to(self, owner: AgentHostName, now: AgentTime) -> Self {
        Self {
            owner,
            version: AgentThreadVersion {
                owner_epoch: self.version.owner_epoch.after(now),
                ..self.version
            },
            ..self
        }
    }
}

/// The host that holds a thread's row and the takeover it holds it since, which decide between
/// two hosts' rows of the thread without clocks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThreadOwnership {
    pub owner: AgentHostName,
    pub epoch: AgentOwnerEpoch,
}

impl AgentThreadOwnership {
    /// Whether a row held as `self` gives way to one held as `other`: its owner's later row
    /// replaces it, and between different owners the higher epoch wins, then the higher host
    /// name.
    #[must_use]
    pub fn yields_to(&self, other: &Self) -> bool {
        self.owner == other.owner || (other.epoch, &other.owner) > (self.epoch, &self.owner)
    }
}

/// What a merge does with a row a peer sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentRowMerge {
    /// The peer does not own the row, which only its owner sends.
    Rejected,
    /// The held row stands.
    Kept,
    /// The pulled row replaces the held one.
    Taken,
}

/// How this host takes up a thread that a report names and its live registry does not hold,
/// from the thread's stored row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentThreadAdoption {
    /// No row: the report registers a new thread, if its event can.
    Fresh,
    /// This host owns the row and it has not ended: it is held again as it was.
    Restore(AgentThread),
    /// This host owns the row and it ended: it is held again at a later epoch, with its
    /// revision.
    Revive(AgentThread),
    /// Another host owns the row: this host takes it over at a later epoch, with the revision it
    /// replicated.
    Claim(AgentThread),
    /// The row stands: the report is not activity after its end, or cannot take over another
    /// host's thread.
    Refused,
}

impl AgentThreadAdoption {
    /// Only activity a registering event proves revives an ended thread or moves one to `host`,
    /// which mints the epoch it takes the thread up at `now`.
    #[must_use]
    pub fn decide(
        stored: Option<AgentThread>,
        host: &AgentHostName,
        report: &AgentReport,
        now: AgentTime,
    ) -> Self {
        let Some(thread) = stored else {
            return Self::Fresh;
        };
        if thread.owner != *host {
            return if report.event.registers() {
                Self::Claim(thread.claimed_by(host.clone(), now))
            } else {
                Self::Refused
            };
        }
        match thread.ended {
            None => Self::Restore(thread),
            Some(end) if end.revived_by(report) => Self::Revive(thread.revived(now)),
            Some(_) => Self::Refused,
        }
    }

    /// The version the thread is held at, if it is.
    #[must_use]
    pub const fn version(&self) -> Option<AgentThreadVersion> {
        match self {
            Self::Restore(thread) | Self::Revive(thread) | Self::Claim(thread) => {
                Some(thread.version)
            }
            Self::Fresh | Self::Refused => None,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::agents::{AgentEvent, AgentSessionStartSource};

    pub(in crate::agents) fn host(name: &str) -> AgentHostName {
        AgentHostName::try_new(name.to_owned()).unwrap()
    }

    pub(in crate::agents) fn version(
        owner_epoch: u64,
        activity_revision: u64,
    ) -> AgentThreadVersion {
        AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(owner_epoch),
            activity_revision: AgentActivityRevision::new(activity_revision),
        }
    }

    fn key() -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("main".to_owned()).unwrap(),
        }
    }

    /// A done thread `owner` holds at `version`, last active at `at`.
    pub(in crate::agents) fn thread(
        owner: &str,
        version: AgentThreadVersion,
        at: i64,
    ) -> AgentThread {
        AgentThread {
            key: key(),
            owner: host(owner),
            version,
            session: SessionName::try_new("orchard".to_owned()).ok(),
            pane: TerminalPaneId::new(1),
            working_directory: None,
            claude_home: None,
            title: None,
            tasks: AgentTaskIds::default(),
            activity: AgentActivity::Done(None),
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(at),
            reported_at: AgentTime::from_unix_micros(at),
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: AgentTime::from_unix_micros(at),
            ended: None,
        }
    }

    fn report(at: i64, event: AgentEvent) -> AgentReport {
        AgentReport {
            thread: key(),
            pane: TerminalPaneId::new(2),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        }
    }

    fn ended(mut thread: AgentThread, at: i64) -> AgentThread {
        thread.ended = Some(AgentThreadEnd {
            at: AgentTime::from_unix_micros(at),
            reason: AgentThreadEndReason::SessionEnd,
        });
        thread
    }

    #[test]
    fn versions_order_by_epoch_before_revision() {
        assert!(version(0, 9) < version(1, 0));
        assert!(version(1, 2) < version(1, 3));
        assert_eq!(version(2, 5).max(version(1, 50)), version(2, 5));
    }

    #[test]
    fn a_hosts_live_row_restores_as_is_and_its_ended_row_revives_one_epoch_on() {
        let tower = host("tower");
        let prompt = report(20, AgentEvent::PromptSubmitted);
        let live = thread("tower", version(3, 7), 10);
        assert_eq!(
            AgentThreadAdoption::decide(Some(live.clone()), &tower, &prompt, prompt.observed_at),
            AgentThreadAdoption::Restore(live.clone())
        );

        let adoption = AgentThreadAdoption::decide(
            Some(ended(live.clone(), 15)),
            &tower,
            &prompt,
            prompt.observed_at,
        );
        assert_eq!(adoption.version(), Some(version(4, 7)));
        assert_eq!(
            adoption,
            AgentThreadAdoption::Revive(AgentThread {
                version: version(4, 7),
                ..live
            })
        );
    }

    #[test]
    fn an_ended_row_stands_against_reports_that_are_no_activity_after_its_end() {
        let tower = host("tower");
        let row = ended(thread("tower", version(0, 4), 10), 15);
        for report in [
            report(14, AgentEvent::PromptSubmitted),
            report(20, AgentEvent::Idle),
            report(
                20,
                AgentEvent::SubagentStopped(AgentSubagentId::try_new("a".to_owned()).unwrap()),
            ),
        ] {
            assert_eq!(
                AgentThreadAdoption::decide(Some(row.clone()), &tower, &report, report.observed_at),
                AgentThreadAdoption::Refused,
                "{:?}",
                report.event
            );
        }
    }

    #[test]
    fn another_hosts_row_is_claimed_one_epoch_on_with_its_replicated_revision() {
        let gus = host("gus");
        let start = report(
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        );
        let mut row = thread("tower", version(2, 40), 99);
        row.ended = Some(AgentThreadEnd {
            at: AgentTime::from_unix_micros(100),
            reason: AgentThreadEndReason::PaneClosed,
        });
        assert_eq!(
            AgentThreadAdoption::decide(Some(row), &gus, &start, start.observed_at),
            AgentThreadAdoption::Claim(AgentThread {
                owner: gus.clone(),
                version: version(3, 40),
                session: None,
                ..thread("tower", version(2, 40), 99)
            })
        );
        assert_eq!(
            AgentThreadAdoption::decide(
                Some(thread("tower", version(2, 40), 99)),
                &gus,
                &report(1, AgentEvent::Idle),
                start.observed_at,
            ),
            AgentThreadAdoption::Refused
        );
        assert_eq!(
            AgentThreadAdoption::decide(None, &gus, &start, start.observed_at),
            AgentThreadAdoption::Fresh
        );
    }

    #[test]
    fn takeovers_mint_epochs_past_the_held_one_and_no_lower_than_their_second() {
        let second = |seconds: i64| AgentTime::from_unix_micros(seconds * 1_000_000 + 999_999);
        let tower = host("tower");
        let prompt = report(20, AgentEvent::PromptSubmitted);
        let revived = |held, now| {
            AgentThreadAdoption::decide(
                Some(ended(thread("tower", version(held, 7), 10), 15)),
                &tower,
                &prompt,
                now,
            )
            .version()
        };
        // A store that forgot the epochs it minted, wiped or put back, still mints higher ones.
        assert_eq!(
            revived(3, second(1_700_000_000)),
            Some(version(1_700_000_000, 7))
        );
        assert_eq!(
            revived(1_700_000_005, second(1_700_000_000)),
            Some(version(1_700_000_006, 7))
        );
        let claimed = AgentThreadAdoption::decide(
            Some(thread("tower", version(3, 40), 99)),
            &host("gus"),
            &prompt,
            second(1_700_000_000),
        );
        assert_eq!(claimed.version(), Some(version(1_700_000_000, 40)));

        // A rename outranks the old name's row even when the new name sorts lower.
        let held = thread("tower", version(1_700_000_000, 9), 1);
        let renamed = held
            .clone()
            .renamed_to(host("atlas"), second(1_600_000_000));
        assert_eq!(renamed.version, version(1_700_000_001, 9));
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &renamed, &host("atlas")),
            AgentRowMerge::Taken
        );
    }

    #[test]
    fn a_pulled_row_is_taken_only_from_its_owner_and_by_owner_then_epoch_then_host() {
        let tower = host("tower");
        let gus = host("gus");
        let held = thread("tower", version(3, 9), 1);
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &thread("tower", version(3, 2), 2), &gus),
            AgentRowMerge::Rejected
        );
        // The owner's own later row replaces it, even if its counters restarted.
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &thread("tower", version(0, 1), 2), &tower),
            AgentRowMerge::Taken
        );
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &thread("gus", version(4, 0), 2), &gus),
            AgentRowMerge::Taken
        );
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &thread("gus", version(2, 99), 2), &gus),
            AgentRowMerge::Kept
        );
        // At one epoch the higher host name wins.
        assert_eq!(
            AgentThread::merge_pulled(Some(&held), &thread("gus", version(3, 99), 2), &gus),
            AgentRowMerge::Kept
        );
        assert_eq!(
            AgentThread::merge_pulled(None, &thread("gus", version(0, 0), 2), &gus),
            AgentRowMerge::Taken
        );
    }

    #[test]
    fn merges_of_every_owners_latest_row_converge_in_any_arrival_order() {
        let rows = [
            thread("tower", version(1, 30), 1),
            thread("gus", version(2, 4), 2),
            thread("atlas", version(2, 8), 3),
        ];
        let orders = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let merged = |order: [usize; 3]| {
            order
                .into_iter()
                .fold(None, |held: Option<&AgentThread>, index| {
                    let pulled = &rows[index];
                    match AgentThread::merge_pulled(held, pulled, &pulled.owner) {
                        AgentRowMerge::Taken => Some(pulled),
                        AgentRowMerge::Kept | AgentRowMerge::Rejected => held,
                    }
                })
        };
        for order in orders {
            assert_eq!(merged(order), Some(&rows[1]), "{order:?}");
        }
    }

    #[test]
    fn subagents_restore_without_counting_stopped_ones_as_live() {
        let id = |raw: &str| AgentSubagentId::try_new(raw.to_owned()).unwrap();
        let subagents = AgentSubagents::new(
            &AgentSubagentIds::from_ids([id("a"), id("b")]),
            &AgentSubagentIds::from_ids([id("b")]),
            None,
        );
        assert_eq!(subagents.live(), [id("a")]);
        assert_eq!(subagents.stopped().collect::<Vec<_>>(), [&id("b")]);
    }
}
