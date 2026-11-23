//! The folder of the pane a tab shows, as the server lists the panes of the tab's machine: the
//! active pane of the tab's session or, while Alt+w shows it, of its scratch companion.

use std::path::PathBuf;

use mimux_client::{MimuxClient, RpcError, host_request};
use mimux_models::{HostSession, SessionName, files::AbsolutePath};
use mimux_wire::{pb, terminal::AttachedTerminal};

/// A tab's session and which of its terminals the tab shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShownTerminal {
    pub session: HostSession,
    pub attached: AttachedTerminal,
}

impl ShownTerminal {
    /// The session whose terminal the tab shows: its own, or one of its companions.
    #[must_use]
    pub fn shown_session(&self) -> Option<HostSession> {
        match self.attached {
            AttachedTerminal::Session => Some(self.session.clone()),
            AttachedTerminal::Companion(companion) => self.session.companion(companion),
        }
    }
}

/// The folder of the pane `shown` shows on its machine, asked of `client`'s server within its
/// host request bound; `None` when the multiplexer names no absolute folder for it.
pub async fn shown_pane_folder(
    client: &MimuxClient,
    shown: &ShownTerminal,
) -> Result<Option<AbsolutePath>, RpcError> {
    let Some(session) = shown.shown_session() else {
        return Ok(None);
    };
    let listed = client
        .terminal_sessions()
        .list_terminal_panes(host_request(pb::ListTerminalPanesRequest {
            host: session.host().map(ToString::to_string),
        }))
        .await
        .map_err(RpcError::from)?
        .into_inner();
    Ok(active_pane_folder(listed.sessions, session.name()))
}

/// The folder of the active pane of `shown`, when the multiplexer names an absolute one.
fn active_pane_folder(
    sessions: Vec<pb::TerminalSessionPanes>,
    shown: &SessionName,
) -> Option<AbsolutePath> {
    let panes = sessions
        .into_iter()
        .find(|session| session.session_name == shown.as_ref())?
        .panes;
    let directory = panes
        .into_iter()
        .find(|pane| pane.active)?
        .current_directory?;
    AbsolutePath::try_new(PathBuf::from(directory)).ok()
}

#[cfg(test)]
mod tests {
    use mimux_models::RemoteHost;

    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn panes(name: &str, directories: &[(bool, Option<&str>)]) -> pb::TerminalSessionPanes {
        pb::TerminalSessionPanes {
            session_name: name.to_owned(),
            panes: directories
                .iter()
                .map(|(active, directory)| pb::TerminalPane {
                    active: *active,
                    current_directory: directory.map(str::to_owned),
                    ..pb::TerminalPane::default()
                })
                .collect(),
            ..pb::TerminalSessionPanes::default()
        }
    }

    #[test]
    fn a_tab_showing_its_scratch_shows_the_scratch_companion_on_its_machine() {
        let shown =
            |session: HostSession, attached| ShownTerminal { session, attached }.shown_session();
        let work = HostSession::local(session("work"));
        assert_eq!(
            shown(work.clone(), AttachedTerminal::Session),
            Some(work.clone())
        );
        assert_eq!(
            shown(work, AttachedTerminal::SCRATCH),
            Some(HostSession::local(session("scratch-work")))
        );
        let laptop = RemoteHost::try_new("laptop".to_owned()).unwrap();
        assert_eq!(
            shown(
                HostSession::remote(laptop.clone(), session("work")),
                AttachedTerminal::SCRATCH
            ),
            Some(HostSession::remote(laptop, session("scratch-work")))
        );
        assert_eq!(
            shown(
                HostSession::local(session("scratch-work")),
                AttachedTerminal::SCRATCH
            ),
            None
        );
    }

    #[test]
    fn the_folder_is_the_shown_sessions_active_pane() {
        let listed = || {
            vec![
                panes(
                    "work",
                    &[(false, Some("/elsewhere")), (true, Some("/w/src"))],
                ),
                panes("scratch-work", &[(true, Some("/w/scratch"))]),
                panes("relative", &[(true, Some("w"))]),
                panes("unnamed", &[(true, None)]),
            ]
        };
        let folder =
            |name| active_pane_folder(listed(), &session(name)).map(AbsolutePath::into_inner);
        assert_eq!(folder("work"), Some(PathBuf::from("/w/src")));
        assert_eq!(folder("scratch-work"), Some(PathBuf::from("/w/scratch")));
        assert_eq!(folder("relative"), None);
        assert_eq!(folder("unnamed"), None);
        assert_eq!(folder("gone"), None);
    }
}
