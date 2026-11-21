mod changes;
mod herdr_core_address;
pub mod notices;
pub mod program_status;

use std::{
    borrow::Borrow,
    collections::{HashMap, HashSet},
    fmt,
    time::Duration,
};

pub use changes::TerminalSessionActivitiesChanges;
use thiserror::Error;

use crate::{GatewayMachine, HostSession, RemoteHost, SessionName, text::printable_text};

/// Bounds this machine's sessions in one scan or snapshot.
pub const TERMINAL_ACTIVITY_SESSIONS_MAX: usize = 1024;
/// Bounds the sessions on other hosts in one snapshot, which reports only subscribed ones.
pub const TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX: usize = 128;
const TERMINAL_ACTIVITY_SESSION_NAME_BYTES_MAX: usize = 256;
const TERMINAL_COMMAND_NAME_CHARS_MAX: usize = 64;
const TERMINAL_TITLE_CHARS_MAX: usize = 128;
const TERMINAL_NOTIFICATION_TITLE_CHARS_MAX: usize = 64;
const TERMINAL_NOTIFICATION_BODY_CHARS_MAX: usize = 256;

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
        check_activity_name(&value)?;
        Ok(Self(value))
    }
}

fn check_activity_name(name: &SessionName) -> Result<(), TerminalActivitySessionNameError> {
    if name.as_ref().len() > TERMINAL_ACTIVITY_SESSION_NAME_BYTES_MAX {
        return Err(TerminalActivitySessionNameError::TooLong);
    }
    Ok(())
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

/// A session whose name fits the terminal activity protocol, on this machine or on the
/// configured host that runs it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TerminalActivitySession(HostSession);

impl TerminalActivitySession {
    #[must_use]
    pub fn local(name: TerminalActivitySessionName) -> Self {
        Self(HostSession::local(name.into_session_name()))
    }

    #[must_use]
    pub fn remote(host: RemoteHost, name: TerminalActivitySessionName) -> Self {
        Self(HostSession::remote(host, name.into_session_name()))
    }

    #[must_use]
    pub const fn as_host_session(&self) -> &HostSession {
        &self.0
    }

    /// The session as its own host names it: on that machine.
    #[must_use]
    pub fn on_its_host(&self) -> Self {
        Self(HostSession::local(self.name().clone()))
    }

    #[must_use]
    pub const fn host(&self) -> Option<&RemoteHost> {
        self.0.host()
    }

    /// The session `gateway` named, with `gateway`'s name where it named no host.
    #[must_use]
    pub fn named_from(&self, gateway: &GatewayMachine) -> Self {
        Self(gateway.absolute_session(self.0.clone()))
    }

    /// The session as a request to `gateway` names it.
    #[must_use]
    pub fn relative_to(&self, gateway: &GatewayMachine) -> Self {
        Self(gateway.relative_session(&self.0))
    }

    #[must_use]
    pub const fn name(&self) -> &SessionName {
        self.0.name()
    }
}

impl TryFrom<HostSession> for TerminalActivitySession {
    type Error = TerminalActivitySessionNameError;

    fn try_from(value: HostSession) -> Result<Self, Self::Error> {
        check_activity_name(value.name())?;
        Ok(Self(value))
    }
}

impl Borrow<HostSession> for TerminalActivitySession {
    fn borrow(&self) -> &HostSession {
        &self.0
    }
}

/// Labels a remote session with its host, as [`HostSession`] does.
impl fmt::Display for TerminalActivitySession {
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

/// Identifies a pane within one multiplexer server, such as tmux's `%12`, or a herdr-core core's
/// terminal by the number its address writes, such as 7 for `t7`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TerminalPaneId(u32);

impl TerminalPaneId {
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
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

/// Shells that read command lines with POSIX `sh` quoting and `VAR=value` words.
const POSIX_SHELL_PROGRAMS: [&str; 8] = ["sh", "ash", "dash", "bash", "zsh", "ksh", "mksh", "oksh"];
const OTHER_SHELL_PROGRAMS: [&str; 6] = ["fish", "csh", "tcsh", "nu", "elvish", "xonsh"];

/// Whether `name`, a process name as the multiplexer reports it, names a known shell; a login
/// shell's leading `-` is ignored.
#[must_use]
pub fn is_known_shell_process(name: &str) -> bool {
    is_known_shell_program(name.trim_prefix('-'))
}

/// Whether `program`, a program name without a login shell's leading `-`, is a known shell.
#[must_use]
pub fn is_known_shell_program(program: &str) -> bool {
    is_posix_shell_program(program) || OTHER_SHELL_PROGRAMS.contains(&program)
}

/// Whether `program`, a program name without a login shell's leading `-`, is a shell of the
/// POSIX family, which reads command lines written for `sh`.
#[must_use]
pub fn is_posix_shell_program(program: &str) -> bool {
    POSIX_SHELL_PROGRAMS.contains(&program)
}

impl TerminalForeground {
    #[must_use]
    pub fn from_process_name(name: &str) -> Self {
        if is_known_shell_process(name) {
            return Self::Shell;
        }
        let name = name.trim_prefix('-');
        printable_text(name, TERMINAL_COMMAND_NAME_CHARS_MAX)
            .map_or(Self::Shell, |name| Self::Command(TerminalCommandName(name)))
    }
}

/// A terminal program that mimux opens in its own tab per project and gives its own controls.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TerminalTool {
    Pwf,
    Gtl,
}

impl TerminalTool {
    pub const ALL: [Self; 2] = [Self::Pwf, Self::Gtl];

    /// The tool whose short name is `name`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.as_str() == name)
    }

    /// The tool `name`, a process name as the multiplexer reports it, runs; `git-tools` and its
    /// `gtl` alias both run gtl.
    #[must_use]
    pub fn from_process_name(name: &str) -> Option<Self> {
        match name {
            "pwf" => Some(Self::Pwf),
            "git-tools" | "gtl" => Some(Self::Gtl),
            _ => None,
        }
    }

    /// The tool's short name, which its tab's session name ends with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pwf => "pwf",
            Self::Gtl => "gtl",
        }
    }
}

