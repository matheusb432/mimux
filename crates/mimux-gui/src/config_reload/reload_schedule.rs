//! When the configuration loads and whether a load applies, apart from the toolkit: one load runs
//! at a time, causes that arrive meanwhile load once after it as the strongest of them, and a load
//! for changed files applies only when it read something the last applied load did not.

/// Why the configuration loads again; a request outranks a change.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum ReloadCause {
    FilesChanged,
    /// A binding or the desktop asked, so the configuration applies even when nothing changed.
    Requested,
}

/// The decision's state, where `Inputs` is what a load read, which it only compares.
pub(super) struct ReloadSchedule<Inputs> {
    load: LoadState,
    /// What the last load that applied read.
    applied: Inputs,
}

enum LoadState {
    Idle,
    /// A load runs; `then` is the cause of the load to start once it finishes.
    Running {
        then: Option<ReloadCause>,
    },
}

impl<Inputs: Eq> ReloadSchedule<Inputs> {
    /// Follows a window that applied a load that read `applied`.
    pub(super) const fn after_load(applied: Inputs) -> Self {
        Self {
            load: LoadState::Idle,
            applied,
        }
    }

    /// Whether a load for `cause` starts now; while one runs, `cause` waits for it.
    pub(super) fn ask(&mut self, cause: ReloadCause) -> bool {
        match &mut self.load {
            LoadState::Idle => {
                self.load = LoadState::Running { then: None };
                true
            }
            LoadState::Running { then } => {
                *then = (*then).max(Some(cause));
                false
            }
        }
    }

    /// Ends the running load, whether or not it loaded, and returns the cause of the load to
    /// start next, which the caller asks for once it has handled this one.
    pub(super) fn finish(&mut self) -> Option<ReloadCause> {
        match std::mem::replace(&mut self.load, LoadState::Idle) {
            LoadState::Running { then } => then,
            LoadState::Idle => None,
        }
    }

    /// Whether a load for `cause` that read `inputs` applies, which makes them the last applied.
    pub(super) fn applies(&mut self, cause: ReloadCause, inputs: Inputs) -> bool {
        if cause == ReloadCause::FilesChanged && self.applied == inputs {
            return false;
        }
        self.applied = inputs;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_load_runs_at_a_time_and_causes_meanwhile_load_once_after_it_as_the_strongest() {
        let mut schedule = ReloadSchedule::after_load(0_u64);
        assert!(schedule.ask(ReloadCause::FilesChanged));
        assert!(!schedule.ask(ReloadCause::FilesChanged));
        assert!(!schedule.ask(ReloadCause::Requested));
        assert!(!schedule.ask(ReloadCause::FilesChanged));
        assert_eq!(schedule.finish(), Some(ReloadCause::Requested));

        assert!(schedule.ask(ReloadCause::Requested));
        assert!(!schedule.ask(ReloadCause::FilesChanged));
        assert_eq!(schedule.finish(), Some(ReloadCause::FilesChanged));

        assert!(schedule.ask(ReloadCause::FilesChanged));
        assert_eq!(schedule.finish(), None);
        assert_eq!(schedule.finish(), None);
        assert!(schedule.ask(ReloadCause::FilesChanged));
    }

    #[test]
    fn changed_files_apply_only_what_differs_from_the_last_applied_load_and_requests_always_apply()
    {
        let mut schedule = ReloadSchedule::after_load(1);
        assert!(
            !schedule.applies(ReloadCause::FilesChanged, 1),
            "a change that left the window's first load's files as they were applied"
        );
        assert!(schedule.applies(ReloadCause::Requested, 1));
        assert!(schedule.applies(ReloadCause::FilesChanged, 2));
        assert!(!schedule.applies(ReloadCause::FilesChanged, 2));
        assert!(schedule.applies(ReloadCause::FilesChanged, 1));
    }
}
