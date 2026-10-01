use std::{collections::HashMap, fmt, time::Duration};

use thiserror::Error;

use crate::SessionName;

pub const TERMINAL_ACTIVITY_SESSIONS_MAX: usize = 1024;
const TERMINAL_COMMAND_NAME_CHARS_MAX: usize = 64;
const TERMINAL_NOTIFICATION_TITLE_CHARS_MAX: usize = 64;
const TERMINAL_NOTIFICATION_BODY_CHARS_MAX: usize = 256;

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

/// Identifies a pane within one multiplexer server, such as tmux's `%12`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TerminalPaneId(u32);

impl TerminalPaneId {
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }
}

/// A foreground command name reduced to bounded, printable text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCommandName(String);

impl fmt::Display for TerminalCommandName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalForeground {
    /// The pane waits at its shell, or the multiplexer named no printable process.
    Shell,
    Command(TerminalCommandName),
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
            return Self::Shell;
        }
        printable_text(name, TERMINAL_COMMAND_NAME_CHARS_MAX)
            .map_or(Self::Shell, |name| Self::Command(TerminalCommandName(name)))
    }
}

/// The foreground of each pane in one session.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalPaneForegrounds(HashMap<TerminalPaneId, TerminalForeground>);

impl TerminalPaneForegrounds {
    pub fn iter(&self) -> impl Iterator<Item = (TerminalPaneId, &TerminalForeground)> {
        self.0
            .iter()
            .map(|(pane_id, foreground)| (*pane_id, foreground))
    }

    #[must_use]
    pub fn get(&self, pane_id: TerminalPaneId) -> Option<&TerminalForeground> {
        self.0.get(&pane_id)
    }
}