impl fmt::Display for TerminalTool {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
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

/// One pane found by a multiplexer scan. Only the pane a session displays carries its title and
/// the tool in its foreground.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPaneScan {
    pub session_name: TerminalActivitySessionName,
    pub pane_id: TerminalPaneId,
    pub foreground: TerminalForeground,
    pub session_title: Option<TerminalTitle>,
    pub session_tool: Option<TerminalTool>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct TerminalSessionPanes {
    foregrounds: TerminalPaneForegrounds,
    title: Option<TerminalTitle>,
    tool: Option<TerminalTool>,
}

/// The panes of every session a multiplexer scan found, with each session's title.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalSessionScan(HashMap<TerminalActivitySessionName, TerminalSessionPanes>);

impl TerminalSessionScan {
    /// Groups panes by session. A pane listed twice in one session, as a window linked twice
    /// is, keeps its last foreground, the last titled pane names its session, and the last pane
    /// with a tool in front gives its session that tool.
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
            if pane.session_tool.is_some() {
                session.tool = pane.session_tool;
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

    #[must_use]
    pub fn tool(&self, name: &SessionName) -> Option<TerminalTool> {
        self.0.get(name).and_then(|session| session.tool)
    }
}

/// What clients learn about one session: its attention version once observed, its title, and
/// the tool its displayed pane runs in front.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalSessionActivity {
    pub attention: Option<TerminalAttentionVersion>,
    pub title: Option<TerminalTitle>,
    pub tool: Option<TerminalTool>,
}

/// What clients learn about this machine's sessions and the subscribed sessions on other hosts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalSessionActivities(HashMap<TerminalActivitySession, TerminalSessionActivity>);

impl TerminalSessionActivities {
    /// Holds at most [`TERMINAL_ACTIVITY_SESSIONS_MAX`] sessions on this machine and
    /// [`TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX`] on other hosts.
    pub fn try_new(
        entries: impl IntoIterator<Item = (TerminalActivitySession, TerminalSessionActivity)>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = HashMap::new();
        let (mut local_count, mut remote_count) = (0_usize, 0_usize);
        for (session, activity) in entries {
            let (count, count_max) = match session.host() {
                None => (&mut local_count, TERMINAL_ACTIVITY_SESSIONS_MAX),
                Some(_) => (&mut remote_count, TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX),
            };
            if *count == count_max {
                return Err(TerminalSessionActivitiesError::TooManySessions);
            }
            *count += 1;
            if sessions.insert(session, activity).is_some() {
                return Err(TerminalSessionActivitiesError::DuplicateSession);
            }
        }
        Ok(Self(sessions))
    }

    pub fn iter(
        &self,
    ) -> impl Iterator<Item = (&TerminalActivitySession, &TerminalSessionActivity)> {
        self.0.iter()
    }

    #[must_use]
    pub fn get(&self, session: &TerminalActivitySession) -> Option<&TerminalSessionActivity> {
        self.0.get(session)
    }

