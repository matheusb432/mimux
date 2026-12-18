//! Reconciles the registry with what the harnesses record of the processes that run agents:
//! Claude Code's session files and Codex's thread writer locks. Both are undocumented, so they
//! only add what no report says: a session that ran while the server was down, or a process
//! that is gone without a hook saying so.

use std::collections::HashMap;

use super::{AgentRecord, AgentRegistry};
use crate::{
    agents::{
        AGENTS_MAX, AgentActivity, AgentConversationId, AgentHarness, AgentPaneObservation,
        AgentThreadEnd, AgentThreadEndReason, AgentThreadKey, AgentTime, AgentWorkingDirectory,
        ClaudeHome,
    },
    terminal_activity::{TerminalForeground, TerminalPaneId},
};

/// What a Claude Code session file says its session is doing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeSessionStatus {
    /// A turn runs.
    Busy,
    /// It waits at its prompt.
    Idle,
    /// Another status, such as `shell`, or none, which says nothing of a turn.
    Other,
}

/// A Claude Code session whose process runs on this machine's default tmux server, as its
/// session file and its process describe it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudeLiveSession {
    pub conversation: AgentConversationId,
    pub pane: TerminalPaneId,
    pub status: ClaudeSessionStatus,
    /// When the status last changed, when the file says.
    pub status_changed_at: Option<AgentTime>,
    pub working_directory: Option<AgentWorkingDirectory>,
    /// The home its process's `CLAUDE_CONFIG_DIR` names, as a hook would report it.
    pub claude_home: Option<ClaudeHome>,
}

/// Whether the process that runs a thread is there, as one of its harness's records says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentProcessLiveness {
    Running,
    Gone,
    /// The record could not be read, or says nothing either way.
    Unknown,
}

impl AgentProcessLiveness {
    /// What a thread's records say together: running when any says so, since a resumed session
    /// can leave a dead process's record beside its new one; gone only when every record says
    /// so; unknown without records, since a record that is missing proves nothing.
    #[must_use]
    pub fn combined(records: impl IntoIterator<Item = Self>) -> Self {
        records
            .into_iter()
            .reduce(|combined, record| match (combined, record) {
                (Self::Running, _) | (_, Self::Running) => Self::Running,
                (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
                (Self::Gone, Self::Gone) => Self::Gone,
            })
            .unwrap_or(Self::Unknown)
    }
}

impl AgentRegistry {
    /// Registers the thread of a running Claude Code session that no report named, as a startup
    /// does for sessions that ran while the server was down: busy as working and idle as done,
    /// in its pane when the inspection `panes` found a command running there that no live
    /// thread holds, and within the bound. A thread the registry knows keeps what its reports
    /// said. Returns whether it registered.
    pub fn recover_claude_session(
        &mut self,
        session: ClaudeLiveSession,
        panes: &[AgentPaneObservation],
        at: AgentTime,
    ) -> bool {
        let activity = match session.status {
            ClaudeSessionStatus::Busy => AgentActivity::Working,
            ClaudeSessionStatus::Idle => AgentActivity::Done(None),
            ClaudeSessionStatus::Other => return false,
        };
        let thread = AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: session.conversation,
        };
        let Some(observation) = panes.iter().find(|pane| pane.pane == session.pane) else {
            return false;
        };
        if observation.foreground == TerminalForeground::Shell
            || self.knows(&thread)
            || self.agents.len() >= AGENTS_MAX
            || self
                .agents
                .values()
                .any(|record| record.pane == session.pane)
        {
            return false;
        }
        // Reports after the status changed still apply, and none is newer than now.
        let since = session
            .status_changed_at
            .map_or(at, |changed| changed.min(at));
        let mut record = AgentRecord::registered(session.pane, since, at);
        record.session = Some(observation.session.clone());
        record.foreground_command_observed = true;
        record.working_directory = session.working_directory;
        record.claude_home = session.claude_home;
        if activity == AgentActivity::Working {
            record.turn_started_at = Some(since);
        }
        record.set_activity(activity, since);
        self.agents.insert(thread.clone(), record);
        self.dirty.insert(thread);
        true
    }

    /// Each live thread with the Claude home it runs under, which tells where its session file
    /// is.
    pub fn live_threads(&self) -> impl Iterator<Item = (&AgentThreadKey, Option<&ClaudeHome>)> {
        self.agents
            .iter()
            .map(|(thread, record)| (thread, record.claude_home.as_ref()))
    }

