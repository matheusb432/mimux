//! Where files landing on a tab go, and whether its terminal can take their paths now.

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{HostSession, RemoteHost, terminal::shell_escaped_path};

use super::DROPPED_FILES_MAX;
use crate::window_shell::tabs::NativeTabId;

/// Whether a tab's terminal can take a paste now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalReadiness {
    Attached,
    /// Connecting or reconnecting, while its stream drops input.
    Reconnecting,
    Stopped,
}

/// Why a finished batch's stored paths reached no terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnpastedTab {
    Closed,
    Stopped,
    Reconnecting,
}

/// What keeps a tab's terminal, `None` once the tab closed, from taking a paste now.
#[must_use]
pub const fn paste_blocker(terminal: Option<TerminalReadiness>) -> Option<UnpastedTab> {
    match terminal {
        Some(TerminalReadiness::Attached) => None,
        Some(TerminalReadiness::Reconnecting) => Some(UnpastedTab::Reconnecting),
        Some(TerminalReadiness::Stopped) => Some(UnpastedTab::Stopped),
        None => Some(UnpastedTab::Closed),
    }
}

/// The session tab files land on, as the window shell knows it.
#[derive(Clone, Copy, Debug)]
pub struct DropTab<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub project: Option<&'a NativeTabProject>,
    pub terminal: TerminalReadiness,
}

/// What files landing on the shown tab do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropPlan {
    Upload(UploadTarget),
    /// The session runs on this machine outside every project, so it receives the files' own
    /// paths.
    PasteOriginal {
        tab: NativeTabId,
        session: HostSession,
    },
    Refuse(DropRefusal),
}

/// A session tab whose project takes uploads, on the session's machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadTarget {
    pub tab: NativeTabId,
    pub session: HostSession,
    pub project: NativeTabProject,
}

impl UploadTarget {
    /// The machine that stores the files; `None` is this one.
    #[must_use]
    pub const fn host(&self) -> Option<&RemoteHost> {
        self.session.host()
    }
}

/// Why the shown tab takes no files.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropRefusal {
    /// No session tab shows, such as while the Settings tab does.
    NoSession,
    /// A local shell tab shows, which runs outside the server.
    LocalShell,
    Stopped(HostSession),
    /// The session's paths would be pasted now, which its reconnecting terminal would drop.
    Reconnecting(HostSession),
    /// The session runs on another host outside every project.
    NoProject(HostSession),
    /// Another batch is still uploading.
    Uploading,
    TooManyFiles,
}

impl DropRefusal {
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::NoSession => "No session to drop on".to_owned(),
            Self::LocalShell => "Can’t upload to a local shell".to_owned(),
            Self::Stopped(session) => format!("{} is stopped", session.name()),
            Self::Reconnecting(session) => format!("{} is reconnecting", session.name()),
            Self::NoProject(session) => format!("Can’t upload to {}", session.name()),
            Self::Uploading => "Still uploading".to_owned(),
            Self::TooManyFiles => "Too many files".to_owned(),
        }
    }

    #[must_use]
    pub fn reason(&self) -> String {
        match self {
            Self::NoSession => "Show a session’s tab, then drop the files on it.".to_owned(),
            Self::LocalShell => "It runs on this computer, outside the Mimux server, which \
                                 uploads go through. Drop the files on a server session’s tab."
                .to_owned(),
            Self::Stopped(_) => "Reopen it, then drop the files again.".to_owned(),
            Self::Reconnecting(_) => "Its terminal would drop the paths meanwhile. Drop the files \
                                      again once it reconnects."
                .to_owned(),
            Self::NoProject(session) => format!(
                "{} runs on {} outside any project, so it has no upload folder. Drop on a \
                 project’s session, or on a session on this machine.",
                session.name(),
                session
                    .host()
                    .map_or_else(|| "this machine".to_owned(), ToString::to_string),
            ),
            Self::Uploading => {
                "Wait until the current upload finishes, then drop these files again.".to_owned()
            }
            Self::TooManyFiles => {
                format!("Drop at most {DROPPED_FILES_MAX} files at once.")
            }
        }
    }
}

/// Decides what files landing on `tab` do; `files` counts them once the toolkit read them.
#[must_use]
pub fn drop_plan(tab: Option<DropTab<'_>>, files: Option<usize>, uploading: bool) -> DropPlan {
    let Some(tab) = tab else {
        return DropPlan::Refuse(DropRefusal::NoSession);
    };
    if tab.terminal == TerminalReadiness::Stopped {
        return DropPlan::Refuse(DropRefusal::Stopped(tab.session.clone()));
    }
    if files.is_some_and(|files| files > DROPPED_FILES_MAX) {
        return DropPlan::Refuse(DropRefusal::TooManyFiles);
    }
    match (tab.project, tab.session.host()) {
        (Some(_), _) if uploading => DropPlan::Refuse(DropRefusal::Uploading),
        (Some(project), _) => DropPlan::Upload(UploadTarget {
            tab: tab.id,
            session: tab.session.clone(),
            project: project.clone(),
        }),
        // An upload's paths wait for its end, by which the terminal may have reconnected.
        (None, None) if tab.terminal == TerminalReadiness::Reconnecting => {
            DropPlan::Refuse(DropRefusal::Reconnecting(tab.session.clone()))
        }
        (None, None) => DropPlan::PasteOriginal {
            tab: tab.id,
            session: tab.session.clone(),
        },
        (None, Some(_)) => DropPlan::Refuse(DropRefusal::NoProject(tab.session.clone())),
    }
}

/// What a terminal receives for `paths`: each shell-escaped and separated by a space, without a
/// line break, so nothing runs until the user presses Enter.
pub fn pasted_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    paths
        .into_iter()
        .map(shell_escaped_path)
        .collect::<Vec<_>>()
        .join(" ")
}
