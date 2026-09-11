use std::collections::HashMap;

use thiserror::Error;

use crate::SessionName;

pub const TERMINAL_ACTIVITY_SESSIONS_MAX: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalAttentionVersion {
    generation: u64,
    revision: u64,
}

impl TerminalAttentionVersion {
    #[must_use]
    pub const fn new(generation: u64, revision: u64) -> Self {
        Self {
            generation,
            revision,
        }
    }

    #[must_use]
    pub const fn generation(self) -> u64 {
        self.generation
    }

    #[must_use]
    pub const fn revision(self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn next(self) -> Option<Self> {
        self.revision
            .checked_add(1)
            .map(|revision| Self { revision, ..self })
    }

    #[must_use]
    pub const fn follows(self, previous: Self) -> bool {
        self.generation == previous.generation && self.revision > previous.revision
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalForeground {
    Shell,
    Command,
}

const SHELL_PROCESS_NAMES: [&str; 14] = [
    "sh", "ash", "dash", "bash", "zsh", "fish", "ksh", "mksh", "oksh", "csh", "tcsh", "nu",
    "elvish", "xonsh",
];

impl TerminalForeground {
    #[must_use]
    pub fn from_process_name(name: &str) -> Self {
        let name = name.strip_prefix('-').unwrap_or(name);
        if SHELL_PROCESS_NAMES.contains(&name) {
            Self::Shell
        } else {
            Self::Command
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionForegrounds(HashMap<SessionName, usize>);

impl TerminalSessionForegrounds {
    pub fn try_new(
        panes: impl IntoIterator<Item = (SessionName, TerminalForeground)>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::new();
        for (name, foreground) in panes {
            if name.as_ref().len() > 256 {
                return Err(TerminalSessionActivitiesError::SessionNameTooLong);
            }
            if sessions.len() == TERMINAL_ACTIVITY_SESSIONS_MAX && !sessions.contains_key(&name) {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            let busy_panes = sessions.entry(name).or_insert(0);
            if foreground == TerminalForeground::Command {
                *busy_panes += 1;
            }
        }
        Ok(Self(sessions))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&SessionName, usize)> {
        self.0.iter().map(|(name, busy_panes)| (name, *busy_panes))
    }

    #[must_use]
    pub fn busy_panes(&self, name: &SessionName) -> Option<usize> {
        self.0.get(name).copied()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionActivities(HashMap<SessionName, Option<TerminalAttentionVersion>>);

impl TerminalSessionActivities {
    pub fn try_new(
        entries: impl IntoIterator<Item = (SessionName, Option<TerminalAttentionVersion>)>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::new();
        for (name, activity) in entries {
            if name.as_ref().len() > 256 {
                return Err(TerminalSessionActivitiesError::SessionNameTooLong);
            }
            if sessions.len() == TERMINAL_ACTIVITY_SESSIONS_MAX {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            if sessions.insert(name, activity).is_some() {
                return Err(TerminalSessionActivitiesError::DuplicateSession);
            }
        }
        Ok(Self(sessions))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&SessionName, Option<TerminalAttentionVersion>)> {
        self.0.iter().map(|(name, activity)| (name, *activity))
    }

    #[must_use]
    pub fn same_sessions(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.keys().all(|name| other.0.contains_key(name))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalAttentionReason {
    CommandFinished,
    Bell,
    OutputSettled,
}

impl TerminalAttentionReason {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CommandFinished => "Command finished",
            Self::Bell => "Bell",
            Self::OutputSettled => "Output settled",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalActivitySubscriptions {
    names: Vec<SessionName>,
    viewed: Option<SessionName>,
}

impl TerminalActivitySubscriptions {
    pub fn try_new(
        names: Vec<SessionName>,
        viewed: Option<SessionName>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        if names.len() > crate::PROFILE_TERMINAL_TABS_MAX {
            return Err(TerminalSessionActivitiesError::TooManySessions);
        }
        TerminalSessionActivities::try_new(names.iter().cloned().map(|name| (name, None)))?;
        if viewed
            .as_ref()
            .is_some_and(|viewed| !names.contains(viewed))
        {
            return Err(TerminalSessionActivitiesError::ViewedNotSubscribed);
        }
        Ok(Self { names, viewed })
    }

    #[must_use]
    pub fn names(&self) -> &[SessionName] {
        &self.names
    }

    #[must_use]
    pub const fn viewed(&self) -> Option<&SessionName> {
        self.viewed.as_ref()
    }
}

#[derive(Debug, Error)]
pub enum TerminalSessionActivitiesError {
    #[error("terminal activity session name exceeds 256 bytes")]
    SessionNameTooLong,
    #[error("too many terminal sessions in activity snapshot")]
    TooManySessions,
    #[error("duplicate terminal session in activity snapshot")]
    DuplicateSession,
    #[error("viewed terminal session is not among the subscribed sessions")]
    ViewedNotSubscribed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActivitySnapshot {
    Unsupported,
    Unavailable,
    Known(TerminalSessionActivities),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foregrounds_count_busy_panes_per_session_and_recognize_login_shells() {
        let work = SessionName::try_new("work").unwrap();
        let other = SessionName::try_new("other").unwrap();
        let foregrounds = TerminalSessionForegrounds::try_new(
            [
                (work.clone(), "-zsh"),
                (work.clone(), "cargo"),
                (work.clone(), "claude"),
                (other.clone(), "bash"),
            ]
            .map(|(name, process)| (name, TerminalForeground::from_process_name(process))),
        )
        .unwrap();
        assert_eq!(foregrounds.busy_panes(&work), Some(2));
        assert_eq!(foregrounds.busy_panes(&other), Some(0));
        assert_eq!(
            foregrounds.busy_panes(&SessionName::try_new("gone").unwrap()),
            None
        );
        assert!(
            TerminalSessionForegrounds::try_new((0..=TERMINAL_ACTIVITY_SESSIONS_MAX).map(
                |index| {
                    (
                        SessionName::try_new(format!("work-{index}")).unwrap(),
                        TerminalForeground::Shell,
                    )
                }
            ))
            .is_err()
        );
    }

    #[test]
    fn duplicate_and_oversized_snapshots_are_rejected() {
        let name = SessionName::try_new("work").unwrap();
        assert!(
            TerminalSessionActivities::try_new([
                (name.clone(), None),
                (name, Some(TerminalAttentionVersion::new(1, 0))),
            ])
            .is_err()
        );
        assert!(
            TerminalSessionActivities::try_new(
                (0..=TERMINAL_ACTIVITY_SESSIONS_MAX).map(|index| {
                    (SessionName::try_new(format!("work-{index}")).unwrap(), None)
                })
            )
            .is_err()
        );
    }
}
