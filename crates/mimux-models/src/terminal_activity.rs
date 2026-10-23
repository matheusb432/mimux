pub mod notices;

use std::{
    borrow::Borrow,
    collections::{HashMap, HashSet},
    fmt,
    time::Duration,
};

use thiserror::Error;

use crate::SessionName;

pub const TERMINAL_ACTIVITY_SESSIONS_MAX: usize = 1024;
const TERMINAL_COMMAND_NAME_CHARS_MAX: usize = 64;
const TERMINAL_TITLE_CHARS_MAX: usize = 128;
const TERMINAL_NOTIFICATION_TITLE_CHARS_MAX: usize = 64;
const TERMINAL_NOTIFICATION_BODY_CHARS_MAX: usize = 256;
const TEXT_TRUNCATION_SUFFIX: char = '\u{2026}';

/// A multiplexer identity that fits the terminal activity protocol.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TerminalActivitySessionName(SessionName);

impl TerminalActivitySessionName {
    pub fn try_new(value: String) -> Result<Self, TerminalActivitySessionNameError> {
        Self::try_from(SessionName::try_new(value)?)
    }

    #[must_use]
    pub const fn as_session_name(&self) -> &SessionName {
        &self.0
    }

    #[must_use]
    pub fn into_session_name(self) -> SessionName {
        self.0
    }
}

impl TryFrom<SessionName> for TerminalActivitySessionName {
    type Error = TerminalActivitySessionNameError;

    fn try_from(value: SessionName) -> Result<Self, Self::Error> {
        if value.as_ref().len() > 256 {
            return Err(TerminalActivitySessionNameError::TooLong);
        }
        Ok(Self(value))
    }
}

impl Borrow<SessionName> for TerminalActivitySessionName {
    fn borrow(&self) -> &SessionName {
        &self.0
    }
}

impl AsRef<str> for TerminalActivitySessionName {
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl fmt::Display for TerminalActivitySessionName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Error)]
pub enum TerminalActivitySessionNameError {
    #[error(transparent)]
    Invalid(#[from] crate::SessionNameError),
    #[error("terminal activity session name exceeds 256 bytes")]
    TooLong,
}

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

/// A title a terminal program set, reduced to bounded, printable text.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TerminalTitle(String);

impl TerminalTitle {
    /// Accepts only text that [`Self::from_text`] would keep unchanged.
    pub fn try_new(value: String) -> Result<Self, TerminalTitleError> {
        let mut space_previous = false;
        if value.is_empty()
            || value.starts_with(' ')
            || value.ends_with(' ')
            || value.chars().enumerate().any(|(index, character)| {
                let invalid = index >= TERMINAL_TITLE_CHARS_MAX
                    || character.is_control()
                    || (character.is_whitespace() && (character != ' ' || space_previous));
                space_previous = character == ' ';
                invalid
            })
        {
            return Err(TerminalTitleError);
        }
        Ok(Self(value))
    }