    /// The sessions `keep` accepts.
    #[must_use]
    pub fn filtered(&self, keep: impl Fn(&TerminalActivitySession) -> bool) -> Self {
        Self(
            self.0
                .iter()
                .filter(|(session, _)| keep(session))
                .map(|(session, activity)| (session.clone(), activity.clone()))
                .collect(),
        )
    }

    /// The activities `gateway` reported, keyed by sessions named absolutely.
    #[must_use]
    pub fn named_from(&self, gateway: &GatewayMachine) -> Self {
        self.rekeyed(|session| session.named_from(gateway))
    }

    /// The activities keyed as `gateway` names their sessions, which its later changes follow.
    #[must_use]
    pub fn relative_to(&self, gateway: &GatewayMachine) -> Self {
        self.rekeyed(|session| session.relative_to(gateway))
    }

    fn rekeyed(&self, key: impl Fn(&TerminalActivitySession) -> TerminalActivitySession) -> Self {
        Self(
            self.0
                .iter()
                .map(|(session, activity)| (key(session), activity.clone()))
                .collect(),
        )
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

/// The sessions, on this machine or other hosts, that one client follows, and the one it shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalActivitySubscriptions {
    sessions: Vec<TerminalActivitySession>,
    viewed: Option<TerminalActivitySession>,
}

impl TerminalActivitySubscriptions {
    pub fn try_new(
        sessions: Vec<TerminalActivitySession>,
        viewed: Option<TerminalActivitySession>,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        if sessions.len() > crate::PROFILE_TERMINAL_TABS_MAX {
            return Err(TerminalSessionActivitiesError::TooManySessions);
        }
        let mut unique = HashSet::with_capacity(sessions.len());
        if sessions.iter().any(|session| !unique.insert(session)) {
            return Err(TerminalSessionActivitiesError::DuplicateSession);
        }
        if viewed
            .as_ref()
            .is_some_and(|viewed| !sessions.contains(viewed))
        {
            return Err(TerminalSessionActivitiesError::ViewedNotSubscribed);
        }
        Ok(Self { sessions, viewed })
    }

    /// Takes `sessions` in order, skipping repeats and names the protocol cannot carry, up to the
    /// subscription limit; a `viewed` session outside them views none.
    #[must_use]
    pub fn from_sessions<'a>(
        sessions: impl IntoIterator<Item = &'a HostSession>,
        viewed: Option<&HostSession>,
    ) -> Self {
        let mut subscribed = Vec::new();
        for session in sessions {
            if subscribed.len() == crate::PROFILE_TERMINAL_TABS_MAX {
                break;
            }
            let Ok(session) = TerminalActivitySession::try_from(session.clone()) else {
                continue;
            };
            if !subscribed.contains(&session) {
                subscribed.push(session);
            }
        }
        let viewed = viewed.and_then(|viewed| {
            subscribed
                .iter()
                .find(|session| session.as_host_session() == viewed)
                .cloned()
        });
        Self {
            sessions: subscribed,
            viewed,
        }
    }

    #[must_use]
    pub fn sessions(&self) -> &[TerminalActivitySession] {
        &self.sessions
    }

    /// The subscriptions as a request to `gateway` names their sessions.
    #[must_use]
    pub fn relative_to(&self, gateway: &GatewayMachine) -> Self {
        Self {
            sessions: self
                .sessions
                .iter()
                .map(|session| session.relative_to(gateway))
                .collect(),
            viewed: self
                .viewed
                .as_ref()
                .map(|session| session.relative_to(gateway)),
        }
    }

    #[must_use]
    pub const fn viewed(&self) -> Option<&TerminalActivitySession> {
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

impl TerminalActivitySnapshot {
    /// The snapshot `gateway` reported, its sessions named absolutely.
    #[must_use]
    pub fn named_from(&self, gateway: &GatewayMachine) -> Self {
        match self {
            Self::Known(activities) => Self::Known(activities.named_from(gateway)),
            Self::Unsupported | Self::Unavailable => self.clone(),
        }
    }

    /// The snapshot as `gateway` names its sessions, which its later changes follow.
    #[must_use]
    pub fn relative_to(&self, gateway: &GatewayMachine) -> Self {
        match self {
            Self::Known(activities) => Self::Known(activities.relative_to(gateway)),
            Self::Unsupported | Self::Unavailable => self.clone(),
        }
    }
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
            session_tool: None,
        }
    }

