//! Agent threads: a conversation's durable state with its owner and lifecycle, which outlive a
//! server restart and replicate between hosts.

use std::{collections::VecDeque, fmt};

use super::{
    AGENT_SUBAGENTS_MAX, AgentActivity, AgentActivityRevision, AgentContextTokens, AgentContextUse,
    AgentConversationId, AgentHarness, AgentReport, AgentSubagent, AgentSubagentId,
    AgentSubagentIds, AgentSubagentType, AgentTaskIds, AgentText, AgentTime, AgentTurnEnding,
    AgentTurnsTaken, AgentTypedAnswer, AgentWorkingDirectory, ClaudeHome,
};
use crate::{
    MachineName, RemoteHost, RemoteHostError, SessionName, terminal_activity::TerminalPaneId,
};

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

impl From<MachineName> for AgentHostName {
    fn from(machine: MachineName) -> Self {
        Self(machine.as_remote_host().clone())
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
    /// Its `SessionEnd` hook reported, for a reason other than `/clear`: the agent exited.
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

/// A subagent's stop as a thread holds it: the subagent, and when the last report of its stop
/// was observed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentSubagentStop {
    pub id: AgentSubagentId,
    pub at: AgentTime,
}

/// The subagents and background agents a thread runs. Their hooks arrive out of order with the
/// main thread's, so they keep their own order: a stop holds against the hooks observed until
/// it, a later hook is a resumed run that counts again, since Claude Code resumes a subagent
/// under its ID, and a start older than the last turn's list is covered by it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSubagents {
    live: Vec<AgentSubagent>,
    stopped: VecDeque<AgentSubagentStop>,
    listed_at: Option<AgentTime>,
}

impl AgentSubagents {
    /// Subagents as a thread last held them: the first [`AGENT_SUBAGENTS_MAX`] distinct live
    /// ones, of which a stopped one does not count as live, and the first
    /// [`AGENT_SUBAGENTS_MAX`] distinct stops, each at its latest time.
    #[must_use]
    pub fn new(
        live: impl IntoIterator<Item = AgentSubagent>,
        stopped: impl IntoIterator<Item = AgentSubagentStop>,
        listed_at: Option<AgentTime>,
    ) -> Self {
        let mut kept_stops: VecDeque<AgentSubagentStop> = VecDeque::new();
        for stop in stopped {
            if let Some(held) = kept_stops.iter_mut().find(|held| held.id == stop.id) {
                held.at = held.at.max(stop.at);
            } else if kept_stops.len() < AGENT_SUBAGENTS_MAX {
                kept_stops.push_back(stop);
            }
        }
        let mut kept: Vec<AgentSubagent> = Vec::new();
        for subagent in live {
            if kept.len() == AGENT_SUBAGENTS_MAX {
                break;
            }
            let stopped = kept_stops.iter().any(|stop| stop.id == subagent.id);
            if !stopped && !kept.iter().any(|held| held.id == subagent.id) {
                kept.push(subagent);
            }
        }
        Self {
            live: kept,
            stopped: kept_stops,
            listed_at,
        }
    }

    /// Still running, in the order they started.
    #[must_use]
    pub fn live(&self) -> &[AgentSubagent] {
        &self.live
    }

    /// The types of the live subagents whose hooks named one, in the order they started.
    pub fn live_types(&self) -> impl Iterator<Item = &AgentSubagentType> {
        self.live
            .iter()
            .filter_map(|subagent| subagent.agent_type.as_ref())
    }

    /// Stopped and not resumed since, oldest stop first, up to [`AGENT_SUBAGENTS_MAX`].
    pub fn stopped(&self) -> impl ExactSizeIterator<Item = &AgentSubagentStop> {
        self.stopped.iter()
    }

    /// When the last stopped turn listed the subagents still running.
    #[must_use]
    pub const fn listed_at(&self) -> Option<AgentTime> {
        self.listed_at
    }

    /// Whether a hook observed at `at` comes from a run of `id` that stopped since.
    fn stopped_since(&self, id: &AgentSubagentId, at: AgentTime) -> bool {
        self.stopped
            .iter()
            .any(|stop| stop.id == *id && at <= stop.at)
    }

    fn forget_stop(&mut self, id: &AgentSubagentId) {
        self.stopped.retain(|stop| stop.id != *id);
    }