    /// Returns `None` when the text has nothing printable.
    #[must_use]
    pub fn from_text(raw: &str) -> Option<Self> {
        printable_text(raw, TERMINAL_TITLE_CHARS_MAX).map(Self)
    }
}

impl AsRef<str> for TerminalTitle {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TerminalTitle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("terminal title is empty, unprintable, or too long")]
pub struct TerminalTitleError;

/// One pane found by a multiplexer scan. Only the pane a session displays carries its title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPaneScan {
    pub session_name: TerminalActivitySessionName,
    pub pane_id: TerminalPaneId,
    pub foreground: TerminalForeground,
    pub session_title: Option<TerminalTitle>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct TerminalSessionPanes {
    foregrounds: TerminalPaneForegrounds,
    title: Option<TerminalTitle>,
}

/// The panes of every session a multiplexer scan found, with each session's title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionScan(HashMap<TerminalActivitySessionName, TerminalSessionPanes>);

impl TerminalSessionScan {
    /// Groups panes by session. A pane listed twice in one session, as a window linked twice
    /// is, keeps its last foreground, and the last titled pane names its session.
    pub fn try_new(
        panes: impl IntoIterator<Item = TerminalPaneScan>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::<TerminalActivitySessionName, TerminalSessionPanes>::new();
        for pane in panes {
            if sessions.len() == TERMINAL_ACTIVITY_SESSIONS_MAX
                && !sessions.contains_key(&pane.session_name)
            {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            let session = sessions.entry(pane.session_name).or_default();
            session.foregrounds.0.insert(pane.pane_id, pane.foreground);
            if pane.session_title.is_some() {
                session.title = pane.session_title;
            }
        }
        Ok(Self(sessions))
    }

    pub fn session_names(&self) -> impl Iterator<Item = &TerminalActivitySessionName> {
        self.0.keys()
    }

    #[must_use]
    pub fn foregrounds(&self, name: &SessionName) -> Option<&TerminalPaneForegrounds> {
        self.0.get(name).map(|session| &session.foregrounds)
    }

    #[must_use]
    pub fn title(&self, name: &SessionName) -> Option<&TerminalTitle> {
        self.0.get(name).and_then(|session| session.title.as_ref())
    }
}

/// What clients learn about one session: its attention version once observed, and its title.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalSessionActivity {
    pub attention: Option<TerminalAttentionVersion>,
    pub title: Option<TerminalTitle>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionActivities(HashMap<TerminalActivitySessionName, TerminalSessionActivity>);

impl TerminalSessionActivities {
    pub fn try_new(
        entries: impl IntoIterator<Item = (TerminalActivitySessionName, TerminalSessionActivity)>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::new();
        for (name, activity) in entries {
            if sessions.len() == TERMINAL_ACTIVITY_SESSIONS_MAX {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            if sessions.insert(name, activity).is_some() {
                return Err(TerminalSessionActivitiesError::DuplicateSession);
            }
        }
        Ok(Self(sessions))
    }

    pub fn iter(
        &self,
    ) -> impl Iterator<Item = (&TerminalActivitySessionName, &TerminalSessionActivity)> {
        self.0.iter()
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
    let mut text = String::new();
    let mut characters_count = 0;
    let mut space_pending = false;
    for character in raw.chars() {
        if character.is_whitespace() || character.is_control() {
            space_pending = !text.is_empty();
            continue;
        }
        if text.is_empty() {
            let bytes_initial = chars_max.saturating_add(TEXT_TRUNCATION_SUFFIX.len_utf8() - 1);
            text.reserve(raw.len().min(bytes_initial));
        }
        for character in space_pending
            .then_some(' ')
            .into_iter()
            .chain(Some(character))
        {
            if characters_count == chars_max {
                text.pop();
                text.truncate(text.trim_end().len());
                text.push(TEXT_TRUNCATION_SUFFIX);
                return Some(text);
            }
            text.push(character);
            characters_count += 1;
        }
        space_pending = false;
    }
    (!text.is_empty()).then_some(text)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalActivitySubscriptions {
    names: Vec<TerminalActivitySessionName>,
    viewed: Option<TerminalActivitySessionName>,
}

impl TerminalActivitySubscriptions {
    pub fn try_new(
        names: Vec<TerminalActivitySessionName>,
        viewed: Option<TerminalActivitySessionName>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        if names.len() > crate::PROFILE_TERMINAL_TABS_MAX {
            return Err(TerminalSessionActivitiesError::TooManySessions);
        }
        let mut unique = HashSet::with_capacity(names.len());
        if names.iter().any(|name| !unique.insert(name)) {
            return Err(TerminalSessionActivitiesError::DuplicateSession);
        }
        if viewed
            .as_ref()
            .is_some_and(|viewed| !names.contains(viewed))
        {
            return Err(TerminalSessionActivitiesError::ViewedNotSubscribed);
        }
        Ok(Self { names, viewed })
    }

    #[must_use]
    pub fn names(&self) -> &[TerminalActivitySessionName] {
        &self.names
    }

    #[must_use]
    pub const fn viewed(&self) -> Option<&TerminalActivitySessionName> {
        self.viewed.as_ref()
    }
}

#[derive(Debug, Error)]
pub enum TerminalSessionActivitiesError {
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

    fn pane(
        name: &TerminalActivitySessionName,
        pane_id: u32,
        process: &str,
        session_title: Option<&str>,
    ) -> TerminalPaneScan {
        TerminalPaneScan {
            session_name: name.clone(),
            pane_id: TerminalPaneId::new(pane_id),
            foreground: TerminalForeground::from_process_name(process),
            session_title: session_title.and_then(TerminalTitle::from_text),
        }
    }

    #[test]
    fn scans_group_panes_by_session_and_name_only_printable_commands() {
        let work = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
        let other = TerminalActivitySessionName::try_new("other".to_owned()).unwrap();
        let scan = TerminalSessionScan::try_new([
            pane(&work, 0, "-zsh", None),
            pane(&work, 1, "cargo", None),
            pane(&work, 2, "", None),
            pane(&work, 3, "\u{1b}]0;", None),
            pane(&other, 4, "bash", None),
        ])
        .unwrap();
        let panes = scan.foregrounds(work.as_session_name()).unwrap();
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
        assert_eq!(
            scan.foregrounds(other.as_session_name())
                .unwrap()
                .iter()
                .count(),
            1
        );
        assert!(
            scan.foregrounds(&SessionName::try_new("gone".to_owned()).unwrap())
                .is_none()
        );
        assert!(
            TerminalSessionScan::try_new((0..=TERMINAL_ACTIVITY_SESSIONS_MAX).map(|index| pane(
                &TerminalActivitySessionName::try_new(format!("work-{index}")).unwrap(),
                0,
                "zsh",
                None
            )))
            .is_err()
        );
    }

    #[test]
    fn a_session_takes_the_title_of_its_titled_pane() {
        let work = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
        let other = TerminalActivitySessionName::try_new("other".to_owned()).unwrap();
        let scan = TerminalSessionScan::try_new([
            pane(&work, 0, "zsh", None),
            pane(&work, 1, "claude", Some("Fix bug")),
            pane(&work, 2, "zsh", None),
            pane(&other, 3, "zsh", None),
        ])
        .unwrap();
        assert_eq!(
            scan.title(work.as_session_name()).map(AsRef::as_ref),
            Some("Fix bug")
        );
        assert_eq!(scan.title(other.as_session_name()), None);
    }

    #[test]
    fn titles_keep_bounded_printable_text_and_accept_only_that_form() {
        assert_eq!(
            TerminalTitle::from_text(" \u{2733}\tFix\u{7}  bug ")
                .unwrap()
                .as_ref(),
            "\u{2733} Fix bug"
        );
        assert_eq!(TerminalTitle::from_text("\u{1b} \r\n"), None);
        let long = TerminalTitle::from_text(&"x".repeat(300)).unwrap();
        assert_eq!(long.as_ref().chars().count(), TERMINAL_TITLE_CHARS_MAX);
        assert_eq!(TerminalTitle::try_new(long.to_string()), Ok(long));
        for invalid in [
            "",
            " Fix bug",
            "Fix bug ",
            "Fix  bug",
            "Fix\tbug",
            "Fix\u{2003}bug",
            "Fix\u{7}bug",
            &"x".repeat(129),
        ] {
            assert_eq!(
                TerminalTitle::try_new(invalid.to_owned()),
                Err(TerminalTitleError)
            );
        }
    }

    #[test]
    fn text_truncation_preserves_unicode_and_trims_only_truncated_separators() {
        for (raw, maximum, expected) in [
            ("αβγδ", 4, "αβγδ"),
            ("αβγδε", 4, "αβγ\u{2026}"),
            ("αβγδ \t\r\n", 4, "αβγδ"),
            ("αβγδ β", 4, "αβγ\u{2026}"),
            ("alpha beta", 6, "alpha\u{2026}"),
            ("alpha beta", 7, "alpha\u{2026}"),
            ("alpha\u{7}\u{2003}βeta", 8, "alpha β\u{2026}"),
        ] {
            assert_eq!(printable_text(raw, maximum).as_deref(), Some(expected));
        }
        assert_eq!(printable_text("\t\u{7}\u{2003}\n", 128), None);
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
        let name = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
        assert!(
            TerminalSessionActivities::try_new([
                (name.clone(), TerminalSessionActivity::default()),
                (
                    name,
                    TerminalSessionActivity {
                        attention: Some(TerminalAttentionVersion::new(1, 0)),
                        title: None,
                    }
                ),
            ])
            .is_err()
        );
        assert!(
            TerminalSessionActivities::try_new((0..=TERMINAL_ACTIVITY_SESSIONS_MAX).map(|index| {
                (
                    TerminalActivitySessionName::try_new(format!("work-{index}")).unwrap(),
                    TerminalSessionActivity::default(),
                )
            }))
            .is_err()
        );
    }
}