    /// Ends, at `checked_at`, each live thread whose process `processes` found gone, which no
    /// longer waits on its subagents; a thread that reported after the check began ran then, so
    /// it stays. Returns whether any ended.
    pub fn end_gone_processes(
        &mut self,
        processes: &HashMap<AgentThreadKey, AgentProcessLiveness>,
        checked_at: AgentTime,
    ) -> bool {
        let gone: Vec<_> = self
            .agents
            .iter()
            .filter(|(thread, record)| {
                record.reported_at <= checked_at
                    && processes.get(*thread) == Some(&AgentProcessLiveness::Gone)
            })
            .map(|(thread, _)| thread.clone())
            .collect();
        for thread in &gone {
            self.end(
                thread,
                AgentThreadEnd {
                    at: checked_at,
                    reason: AgentThreadEndReason::ProcessGone,
                },
            );
        }
        !gone.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        agents::{
            AgentEvent, AgentHostName, AgentReport, AgentSessionStartSource, AgentSubagent,
            AgentSubagentId, AgentTaskIds,
        },
    };

    fn at(micros: i64) -> AgentTime {
        AgentTime::from_unix_micros(micros)
    }

    fn thread(raw: &str, harness: AgentHarness) -> AgentThreadKey {
        AgentThreadKey {
            harness,
            conversation: AgentConversationId::try_new(raw.to_owned()).unwrap(),
        }
    }

    fn claude(raw: &str) -> AgentThreadKey {
        thread(raw, AgentHarness::ClaudeCode)
    }