    #[test]
    fn tools_are_named_by_their_process_and_alias_only() {
        assert_eq!(
            TerminalTool::from_process_name("pwf"),
            Some(TerminalTool::Pwf)
        );
        assert_eq!(
            TerminalTool::from_process_name("git-tools"),
            Some(TerminalTool::Gtl)
        );
        assert_eq!(
            TerminalTool::from_process_name("gtl"),
            Some(TerminalTool::Gtl)
        );
        for other in ["", "zsh", "-pwf", "pwf-tui", "git", "nvim"] {
            assert_eq!(TerminalTool::from_process_name(other), None, "{other}");
        }
    }

    #[test]
    fn a_session_takes_the_tool_of_its_displayed_pane() {
        let work = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
        let other = TerminalActivitySessionName::try_new("other".to_owned()).unwrap();
        let scan = TerminalSessionScan::try_new([
            pane(&work, 0, "zsh", None),
            TerminalPaneScan {
                session_tool: Some(TerminalTool::Gtl),
                ..pane(&work, 1, "git-tools", Some("gtl"))
            },
            pane(&other, 2, "pwf", Some("pwf")),
        ])
        .unwrap();
        assert_eq!(scan.tool(work.as_session_name()), Some(TerminalTool::Gtl));
        assert_eq!(scan.tool(other.as_session_name()), None);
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
        let session = local("work");
        assert!(
            TerminalSessionActivities::try_new([
                (session.clone(), TerminalSessionActivity::default()),
                (
                    session,
                    TerminalSessionActivity {
                        attention: Some(TerminalAttentionVersion::new(1, 0)),
                        title: None,
                        tool: None,
                    }
                ),
            ])
            .is_err()
        );
        let sessions = |local_count: usize, remote_count: usize| {
            TerminalSessionActivities::try_new(
                (0..local_count)
                    .map(|index| local(&format!("work-{index}")))
                    .chain(
                        (0..remote_count).map(|index| remote("notebook", &format!("work-{index}"))),
                    )
                    .map(|session| (session, TerminalSessionActivity::default())),
            )
        };
        let (local_max, remote_max) = (
            TERMINAL_ACTIVITY_SESSIONS_MAX,
            TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX,
        );
        assert!(sessions(local_max, remote_max).is_ok());
        assert!(sessions(local_max + 1, 0).is_err());
        assert!(sessions(0, remote_max + 1).is_err());
    }

    fn local(name: &str) -> TerminalActivitySession {
        TerminalActivitySession::local(
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn remote(host: &str, name: &str) -> TerminalActivitySession {
        TerminalActivitySession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    #[test]
    fn a_session_on_another_host_is_distinct_from_this_machines_namesake() {
        let (here, there) = (local("work"), remote("notebook", "work"));
        assert_ne!(here, there);
        assert_eq!(there.to_string(), "notebook: work");
        assert_eq!(
            TerminalActivitySession::try_from(there.as_host_session().clone()).unwrap(),
            there
        );
        let long =
            SessionName::try_new("x".repeat(TERMINAL_ACTIVITY_SESSION_NAME_BYTES_MAX + 1)).unwrap();
        assert!(TerminalActivitySession::try_from(HostSession::local(long)).is_err());
        assert!(
            TerminalActivitySubscriptions::try_new(vec![here.clone(), there.clone()], Some(there))
                .is_ok()
        );
        assert!(TerminalActivitySubscriptions::try_new(vec![here.clone(), here], None).is_err());
    }

    #[test]
    fn subscriptions_from_tabs_skip_repeats_and_unfit_names_and_view_only_their_own() {
        let host_session = |session: &TerminalActivitySession| session.as_host_session().clone();
        let (work, there) = (
            host_session(&local("work")),
            host_session(&remote("notebook", "work")),
        );
        let long = HostSession::local(
            SessionName::try_new("x".repeat(TERMINAL_ACTIVITY_SESSION_NAME_BYTES_MAX + 1)).unwrap(),
        );
        let subscriptions = TerminalActivitySubscriptions::from_sessions(
            [&work, &long, &there, &work],
            Some(&there),
        );
        assert_eq!(
            subscriptions.sessions(),
            [local("work"), remote("notebook", "work")]
        );
        assert_eq!(subscriptions.viewed(), Some(&remote("notebook", "work")));
        let other = host_session(&remote("studio", "work"));
        assert_eq!(
            TerminalActivitySubscriptions::from_sessions([&work], Some(&other)).viewed(),
            None
        );
        let many: Vec<_> = (0..=crate::PROFILE_TERMINAL_TABS_MAX)
            .map(|index| host_session(&local(&format!("work-{index}"))))
            .collect();
        assert_eq!(
            TerminalActivitySubscriptions::from_sessions(&many, None)
                .sessions()
                .len(),
            crate::PROFILE_TERMINAL_TABS_MAX
        );
    }
}