    /// Counts a subagent as running from `at`, unless it stopped at or after `at`, a later list
    /// covers it, or the bound leaves no room, and learns the type of a live one whose earlier
    /// hooks named none. A start after its stop is a resumed run, which forgets the stop.
    /// Returns whether it changed the live subagents.
    pub(super) fn start(&mut self, subagent: AgentSubagent, at: AgentTime) -> bool {
        if let Some(live) = self.live.iter_mut().find(|live| live.id == subagent.id) {
            let typed = live.agent_type.is_none() && subagent.agent_type.is_some();
            if typed {
                live.agent_type = subagent.agent_type;
            }
            return typed;
        }
        let covered = self.listed_at.is_some_and(|listed| at < listed);
        if covered || self.stopped_since(&subagent.id, at) || self.live.len() == AGENT_SUBAGENTS_MAX
        {
            return false;
        }
        self.forget_stop(&subagent.id);
        self.live.push(subagent);
        true
    }

    /// Records that `id` stopped at `at`, raising the time of an earlier stop. Returns whether it
    /// changed the live subagents.
    pub(super) fn stop(&mut self, id: AgentSubagentId, at: AgentTime) -> bool {
        let was_live = self.live.len();
        self.live.retain(|live| live.id != id);
        let earlier = self
            .stopped
            .iter()
            .position(|stop| stop.id == id)
            .and_then(|index| self.stopped.remove(index));
        if earlier.is_none() && self.stopped.len() == AGENT_SUBAGENTS_MAX {
            self.stopped.pop_front();
        }
        let at = earlier.map_or(at, |earlier| earlier.at.max(at));
        self.stopped.push_back(AgentSubagentStop { id, at });
        self.live.len() != was_live
    }