    fn report(
        thread: AgentThreadKey,
        pane: u32,
        observed_at: i64,
        event: AgentEvent,
    ) -> AgentReport {
        AgentReport {
            thread,
            pane: TerminalPaneId::new(pane),
            observed_at: at(observed_at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        }
    }

    fn started() -> AgentEvent {
        AgentEvent::SessionStarted(AgentSessionStartSource::Other)
    }

    fn session(conversation: &str, pane: u32, status: ClaudeSessionStatus) -> ClaudeLiveSession {
        ClaudeLiveSession {
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
            pane: TerminalPaneId::new(pane),
            status,
            status_changed_at: Some(at(40)),
            working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
        }
    }

    fn panes(panes: &[(u32, &str)]) -> Vec<AgentPaneObservation> {
        panes
            .iter()
            .map(|(pane, process)| AgentPaneObservation {
                pane: TerminalPaneId::new(*pane),
                session: SessionName::try_new("orchard".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name(process),
                codex_action_required: false,
            })
            .collect()
    }

    fn host() -> AgentHostName {
        AgentHostName::try_new("tower".to_owned()).unwrap()
    }

    #[test]
    fn a_thread_counts_as_gone_only_when_every_record_of_it_says_so() {
        use AgentProcessLiveness::{Gone, Running, Unknown};
        assert_eq!(AgentProcessLiveness::combined([]), Unknown);
        assert_eq!(AgentProcessLiveness::combined([Gone]), Gone);
        assert_eq!(AgentProcessLiveness::combined([Gone, Gone]), Gone);
        assert_eq!(
            AgentProcessLiveness::combined([Gone, Running, Unknown]),
            Running
        );
        assert_eq!(AgentProcessLiveness::combined([Unknown, Running]), Running);
        assert_eq!(AgentProcessLiveness::combined([Gone, Unknown]), Unknown);
    }

    #[test]
    fn a_busy_session_registers_working_and_an_idle_one_done_in_their_named_panes() {
        let mut registry = AgentRegistry::default();
        let inspected = panes(&[(3, "claude"), (4, "claude")]);
        assert!(registry.recover_claude_session(
            session("busy", 3, ClaudeSessionStatus::Busy),
            &inspected,
            at(50)
        ));
        assert!(registry.recover_claude_session(
            session("idle", 4, ClaudeSessionStatus::Idle),
            &inspected,
            at(50)
        ));

        let statuses = registry.statuses().into_vec();
        let recovered = |conversation: &str| {
            statuses
                .iter()
                .find(|status| status.thread == claude(conversation))
                .unwrap()
        };
        let busy = recovered("busy");
        assert_eq!(busy.activity, AgentActivity::Working);
        assert_eq!(busy.turn_started_at, Some(at(40)));
        assert_eq!(busy.session.as_ref(), "orchard");
        assert_eq!(
            busy.claude_home,
            ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok()
        );
        let idle = recovered("idle");
        assert_eq!(idle.activity, AgentActivity::Done(None));
        assert_eq!(idle.turn_started_at, None);
        assert_eq!(registry.take_dirty(&host()).len(), 2);

        // Reports after the status changed apply, and the agent's later exit to a shell shows.
        registry.apply(report(
            claude("busy"),
            3,
            41,
            AgentEvent::TurnStopped {
                background_subagents: None,
                message: None,
            },
        ));
        assert!(
            registry
                .statuses()
                .into_vec()
                .iter()
                .any(|status| { status.thread == claude("busy") && status.is_finished() })
        );
        assert!(registry.observe_panes(&panes(&[(3, "zsh"), (4, "claude")]), at(60)));
        assert!(!registry.contains(&claude("busy")));
    }

    #[test]
    fn a_status_changed_at_no_stated_or_a_future_time_counts_from_now() {
        let mut registry = AgentRegistry::default();
        let mut later = session("busy", 3, ClaudeSessionStatus::Busy);
        later.status_changed_at = Some(at(90));
        let mut unstated = session("idle", 4, ClaudeSessionStatus::Idle);
        unstated.status_changed_at = None;
        let inspected = panes(&[(3, "claude"), (4, "claude")]);
        registry.recover_claude_session(later, &inspected, at(50));
        registry.recover_claude_session(unstated, &inspected, at(50));
        let drained = registry.take_dirty(&host());
        assert!(drained.iter().all(|thread| thread.reported_at == at(50)));
    }

    #[test]
    fn a_session_stays_unregistered_outside_a_free_pane_running_a_command() {
        let inspected = panes(&[(3, "claude"), (4, "zsh"), (5, "claude")]);
        let refused = |registry: &mut AgentRegistry, session| {
            !registry.recover_claude_session(session, &inspected, at(50))
        };
        let mut registry = AgentRegistry::default();
        registry.apply(report(claude("reported"), 5, 1, started()));
        registry.apply(report(claude("ended"), 6, 1, started()));
        registry.apply(report(
            claude("ended"),
            6,
            2,
            AgentEvent::SessionEnded(crate::agents::AgentSessionEndReason::Other),
        ));
        assert!(refused(
            &mut registry,
            session("shell", 3, ClaudeSessionStatus::Other)
        ));
        assert!(refused(
            &mut registry,
            session("gone", 9, ClaudeSessionStatus::Busy)
        ));
        assert!(refused(
            &mut registry,
            session("prompt", 4, ClaudeSessionStatus::Busy)
        ));
        assert!(refused(
            &mut registry,
            session("held", 5, ClaudeSessionStatus::Busy)
        ));
        assert!(refused(
            &mut registry,
            session("reported", 3, ClaudeSessionStatus::Busy)
        ));
        assert!(refused(
            &mut registry,
            session("ended", 3, ClaudeSessionStatus::Idle)
        ));
        assert!(registry.contains(&claude("reported")));

        let mut full = AgentRegistry::default();
        for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
            full.apply(report(
                claude(&format!("agent-{pane}")),
                100 + pane,
                1,
                started(),
            ));
        }
        assert!(refused(
            &mut full,
            session("past-the-bound", 3, ClaudeSessionStatus::Busy)
        ));
    }

    #[test]
    fn a_thread_whose_process_is_gone_ends_without_its_subagents_unless_it_reported_since() {
        let mut registry = AgentRegistry::default();
        let helper = AgentSubagentId::try_new("helper".to_owned()).unwrap();
        registry.apply(report(claude("crashed"), 1, 1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            claude("crashed"),
            1,
            2,
            AgentEvent::SubagentStarted(AgentSubagent {
                id: helper,
                agent_type: None,
            }),
        ));
        registry.apply(report(claude("resumed"), 2, 1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            claude("resumed"),
            2,
            12,
            AgentEvent::PromptSubmitted,
        ));
        registry.apply(report(claude("running"), 3, 1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            claude("unreadable"),
            4,
            1,
            AgentEvent::PromptSubmitted,
        ));
        registry.apply(report(
            claude("unrecorded"),
            5,
            1,
            AgentEvent::PromptSubmitted,
        ));
        let codex = thread("codex", AgentHarness::Codex);
        registry.apply(report(codex.clone(), 6, 1, AgentEvent::PromptSubmitted));
        registry.take_dirty(&host());
        let processes = HashMap::from([
            (claude("crashed"), AgentProcessLiveness::Gone),
            (claude("resumed"), AgentProcessLiveness::Gone),
            (claude("running"), AgentProcessLiveness::Running),
            (claude("unreadable"), AgentProcessLiveness::Unknown),
            (codex.clone(), AgentProcessLiveness::Gone),
        ]);

        assert!(registry.end_gone_processes(&processes, at(10)));
        let mut live: Vec<_> = registry
            .live_threads()
            .map(|(thread, _)| thread.conversation.to_string())
            .collect();
        live.sort();
        assert_eq!(live, ["resumed", "running", "unreadable", "unrecorded"]);
        let mut drained = registry.take_dirty(&host());
        drained.sort_by(|left, right| left.key.cmp(&right.key));
        let ends: Vec<_> = drained
            .iter()
            .map(|thread| (&thread.key, thread.ended))
            .collect();
        let end = Some(AgentThreadEnd {
            at: at(10),
            reason: AgentThreadEndReason::ProcessGone,
        });
        assert_eq!(ends, [(&claude("crashed"), end), (&codex, end)]);
        assert_eq!(drained[0].subagents.live(), []);
        assert!(!registry.end_gone_processes(&processes, at(11)));
    }
}
