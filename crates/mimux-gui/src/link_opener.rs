//! Opens links Ctrl+clicked on herdr-core tabs through `harbor desktop open-link`, as the tmux
//! configuration's `C-MouseUp1Pane` binding does for tmux tabs: relative paths resolve against
//! the folder of the terminal the tab shows, its session's or, while Alt+w shows it, its scratch
//! companion's, as the server lists its panes.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_client::{MimuxClient, request};
use mimux_models::{SessionName, files::AbsolutePath, terminal::scratch_companion_name};
use mimux_wire::{pb, terminal::AttachedTerminal};

use crate::tab_terminal::LinkClick;

const OPEN_LINK_PROGRAM: &str = "harbor";
/// Bounds how long the opener runs before it is stopped; it hands the link to the desktop and
/// exits.
const OPEN_LINK_DURATION_MAX: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct LinkOpener {
    client: MimuxClient,
    program: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenLinkError {
    #[error("starting {program:?} failed: {source}")]
    Spawn {
        program: PathBuf,
        source: std::io::Error,
    },
    #[error("waiting for the opener failed: {0}")]
    Wait(std::io::Error),
    #[error("the opener ran longer than {OPEN_LINK_DURATION_MAX:?} and was stopped")]
    TimedOut,
    #[error("the opener failed: {0}")]
    Failed(ExitStatus),
}

impl LinkOpener {
    /// Asks `client`'s server for terminal folders and runs `harbor` from `PATH`.
    #[must_use]
    pub fn new(client: MimuxClient) -> Self {
        Self {
            client,
            program: PathBuf::from(OPEN_LINK_PROGRAM),
        }
    }

    /// Opens `click`, made in a tab showing `attached` of `session` on this machine, and logs a
    /// failure; without the terminal's folder, relative paths resolve against this process's.
    pub async fn open(&self, session: &SessionName, attached: AttachedTerminal, click: LinkClick) {
        let folder = match shown_session(session, attached) {
            Some(shown) => self.folder(&shown).await,
            None => None,
        };
        let arguments = open_link_arguments(&click, folder.as_ref());
        if let Err(error) = run_open_link(&self.program, &arguments, OPEN_LINK_DURATION_MAX).await {
            tracing::warn!(%error, %session, "opening a Ctrl+clicked link failed");
        }
    }

    async fn folder(&self, shown: &SessionName) -> Option<AbsolutePath> {
        let listed = self
            .client
            .terminal_sessions()
            .list_terminal_panes(request(pb::ListTerminalPanesRequest { host: None }))
            .await;
        match listed {
            Ok(listed) => active_pane_folder(listed.into_inner().sessions, shown),
            Err(status) => {
                tracing::warn!(
                    error = %status.message(),
                    session = %shown,
                    "listing panes for a Ctrl+clicked link's folder failed"
                );
                None
            }
        }
    }
}

/// The session whose terminal a tab of `session` shows: its own, or its scratch companion.
fn shown_session(session: &SessionName, attached: AttachedTerminal) -> Option<SessionName> {
    match attached {
        AttachedTerminal::Session => Some(session.clone()),
        AttachedTerminal::Scratch => scratch_companion_name(session),
    }
}

/// The folder of the pane `shown` shows, when the multiplexer names an absolute one.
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

/// `harbor`'s arguments, each option and its value in one argument so a value starting with a
/// dash stays a value.
fn open_link_arguments(click: &LinkClick, folder: Option<&AbsolutePath>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec!["desktop".into(), "open-link".into()];
    if let Some(hyperlink) = &click.hyperlink {
        arguments.push(format!("--hyperlink={hyperlink}").into());
    }
    arguments.push(format!("--line={}", click.line).into());
    arguments.push(format!("--column={}", click.column).into());
    if let Some(folder) = folder {
        let mut directory = OsString::from("--directory=");
        directory.push(folder.as_path());
        arguments.push(directory);
    }
    arguments
}

/// Runs `program` in its own process group, so the window's signals do not reach it, and waits
/// for it up to `duration_max`, stopping it after that.
async fn run_open_link(
    program: &Path,
    arguments: &[OsString],
    duration_max: Duration,
) -> Result<(), OpenLinkError> {
    let mut child = tokio::process::Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|source| OpenLinkError::Spawn {
            program: program.to_owned(),
            source,
        })?;
    let Ok(waited) = tokio::time::timeout(duration_max, child.wait()).await else {
        // Killing also reaps it.
        let _ = child.kill().await;
        return Err(OpenLinkError::TimedOut);
    };
    let status = waited.map_err(OpenLinkError::Wait)?;
    if !status.success() {
        return Err(OpenLinkError::Failed(status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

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
    fn a_tab_showing_its_scratch_resolves_against_the_scratch() {
        let work = session("work");
        assert_eq!(
            shown_session(&work, AttachedTerminal::Session),
            Some(work.clone())
        );
        assert_eq!(
            shown_session(&work, AttachedTerminal::Scratch),
            Some(session("scratch-work"))
        );
        assert_eq!(
            shown_session(&session("scratch-work"), AttachedTerminal::Scratch),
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

    #[test]
    fn arguments_carry_the_link_the_line_the_column_and_the_folder() {
        let click = LinkClick {
            hyperlink: Some("https://example.com/a b".to_owned()),
            line: "--not an option src/lib.rs".to_owned(),
            column: 17,
        };
        let folder = AbsolutePath::try_new(PathBuf::from("/w/src")).unwrap();
        assert_eq!(
            open_link_arguments(&click, Some(&folder)),
            [
                "desktop",
                "open-link",
                "--hyperlink=https://example.com/a b",
                "--line=--not an option src/lib.rs",
                "--column=17",
                "--directory=/w/src",
            ]
        );
        let plain = LinkClick {
            hyperlink: None,
            ..click
        };
        assert_eq!(
            open_link_arguments(&plain, None),
            [
                "desktop",
                "open-link",
                "--line=--not an option src/lib.rs",
                "--column=17",
            ]
        );
    }

    /// A stand-in for `harbor` that records its arguments, one per line, then runs `rest`.
    fn stand_in(directory: &Path, rest: &str) -> PathBuf {
        let program = directory.join("harbor");
        let recorded = directory.join("arguments");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n{rest}\n",
                recorded.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    #[tokio::test]
    async fn the_opener_runs_with_the_arguments_and_reports_how_it_ended() {
        let directory = tempfile::tempdir().unwrap();
        let arguments = [OsString::from("desktop"), OsString::from("--line=a b")];

        let succeeds = stand_in(directory.path(), "exit 0");
        run_open_link(&succeeds, &arguments, Duration::from_secs(10))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(directory.path().join("arguments")).unwrap(),
            "desktop\n--line=a b\n"
        );

        let fails = stand_in(directory.path(), "exit 3");
        let failed = run_open_link(&fails, &arguments, Duration::from_secs(10)).await;
        assert!(
            matches!(failed, Err(OpenLinkError::Failed(status)) if status.code() == Some(3)),
            "{failed:?}"
        );

        let hangs = stand_in(directory.path(), "exec sleep 30");
        let started = std::time::Instant::now();
        let hung = run_open_link(&hangs, &arguments, Duration::from_millis(200)).await;
        assert!(matches!(hung, Err(OpenLinkError::TimedOut)), "{hung:?}");
        assert!(started.elapsed() < Duration::from_secs(10));

        let missing = run_open_link(
            &directory.path().join("missing"),
            &arguments,
            Duration::from_secs(10),
        )
        .await;
        assert!(
            matches!(missing, Err(OpenLinkError::Spawn { .. })),
            "{missing:?}"
        );
    }
}