    /// Takes the subagents a turn listed as running at `at` as the live ones, keeping the types
    /// their hooks named. A listed subagent that stopped before `at` was resumed, which forgets
    /// its stop; one that stopped at or after `at` stays stopped.
    pub(super) fn list(&mut self, ids: &AgentSubagentIds, at: AgentTime) -> bool {
        if self.listed_at.is_some_and(|listed| at < listed) {
            return false;
        }
        self.listed_at = Some(at);
        let live: Vec<_> = ids
            .as_slice()
            .iter()
            .filter(|id| !self.stopped_since(id, at))
            .map(|id| AgentSubagent {
                id: id.clone(),
                agent_type: self
                    .live
                    .iter()
                    .find(|live| live.id == *id)
                    .and_then(|live| live.agent_type.clone()),
            })
            .collect();
        for subagent in &live {
            self.forget_stop(&subagent.id);
        }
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

/// Whether nothing runs for a thread that has not ended: it is done or failed with no subagent
/// working for it.
pub(super) fn runs_nothing(activity: &AgentActivity, subagents: &AgentSubagents) -> bool {
    matches!(activity, AgentActivity::Done(_) | AgentActivity::Errored(_))
        && subagents.live().is_empty()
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
    /// An answer typed into the question dialog the thread waits on, while that dialog stays
    /// open; only the thread's owner records one.
    pub typed_answer: Option<AgentTypedAnswer>,
    /// When its latest turn started, kept once the turn ends; absent until one starts.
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
    #[must_use]
    pub const fn turns_taken(&self) -> AgentTurnsTaken {
        AgentTurnsTaken::new(&self.activity, self.turn_started_at)
    }

    /// Whether nothing runs for it: it ended, or it is done or failed with no subagent working
    /// for it.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.ended.is_some() || runs_nothing(&self.activity, &self.subagents)
    }

    /// The host closes an unprompted thread, a cleared thread, or one that exited after a
    /// finished turn. Codex's daemon can report `SessionEnd` after the terminal client is gone,
    /// so returning to the shell also counts as a Codex exit.
    #[must_use]
    pub fn closing_end(&self) -> Option<AgentThreadEnd> {
        let end = self.ended?;
        let exited = match end.reason {
            _ if self.turns_taken() == AgentTurnsTaken::None => return Some(end),
            AgentThreadEndReason::Clear => return Some(end),
            AgentThreadEndReason::SessionEnd => true,
            AgentThreadEndReason::ShellReturned => self.key.harness == AgentHarness::Codex,
            AgentThreadEndReason::PaneClosed
            | AgentThreadEndReason::ProcessGone
            | AgentThreadEndReason::Replaced => false,
        };
        let finished = matches!(
            self.activity,
            AgentActivity::Done(None | Some(AgentTurnEnding::Answered))
        ) && self.subagents.live().is_empty();
        (exited && finished).then_some(end)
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

    /// A done thread `owner` holds at `version`, whose turn started and last activity were at
    /// `at`.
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
            typed_answer: None,
            turn_started_at: Some(AgentTime::from_unix_micros(at)),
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
    fn clear_and_reported_exits_after_a_finished_turn_close_claude_threads() {
        let ending = |activity: AgentActivity, reason: AgentThreadEndReason| {
            let mut thread = thread("tower", version(1, 1), 10);
            thread.activity = activity;
            let end = AgentThreadEnd {
                at: AgentTime::from_unix_micros(20),
                reason,
            };
            thread.ended = Some(end);
            (thread, end)
        };
        let closes = |activity: AgentActivity, reason| {
            let (thread, end) = ending(activity, reason);
            match thread.closing_end() {
                Some(closing) => {
                    assert_eq!(closing, end);
                    true
                }
                None => false,
            }
        };
        let answered = || AgentActivity::Done(Some(AgentTurnEnding::Answered));
        let failed = AgentActivity::Errored(crate::agents::AgentFailure {
            kind: AgentText::from_text("api_error").unwrap(),
            message: None,
        });

        assert!(closes(answered(), AgentThreadEndReason::SessionEnd));
        assert!(closes(
            AgentActivity::Done(None),
            AgentThreadEndReason::SessionEnd
        ));
        assert!(closes(AgentActivity::Working, AgentThreadEndReason::Clear));

        for unfinished in [
            AgentActivity::Working,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
            failed,
        ] {
            assert!(
                !closes(unfinished.clone(), AgentThreadEndReason::SessionEnd),
                "{unfinished:?}"
            );
        }
        for unreported in [
            AgentThreadEndReason::PaneClosed,
            AgentThreadEndReason::ShellReturned,
            AgentThreadEndReason::ProcessGone,
            AgentThreadEndReason::Replaced,
        ] {
            assert!(!closes(answered(), unreported), "{unreported:?}");
        }

        let (mut delegating, _) = ending(answered(), AgentThreadEndReason::SessionEnd);
        delegating.subagents = AgentSubagents::new(
            [AgentSubagent {
                id: AgentSubagentId::try_new("a".to_owned()).unwrap(),
                agent_type: None,
            }],
            [],
            None,
        );
        assert_eq!(delegating.closing_end(), None, "its subagent still ran");
        assert_eq!(
            thread("tower", version(1, 1), 10).closing_end(),
            None,
            "it has not ended"
        );
    }

    #[test]
    fn returning_to_the_shell_closes_a_finished_codex_turn_but_keeps_unfinished_work_for_review() {
        let mut codex = thread("tower", version(1, 1), 10);
        codex.key.harness = AgentHarness::Codex;
        codex.activity = AgentActivity::Done(Some(AgentTurnEnding::Answered));
        let end = AgentThreadEnd {
            at: AgentTime::from_unix_micros(20),
            reason: AgentThreadEndReason::ShellReturned,
        };

        assert_eq!(codex.closing_end(), None);
        codex.ended = Some(end);
        assert_eq!(codex.closing_end(), Some(end));

        codex.activity = AgentActivity::Working;
        assert_eq!(codex.closing_end(), None);
        codex.activity = AgentActivity::Done(Some(AgentTurnEnding::Aborted));
        assert_eq!(codex.closing_end(), None);
    }

    #[test]
    fn any_end_closes_a_thread_that_never_took_a_turn() {
        for reason in [
            AgentThreadEndReason::SessionEnd,
            AgentThreadEndReason::PaneClosed,
            AgentThreadEndReason::ShellReturned,
            AgentThreadEndReason::ProcessGone,
            AgentThreadEndReason::Replaced,
        ] {
            let mut unprompted = thread("tower", version(1, 0), 10);
            unprompted.turn_started_at = None;
            let end = AgentThreadEnd {
                at: AgentTime::from_unix_micros(20),
                reason,
            };
            unprompted.ended = Some(end);
            assert_eq!(unprompted.turns_taken(), AgentTurnsTaken::None);
            assert_eq!(unprompted.closing_end(), Some(end), "{reason:?}");
        }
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

    fn subagent_id(raw: &str) -> AgentSubagentId {
        AgentSubagentId::try_new(raw.to_owned()).unwrap()
    }

    fn untyped_subagent(raw: &str) -> AgentSubagent {
        AgentSubagent {
            id: subagent_id(raw),
            agent_type: None,
        }
    }

    fn subagent_stop(raw: &str, micros: i64) -> AgentSubagentStop {
        AgentSubagentStop {
            id: subagent_id(raw),
            at: AgentTime::from_unix_micros(micros),
        }
    }

    #[test]
    fn subagents_restore_their_stop_times_without_counting_stopped_ones_as_live() {
        let live = |raw: &str| AgentSubagent {
            id: subagent_id(raw),
            agent_type: AgentSubagentType::from_text("Explore"),
        };
        let subagents = AgentSubagents::new(
            [live("a"), live("b"), live("a")],
            [
                subagent_stop("b", 5),
                subagent_stop("c", 2),
                subagent_stop("b", 7),
            ],
            None,
        );
        assert_eq!(subagents.live(), [live("a")]);
        assert_eq!(
            subagents.stopped().collect::<Vec<_>>(),
            [&subagent_stop("b", 7), &subagent_stop("c", 2)]
        );
    }

    #[test]
    fn a_stopped_subagent_counts_again_only_from_a_hook_after_its_stop() {
        let at = AgentTime::from_unix_micros;
        let mut subagents = AgentSubagents::default();
        assert!(subagents.start(untyped_subagent("a"), at(1)));
        assert!(subagents.stop(subagent_id("a"), at(5)));
        assert!(!subagents.start(untyped_subagent("a"), at(4)));
        assert!(!subagents.start(untyped_subagent("a"), at(5)));
        assert!(subagents.start(untyped_subagent("a"), at(6)));
        assert_eq!(subagents.live(), [untyped_subagent("a")]);
        assert_eq!(subagents.stopped().len(), 0);
    }

    #[test]
    fn a_second_stop_raises_the_stop_time() {
        let at = AgentTime::from_unix_micros;
        let mut subagents = AgentSubagents::default();
        subagents.stop(subagent_id("a"), at(5));
        subagents.stop(subagent_id("a"), at(8));
        subagents.stop(subagent_id("a"), at(6));
        assert_eq!(
            subagents.stopped().collect::<Vec<_>>(),
            [&subagent_stop("a", 8)]
        );
        assert!(!subagents.start(untyped_subagent("a"), at(7)));
        assert!(subagents.start(untyped_subagent("a"), at(9)));
    }

    #[test]
    fn a_turns_list_counts_a_subagent_that_stopped_before_it_but_not_after() {
        let at = AgentTime::from_unix_micros;
        let listed = AgentSubagentIds::from_ids([subagent_id("resumed"), subagent_id("late")]);
        let mut subagents = AgentSubagents::default();
        subagents.stop(subagent_id("resumed"), at(5));
        subagents.stop(subagent_id("late"), at(6));
        assert!(subagents.list(&listed, at(6)));
        assert_eq!(subagents.live(), [untyped_subagent("resumed")]);
        assert_eq!(
            subagents.stopped().collect::<Vec<_>>(),
            [&subagent_stop("late", 6)]
        );
    }

    #[test]
    fn a_live_subagent_learns_its_type_from_a_later_hook_and_keeps_it_through_a_list() {
        let id = subagent_id;
        let explore = AgentSubagentType::from_text("Explore");
        let mut subagents = AgentSubagents::default();
        let at = AgentTime::from_unix_micros;
        assert!(subagents.start(
            AgentSubagent {
                id: id("a"),
                agent_type: None,
            },
            at(1),
        ));
        assert!(subagents.start(
            AgentSubagent {
                id: id("a"),
                agent_type: explore.clone(),
            },
            at(2),
        ));
        assert!(!subagents.start(
            AgentSubagent {
                id: id("a"),
                agent_type: AgentSubagentType::from_text("Plan"),
            },
            at(3),
        ));
        subagents.list(&AgentSubagentIds::from_ids([id("a"), id("b")]), at(4));
        assert_eq!(
            subagents.live(),
            [
                AgentSubagent {
                    id: id("a"),
                    agent_type: explore.clone(),
                },
                AgentSubagent {
                    id: id("b"),
                    agent_type: None,
                },
            ]
        );
        assert_eq!(
            subagents.live_types().collect::<Vec<_>>(),
            [&explore.unwrap()]
        );
    }
}
