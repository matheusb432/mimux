//! Opens links Ctrl+clicked on herdr-core tabs and tabs on other hosts through
//! `harbor desktop open-link` on this machine, as the tmux configuration's `C-MouseUp1Pane` binding
//! does for tmux tabs. On this machine's tabs relative paths resolve against the folder of the
//! terminal the tab shows, its session's or, while Alt+w shows it, its scratch companion's, as the
//! server lists its panes; on another host's tabs only web links open, since paths name that
//! host's files.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_client::MimuxClient;
use mimux_models::{HostSession, files::AbsolutePath};
use mimux_wire::terminal::AttachedTerminal;

use crate::{
    pane_folder::{ShownTerminal, shown_pane_folder},
    tab_terminal::LinkClick,
};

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

    /// Opens `click`, made in a tab showing `attached` of `session`, and logs a failure; without
    /// the terminal's folder, relative paths resolve against this process's.
    pub async fn open(&self, session: &HostSession, attached: AttachedTerminal, click: LinkClick) {
        let clicked = if session.host().is_some() {
            ClickedTerminal::OtherHost
        } else {
            let shown = ShownTerminal {
                session: session.clone(),
                attached,
            };
            ClickedTerminal::ThisMachine {
                folder: self.folder(&shown).await,
            }
        };
        let arguments = open_link_arguments(&click, &clicked);
        if let Err(error) = run_open_link(&self.program, &arguments, OPEN_LINK_DURATION_MAX).await {
            tracing::warn!(%error, session = %session.key(), "opening a Ctrl+clicked link failed");
        }
    }

    async fn folder(&self, shown: &ShownTerminal) -> Option<AbsolutePath> {
        shown_pane_folder(&self.client, shown)
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    session = %shown.session.key(),
                    "listing panes for a Ctrl+clicked link's folder failed"
                );
            })
            .ok()
            .flatten()
    }
}

/// The terminal a link was Ctrl+clicked in, which decides what the opener may open.
enum ClickedTerminal {
    /// One of this machine's, whose folder, when the server names it, resolves relative paths.
    ThisMachine { folder: Option<AbsolutePath> },
    /// One on another host, whose paths and file links name that host's files, so only web links
    /// open.
    OtherHost,
}

/// `harbor`'s arguments, each option and its value in one argument so a value starting with a
/// dash stays a value.
fn open_link_arguments(click: &LinkClick, clicked: &ClickedTerminal) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec!["desktop".into(), "open-link".into()];
    if let Some(hyperlink) = &click.hyperlink {
        arguments.push(format!("--hyperlink={hyperlink}").into());
    }
    arguments.push(format!("--line={}", click.line).into());
    arguments.push(format!("--column={}", click.column).into());
    match clicked {
        ClickedTerminal::ThisMachine {
            folder: Some(folder),
        } => {
            let mut directory = OsString::from("--directory=");
            directory.push(folder.as_path());
            arguments.push(directory);
        }
        ClickedTerminal::ThisMachine { folder: None } => {}
        ClickedTerminal::OtherHost => arguments.push("--web-only".into()),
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

    #[test]
    fn arguments_carry_the_link_the_line_the_column_and_where_the_terminal_runs() {
        let click = LinkClick {
            hyperlink: Some("https://example.com/a b".to_owned()),
            line: "--not an option src/lib.rs".to_owned(),
            column: 17,
        };
        let folder = AbsolutePath::try_new(PathBuf::from("/w/src")).unwrap();
        assert_eq!(
            open_link_arguments(
                &click,
                &ClickedTerminal::ThisMachine {
                    folder: Some(folder)
                }
            ),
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
            open_link_arguments(&plain, &ClickedTerminal::ThisMachine { folder: None }),
            [
                "desktop",
                "open-link",
                "--line=--not an option src/lib.rs",
                "--column=17",
            ]
        );
        assert_eq!(
            open_link_arguments(&plain, &ClickedTerminal::OtherHost),
            [
                "desktop",
                "open-link",
                "--line=--not an option src/lib.rs",
                "--column=17",
                "--web-only",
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