impl FromIterator<(TerminalPaneId, TerminalForeground)> for TerminalPaneForegrounds {
    fn from_iter<I: IntoIterator<Item = (TerminalPaneId, TerminalForeground)>>(panes: I) -> Self {
        Self(panes.into_iter().collect())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionForegrounds(HashMap<SessionName, TerminalPaneForegrounds>);

impl TerminalSessionForegrounds {
    /// Groups panes by session. A pane listed twice in one session, as a window linked twice
    /// is, keeps its last foreground.
    pub fn try_new(
        panes: impl IntoIterator<Item = (SessionName, TerminalPaneId, TerminalForeground)>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::<SessionName, TerminalPaneForegrounds>::new();
        for (name, pane_id, foreground) in panes {
            if name.as_ref().len() > 256 {
                return Err(TerminalSessionActivitiesError::SessionNameTooLong);
            }
            if sessions.len() == TERMINAL_ACTIVITY_SESSIONS_MAX && !sessions.contains_key(&name) {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            sessions
                .entry(name)
                .or_default()
                .0
                .insert(pane_id, foreground);
        }
        Ok(Self(sessions))
    }

    pub fn session_names(&self) -> impl Iterator<Item = &SessionName> {
        self.0.keys()
    }

    #[must_use]
    pub fn panes(&self, name: &SessionName) -> Option<&TerminalPaneForegrounds> {
        self.0.get(name)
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

/// A desktop notification a terminal program requested, reduced to bounded, printable text.
///
/// The body is never empty: a notification with only a title carries that text as its body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalNotification {
    title: Option<String>,
    body: String,
}

impl TerminalNotification {
    /// Returns `None` when neither the title nor the body has printable text.
    #[must_use]
    pub fn from_text(title: &str, body: &str) -> Option<Self> {
        let title = printable_text(title, TERMINAL_NOTIFICATION_TITLE_CHARS_MAX);
        match printable_text(body, TERMINAL_NOTIFICATION_BODY_CHARS_MAX) {
            Some(body) => Some(Self { title, body }),
            None => title.map(|title| Self {
                title: None,
                body: title,
            }),
        }
    }
}

impl fmt::Display for TerminalNotification {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.title {
            Some(title) => write!(formatter, "{title}: {}", self.body),
            None => formatter.write_str(&self.body),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalAttentionReason {
    Bell,
    Notification(TerminalNotification),
    CommandFinished {
        command: TerminalCommandName,
        duration: Duration,
    },
}

impl fmt::Display for TerminalAttentionReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bell => formatter.write_str("Bell"),
            Self::Notification(notification) => notification.fmt(formatter),
            Self::CommandFinished { command, duration } => {
                let seconds = duration.as_secs();
                let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
                write!(formatter, "{command} finished after ")?;
                if hours > 0 {
                    write!(formatter, "{hours}h {minutes}m")
                } else if minutes > 0 {
                    write!(formatter, "{minutes}m {}s", seconds % 60)
                } else {
                    write!(formatter, "{seconds}s")
                }
            }
        }
    }
}

/// Replaces control characters with spaces, collapses whitespace, and truncates the text to
/// `chars_max` characters, ending a truncated text with an ellipsis.
fn printable_text(raw: &str, chars_max: usize) -> Option<String> {
    let text = raw
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= chars_max {
        return Some(text);
    }
    let kept = text
        .chars()
        .take(chars_max.saturating_sub(1))
        .collect::<String>();
    Some(format!("{}\u{2026}", kept.trim_end()))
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
    fn foregrounds_group_panes_by_session_and_name_only_printable_commands() {
        let work = SessionName::try_new("work").unwrap();
        let other = SessionName::try_new("other").unwrap();
        let foregrounds = TerminalSessionForegrounds::try_new(
            [
                (work.clone(), 0, "-zsh"),
                (work.clone(), 1, "cargo"),
                (work.clone(), 2, ""),
                (work.clone(), 3, "\u{1b}]0;"),
                (other.clone(), 4, "bash"),
            ]
            .map(|(name, pane, process)| {
                (
                    name,
                    TerminalPaneId::new(pane),
                    TerminalForeground::from_process_name(process),
                )
            }),
        )
        .unwrap();
        let panes = foregrounds.panes(&work).unwrap();
        assert_eq!(
            panes.get(TerminalPaneId::new(0)),
            Some(&TerminalForeground::Shell)
        );
        assert!(matches!(
            panes.get(TerminalPaneId::new(1)),
            Some(TerminalForeground::Command(command)) if command.to_string() == "cargo"
        ));
        assert_eq!(
            panes.get(TerminalPaneId::new(2)),
            Some(&TerminalForeground::Shell)
        );
        assert!(matches!(
            panes.get(TerminalPaneId::new(3)),
            Some(TerminalForeground::Command(command)) if command.to_string() == "]0;"
        ));
        assert_eq!(foregrounds.panes(&other).unwrap().iter().count(), 1);
        assert!(
            foregrounds
                .panes(&SessionName::try_new("gone").unwrap())
                .is_none()
        );
        assert!(
            TerminalSessionForegrounds::try_new((0..=TERMINAL_ACTIVITY_SESSIONS_MAX).map(
                |index| {
                    (
                        SessionName::try_new(format!("work-{index}")).unwrap(),
                        TerminalPaneId::new(0),
                        TerminalForeground::Shell,
                    )
                }
            ))
            .is_err()
        );
    }

    #[test]
    fn notifications_keep_printable_bounded_text_and_need_some_text() {
        let notification =
            TerminalNotification::from_text(" Claude\tCode ", "needs\u{7}\n input ").unwrap();
        assert_eq!(notification.to_string(), "Claude Code: needs input");
        assert_eq!(
            TerminalNotification::from_text("Build done", "")
                .unwrap()
                .to_string(),
            "Build done"
        );
        assert!(TerminalNotification::from_text("\u{1b}", " \r\n").is_none());
        let long = TerminalNotification::from_text("", &"x".repeat(300))
            .unwrap()
            .to_string();
        assert_eq!(long.chars().count(), TERMINAL_NOTIFICATION_BODY_CHARS_MAX);
        assert!(long.ends_with("x\u{2026}"));
        assert_eq!(
            TerminalNotification::from_text("", &"word ".repeat(100))
                .unwrap()
                .to_string()
                .rsplit(' ')
                .next(),
            Some("word\u{2026}")
        );
    }

    #[test]
    fn attention_reasons_describe_themselves_for_notifications() {
        let command = TerminalCommandName("cargo".to_owned());
        let finished = |seconds| TerminalAttentionReason::CommandFinished {
            command: command.clone(),
            duration: Duration::from_secs(seconds),
        };
        assert_eq!(TerminalAttentionReason::Bell.to_string(), "Bell");
        assert_eq!(finished(45).to_string(), "cargo finished after 45s");
        assert_eq!(finished(252).to_string(), "cargo finished after 4m 12s");
        assert_eq!(finished(3790).to_string(), "cargo finished after 1h 3m");
        assert_eq!(
            TerminalAttentionReason::Notification(
                TerminalNotification::from_text("Build", "Tests passed").unwrap()
            )
            .to_string(),
            "Build: Tests passed"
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
