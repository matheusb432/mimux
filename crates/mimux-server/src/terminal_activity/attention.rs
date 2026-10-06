use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use mimux_models::terminal_activity::{
    TerminalAttentionReason, TerminalCommandName, TerminalForeground, TerminalPaneForegrounds,
    TerminalPaneId,
};

/// A command must run this long before its finish needs attention.
const COMMAND_DURATION_MIN: Duration = Duration::from_secs(30);

/// Follows each pane's foreground command across scans and reports long commands that finish.
#[derive(Debug)]
pub(super) struct LongCommandTracker {
    running: HashMap<TerminalPaneId, RunningCommand>,
}

#[derive(Debug)]
struct RunningCommand {
    command: TerminalCommandName,
    started_at: Instant,
}

impl LongCommandTracker {
    /// Commands already running are timed from `now`, since their start is unknown.
    pub(super) fn new(foregrounds: &TerminalPaneForegrounds, now: Instant) -> Self {
        let mut tracker = Self {
            running: HashMap::new(),
        };
        tracker.start_commands(foregrounds, now);
        tracker
    }

    /// A pane finishes its command when it returns to its shell or closes. The report names
    /// the command the pane ran last.
    pub(super) fn observe(
        &mut self,
        foregrounds: &TerminalPaneForegrounds,
        now: Instant,
    ) -> Vec<TerminalAttentionReason> {
        let mut finished = Vec::new();
        self.running
            .retain(|pane_id, running| match foregrounds.get(*pane_id) {
                Some(TerminalForeground::Command(command)) => {
                    running.command.clone_from(command);
                    true
                }
                Some(TerminalForeground::Shell) | None => {
                    let duration = now.saturating_duration_since(running.started_at);
                    if duration >= COMMAND_DURATION_MIN {
                        finished.push(TerminalAttentionReason::CommandFinished {
                            command: running.command.clone(),
                            duration,
                        });
                    }
                    false
                }
            });
        self.start_commands(foregrounds, now);
        finished
    }

    fn start_commands(&mut self, foregrounds: &TerminalPaneForegrounds, now: Instant) {
        for (pane_id, foreground) in foregrounds.iter() {
            if let TerminalForeground::Command(command) = foreground {
                self.running
                    .entry(pane_id)
                    .or_insert_with(|| RunningCommand {
                        command: command.clone(),
                        started_at: now,
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panes(foregrounds: &[(u32, &str)]) -> TerminalPaneForegrounds {
        foregrounds
            .iter()
            .map(|(pane, process)| {
                (
                    TerminalPaneId::new(*pane),
                    TerminalForeground::from_process_name(process),
                )
            })
            .collect()
    }

    fn finished(reasons: &[TerminalAttentionReason]) -> Vec<String> {
        reasons.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_commands_that_ran_long_enough_report_their_finish() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut tracker = LongCommandTracker::new(&panes(&[(0, "zsh"), (1, "zsh")]), start);
        assert_eq!(
            tracker.observe(&panes(&[(0, "git"), (1, "cargo")]), at(2)),
            Vec::<TerminalAttentionReason>::new()
        );
        assert_eq!(
            tracker.observe(&panes(&[(0, "zsh"), (1, "cargo")]), at(10)),
            Vec::<TerminalAttentionReason>::new()
        );
        assert_eq!(
            tracker.observe(&panes(&[(0, "zsh"), (1, "rustc")]), at(20)),
            Vec::<TerminalAttentionReason>::new()
        );
        assert_eq!(
            finished(&tracker.observe(&panes(&[(0, "zsh"), (1, "zsh")]), at(34))),
            ["rustc finished after 32s"]
        );
        assert_eq!(
            tracker.observe(&panes(&[(0, "zsh"), (1, "zsh")]), at(80)),
            Vec::<TerminalAttentionReason>::new()
        );
    }

    #[test]
    fn a_closed_pane_finishes_and_commands_running_at_start_are_timed_from_start() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut tracker = LongCommandTracker::new(&panes(&[(0, "ssh"), (1, "claude")]), start);
        assert_eq!(
            tracker.observe(&panes(&[(0, "ssh")]), at(29)),
            Vec::<TerminalAttentionReason>::new()
        );
        assert_eq!(
            finished(&tracker.observe(&panes(&[]), at(95))),
            ["ssh finished after 1m 35s"]
        );
    }
}
