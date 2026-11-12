//! The tmux server's process, each pane's process, and the clients attached, which resource
//! monitors attribute `/proc` usage by.

use std::time::Duration;

use mimux_models::{
    SessionName,
    resource_monitors::{
        ProcessId,
        reading::{TmuxClientReading, TmuxPaneReading, TmuxReading},
    },
};
use thiserror::Error;

use super::{Tmux, activity::run_inspection};
use crate::multiplexer::driver::MultiplexerDriver as _;

const LAYOUT_TIMEOUT: Duration = Duration::from_secs(1);
const LAYOUT_LINES_MAX: usize = 16_384;
const PANE_FORMAT: &str = "pane\t#{pid}\t#{pane_pid}\t#{session_name}";
const CLIENT_FORMAT: &str = "client\t#{client_pid}\t#{client_control_mode}\t#{client_session}";
/// Lists every pane, then every client, in one client run that never starts a server; `-u`
/// keeps the format's tabs, which tmux prints as `_` under the C locale otherwise.
const LAYOUT_ARGUMENTS: [&str; 10] = [
    "-N",
    "-u",
    "list-panes",
    "-a",
    "-F",
    PANE_FORMAT,
    ";",
    "list-clients",
    "-F",
    CLIENT_FORMAT,
];

#[derive(Debug, Error)]
pub enum TmuxResourceLayoutError {
    #[error("listing tmux panes and clients failed")]
    Command(#[source] anyhow::Error),
    #[error("tmux listed panes and clients in an unexpected form")]
    InvalidOutput,
}

impl Tmux {
    /// The server's process, its panes' processes, and its clients; `None` without a server.
    pub async fn read_resource_layout(
        &self,
    ) -> Result<Option<TmuxReading>, TmuxResourceLayoutError> {
        // Dropping the caller's nested `TMUX` keeps this on the socket the no-server rule probes.
        let mut command = tokio::process::Command::from(self.command(None));
        command.args(LAYOUT_ARGUMENTS).env("LC_ALL", "C");
        let output = run_inspection(command, LAYOUT_TIMEOUT, |status, _| {
            self.exit_means_no_server(status)
        })
        .await
        .map_err(|error| TmuxResourceLayoutError::Command(error.into()))?;
        if output.status.success() {
            parse_layout(&output.stdout)
        } else if output.failure_expected {
            Ok(None)
        } else {
            Err(TmuxResourceLayoutError::Command(anyhow::anyhow!(
                "tmux exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )))
        }
    }
}

/// Reads [`PANE_FORMAT`] and [`CLIENT_FORMAT`] lines, skipping sessions whose names mimux does
/// not address.
fn parse_layout(output: &[u8]) -> Result<Option<TmuxReading>, TmuxResourceLayoutError> {
    let output = std::str::from_utf8(output).map_err(|_| TmuxResourceLayoutError::InvalidOutput)?;
    let mut server_pid = None;
    let mut panes = Vec::new();
    let mut clients = Vec::new();
    for (index, line) in output.lines().enumerate() {
        if index == LAYOUT_LINES_MAX {
            return Err(TmuxResourceLayoutError::InvalidOutput);
        }
        let mut fields = line.splitn(4, '\t');
        let (Some(kind), Some(first), Some(second), Some(rest)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(TmuxResourceLayoutError::InvalidOutput);
        };
        match kind {
            "pane" => {
                server_pid = Some(process_id(first)?);
                if let Ok(session) = SessionName::try_new(rest.to_owned()) {
                    panes.push(TmuxPaneReading {
                        session,
                        pid: process_id(second)?,
                    });
                }
            }
            "client" => clients.push(TmuxClientReading {
                pid: process_id(first)?,
                control: match second {
                    "1" => true,
                    "0" => false,
                    _ => return Err(TmuxResourceLayoutError::InvalidOutput),
                },
                session: SessionName::try_new(rest.to_owned()).ok(),
            }),
            _ => return Err(TmuxResourceLayoutError::InvalidOutput),
        }
    }
    Ok(server_pid.map(|server_pid| TmuxReading {
        server_pid,
        panes,
        clients,
    }))
}

fn process_id(field: &str) -> Result<ProcessId, TmuxResourceLayoutError> {
    field
        .parse()
        .map(ProcessId::new)
        .map_err(|_| TmuxResourceLayoutError::InvalidOutput)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn reads_the_server_its_panes_and_its_clients() {
        let layout = parse_layout(
            b"pane\t5563\t5724\twork\n\
              pane\t5563\t5725\twork\n\
              pane\t5563\t5800\tbad.name\n\
              client\t9001\t0\twork\n\
              client\t9002\t1\twork\n\
              client\t9003\t0\t\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(layout.server_pid, ProcessId::new(5563));
        assert_eq!(
            layout.panes,
            [
                TmuxPaneReading {
                    session: session("work"),
                    pid: ProcessId::new(5724),
                },
                TmuxPaneReading {
                    session: session("work"),
                    pid: ProcessId::new(5725),
                },
            ]
        );
        assert_eq!(
            layout.clients,
            [
                TmuxClientReading {
                    pid: ProcessId::new(9001),
                    session: Some(session("work")),
                    control: false,
                },
                TmuxClientReading {
                    pid: ProcessId::new(9002),
                    session: Some(session("work")),
                    control: true,
                },
                TmuxClientReading {
                    pid: ProcessId::new(9003),
                    session: None,
                    control: false,
                },
            ]
        );
        assert_eq!(parse_layout(b"").unwrap(), None);
        for invalid in [
            &b"pane\tx\t1\twork\n"[..],
            b"pane\t1\t2\n",
            b"client\t1\tyes\twork\n",
            b"window\t1\t2\twork\n",
        ] {
            assert!(parse_layout(invalid).is_err());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_client_run_lists_panes_then_clients_without_starting_a_server() {
        let sockets = tempfile::tempdir().unwrap();
        let socket: &'static std::path::Path = sockets.path().join("default").leak();
        let expected = format!("{}|", LAYOUT_ARGUMENTS.join("|"));
        let (_fixture, executable) = crate::multiplexer::tests::fixture_executable(
            "tmux",
            &format!(
                "[ \"$(printf '%s|' \"$@\")\" = '{expected}' ] || exit 3\nprintf 'pane\\t7\\t8\\twork\\n'"
            ),
        );
        let tmux = Tmux::at(executable).with_server_socket(socket);
        let layout = tmux.read_resource_layout().await.unwrap().unwrap();
        assert_eq!(layout.server_pid, ProcessId::new(7));

        let (_fixture, executable) =
            crate::multiplexer::tests::fixture_executable("tmux", "exit 1");
        let absent = Tmux::at(executable).with_server_socket(socket);
        assert_eq!(absent.read_resource_layout().await.unwrap(), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_real_server_lists_its_sessions_panes() {
        use crate::tmux::private_server::PrivateTmux;

        let Some(private) = PrivateTmux::new() else {
            eprintln!("skipping native tmux resource layout: tmux is not installed");
            return;
        };
        private.command(&["new-session", "-d", "-s", "work", "sh"]);
        let (_fixture, tmux) = private.client();
        let layout = tmux.read_resource_layout().await.unwrap().unwrap();
        let sessions = layout
            .panes
            .iter()
            .map(|pane| pane.session.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(sessions, ["work"]);
        assert!(layout.clients.is_empty(), "{layout:?}");
    }
}
