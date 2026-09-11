use mimux_models::terminal_activity::TerminalAttentionReason;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AttentionInput {
    Output,
    Bell,
    BusyPanes(usize),
    Quiet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AttentionEffect {
    Notify(TerminalAttentionReason),
    ArmSettle,
    Idle,
}

#[derive(Debug)]
pub(super) struct AttentionTracker {
    busy_panes: usize,
    settle_pending: bool,
}

impl AttentionTracker {
    pub(super) const fn new(busy_panes: usize) -> Self {
        Self {
            busy_panes,
            settle_pending: false,
        }
    }

    pub(super) fn observe(&mut self, input: AttentionInput) -> AttentionEffect {
        match input {
            AttentionInput::Output => {
                self.settle_pending = true;
                AttentionEffect::ArmSettle
            }
            AttentionInput::Bell => self.notify(TerminalAttentionReason::Bell),
            AttentionInput::BusyPanes(busy_panes) => {
                let finished = busy_panes < self.busy_panes;
                self.busy_panes = busy_panes;
                if finished {
                    self.notify(TerminalAttentionReason::CommandFinished)
                } else {
                    AttentionEffect::Idle
                }
            }
            AttentionInput::Quiet => {
                if self.settle_pending {
                    self.notify(TerminalAttentionReason::OutputSettled)
                } else {
                    AttentionEffect::Idle
                }
            }
        }
    }

    fn notify(&mut self, reason: TerminalAttentionReason) -> AttentionEffect {
        self.settle_pending = false;
        AttentionEffect::Notify(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_only_settles_and_a_finish_or_bell_cancels_the_pending_settle() {
        let mut tracker = AttentionTracker::new(1);
        assert_eq!(
            tracker.observe(AttentionInput::Quiet),
            AttentionEffect::Idle
        );
        assert_eq!(
            tracker.observe(AttentionInput::Output),
            AttentionEffect::ArmSettle
        );
        assert_eq!(
            tracker.observe(AttentionInput::Output),
            AttentionEffect::ArmSettle
        );
        assert_eq!(
            tracker.observe(AttentionInput::Quiet),
            AttentionEffect::Notify(TerminalAttentionReason::OutputSettled)
        );
        assert_eq!(
            tracker.observe(AttentionInput::Quiet),
            AttentionEffect::Idle
        );

        assert_eq!(
            tracker.observe(AttentionInput::Output),
            AttentionEffect::ArmSettle
        );
        assert_eq!(
            tracker.observe(AttentionInput::BusyPanes(0)),
            AttentionEffect::Notify(TerminalAttentionReason::CommandFinished)
        );
        assert_eq!(
            tracker.observe(AttentionInput::Quiet),
            AttentionEffect::Idle
        );

        assert_eq!(
            tracker.observe(AttentionInput::Output),
            AttentionEffect::ArmSettle
        );
        assert_eq!(
            tracker.observe(AttentionInput::Bell),
            AttentionEffect::Notify(TerminalAttentionReason::Bell)
        );
        assert_eq!(
            tracker.observe(AttentionInput::Quiet),
            AttentionEffect::Idle
        );
    }

    #[test]
    fn only_a_drop_in_busy_panes_counts_as_finished() {
        let mut tracker = AttentionTracker::new(0);
        assert_eq!(
            tracker.observe(AttentionInput::BusyPanes(2)),
            AttentionEffect::Idle
        );
        assert_eq!(
            tracker.observe(AttentionInput::BusyPanes(2)),
            AttentionEffect::Idle
        );
        assert_eq!(
            tracker.observe(AttentionInput::BusyPanes(1)),
            AttentionEffect::Notify(TerminalAttentionReason::CommandFinished)
        );
        assert_eq!(
            tracker.observe(AttentionInput::BusyPanes(1)),
            AttentionEffect::Idle
        );
    }
}
