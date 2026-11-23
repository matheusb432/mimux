//! Terminals that belong to a session and show in its place on the session's own tab: its
//! scratch, which Alt+w toggles, and the terminal UIs of pwf and gtl. Each session `<name>` may
//! have one of each, named `scratch-<name>`, `pwf-<name>`, and `gtl-<name>`; they stand on no
//! tab or session list of their own.

use std::fmt;

use super::SessionName;
use crate::terminal_activity::TerminalTool;

/// One of the terminals a session may keep beside its own.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SessionCompanion {
    Scratch,
    Tool(TerminalTool),
}

impl SessionCompanion {
    pub const ALL: [Self; 3] = [
        Self::Scratch,
        Self::Tool(TerminalTool::Pwf),
        Self::Tool(TerminalTool::Gtl),
    ];

    /// The word the companion's name starts with, which clients also show as its mark.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scratch => "scratch",
            Self::Tool(tool) => tool.as_str(),
        }
    }

    const fn prefix(self) -> &'static str {
        match self {
            Self::Scratch => "scratch-",
            Self::Tool(TerminalTool::Pwf) => "pwf-",
            Self::Tool(TerminalTool::Gtl) => "gtl-",
        }
    }

    /// The companion's name for `session`, or none when `session` is in the companion namespace
    /// itself.
    #[must_use]
    pub fn name_for(self, session: &SessionName) -> Option<SessionName> {
        if is_companion(session) {
            return None;
        }
        Some(SessionName::from_companion_prefix(self.prefix(), session))
    }

    /// Which companion `name` is, and of which session, or none when `name` is no session's
    /// companion.
    #[must_use]
    pub fn parse(name: &SessionName) -> Option<(Self, SessionName)> {
        Self::ALL.into_iter().find_map(|companion| {
            let base = name.as_ref().strip_prefix(companion.prefix())?;
            let base = SessionName::try_new(base.to_owned()).ok()?;
            (!is_companion(&base)).then_some((companion, base))
        })
    }
}

impl fmt::Display for SessionCompanion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Whether `session` lies in the companions' namespace: a companion's word alone, or a name that
/// starts with a companion's prefix. Such sessions belong to the session they accompany rather
/// than standing on their own.
#[must_use]
pub fn is_companion(session: &SessionName) -> bool {
    SessionCompanion::ALL.into_iter().any(|companion| {
        session.as_ref() == companion.as_str() || session.as_ref().starts_with(companion.prefix())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn a_sessions_companion_is_its_name_after_the_companions_prefix() {
        for (companion, name) in [
            (SessionCompanion::Scratch, "scratch-mimux-2"),
            (SessionCompanion::Tool(TerminalTool::Pwf), "pwf-mimux-2"),
            (SessionCompanion::Tool(TerminalTool::Gtl), "gtl-mimux-2"),
        ] {
            assert_eq!(companion.name_for(&session("mimux-2")), Some(session(name)));
        }
        for companion_name in ["scratch", "scratch-mimux", "pwf-mimux", "gtl", "gtl-work"] {
            for companion in SessionCompanion::ALL {
                assert_eq!(
                    companion.name_for(&session(companion_name)),
                    None,
                    "{companion} of {companion_name}"
                );
            }
        }
    }

    #[test]
    fn a_companion_belongs_to_the_session_after_its_prefix() {
        for session_name in ["mimux-2", "work"] {
            for companion in SessionCompanion::ALL {
                let name = companion.name_for(&session(session_name)).unwrap();
                assert_eq!(
                    SessionCompanion::parse(&name),
                    Some((companion, session(session_name)))
                );
            }
        }
        for name in [
            "scratch",
            "scratch-",
            "scratch-scratch-work",
            "pwf-gtl-work",
            "work",
            "my-scratch-work",
            "work-pwf",
        ] {
            assert_eq!(SessionCompanion::parse(&session(name)), None, "{name}");
        }
    }
}
