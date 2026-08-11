//! WebSocket upgrade handler for terminal PTY streams.

use std::{collections::HashMap, time::Duration};

use anyhow::Context as _;
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use mimux_application::terminal::open_terminal::{
    self, Error, OpenTerminal, OpenedTerminal, TerminalMode,
};
use mimux_models::terminal::SessionName;
use mimux_wire::terminal::{TerminalServerMessage, encode_terminal_server_message};

use crate::{
    ECHO_TERM,
    state::{AppState, StreamState},
    stream,
};

mod limits;

async fn reject(mut socket: WebSocket, reason: &str) -> anyhow::Result<()> {
    let frame = encode_terminal_server_message(&TerminalServerMessage::Rejected {
        reason: reason.to_owned(),
    })
    .context("failed to encode terminal rejection")?;
    socket
        .send(Message::text(frame))
        .await
        .context("failed to send terminal rejection")?;
    socket
        .send(Message::Close(None))
        .await
        .context("failed to close rejected terminal socket")?;
    match tokio::time::timeout(
        Duration::from_millis(stream::limits::CLOSE_GRACE_MS),
        socket.recv(),
    )
    .await
    .context("timed out awaiting rejected terminal peer close")?
    {
        Some(Ok(Message::Close(_))) | None => Ok(()),
        Some(Ok(_)) => anyhow::bail!("received a terminal message while awaiting peer close"),
        Some(Err(error)) => Err(error).context("failed while awaiting peer close"),
    }
}

fn invalid_cwd_reason(path: &str) -> String {
    format!("repo path not found: {path}")
}

async fn close_terminal_error(socket: WebSocket, error: Error) -> anyhow::Result<()> {
    match &error {
        Error::WorkingDirectoryNotFound { path } => reject(socket, &invalid_cwd_reason(path)).await,
        Error::Terminal(_) => reject(socket, &format!("terminal open failed: {error}")).await,
    }
}

async fn shutdown_opened_terminal(opened: OpenedTerminal) {
    let session = opened.session;
    if let Err(error) = tokio::task::spawn_blocking(move || session.shutdown()).await {
        eprintln!("mimux-server: terminal shutdown task failed: {error}");
    }
}

async fn retain_after_mode_send<E>(
    result: Result<(), E>,
    opened: OpenedTerminal,
) -> Result<OpenedTerminal, E> {
    match result {
        Ok(()) => Ok(opened),
        Err(error) => {
            shutdown_opened_terminal(opened).await;
            Err(error)
        }
    }
}

async fn encode_terminal_mode(opened: OpenedTerminal) -> Option<(String, OpenedTerminal)> {
    let attach = opened.mode == TerminalMode::Attach;
    match encode_terminal_server_message(&TerminalServerMessage::Mode { attach }) {
        Ok(mode) => Some((mode, opened)),
        Err(error) => {
            eprintln!("mimux-server: failed to encode terminal mode: {error}");
            shutdown_opened_terminal(opened).await;
            None
        }
    }
}

async fn handle_named_terminal_socket(
    socket: WebSocket,
    query: HashMap<String, String>,
    state: AppState,
    raw_name: String,
) -> anyhow::Result<()> {
    let Ok(name) = SessionName::try_new(raw_name) else {
        reject(socket, "invalid session name").await?;
        return Ok(());
    };
    let stream = state.stream.clone();
    if name.as_ref() == ECHO_TERM {
        if let Some(cwd) = query.get("cwd")
            && stream::validate_cwd(cwd).is_none()
        {
            reject(socket, &invalid_cwd_reason(cwd)).await?;
            return Ok(());
        }
        stream::echo_attach(socket, &stream).await;
        return Ok(());
    }

    let terminal = state.terminal.clone();
    let projects = state.projects.clone();
    let file_system = state.file_system;
    let open_name = name.clone();
    let cwd = query.get("cwd").cloned();
    let runtime = tokio::runtime::Handle::current();
    let opened = match tokio::task::spawn_blocking(move || {
        runtime.block_on(open_terminal::execute(
            OpenTerminal {
                name: open_name,
                cwd,
            },
            terminal.as_ref(),
            &projects,
            &file_system,
        ))
    })
    .await
    {
        Ok(Ok(opened)) => opened,
        Ok(Err(error)) => {
            close_terminal_error(socket, error).await?;
            return Ok(());
        }
        Err(error) => {
            eprintln!("mimux-server: terminal open task failed: {error}");
            reject(socket, "terminal open failed").await?;
            return Ok(());
        }
    };
    let mut socket = socket;
    let Some((mode, opened)) = encode_terminal_mode(opened).await else {
        return Ok(());
    };
    let opened = retain_after_mode_send(socket.send(Message::text(mode)).await, opened)
        .await
        .context("failed to send terminal mode")?;
    let tracking = match opened.mode {
        TerminalMode::Attach => stream::cwd::CwdTracking::Disabled,
        TerminalMode::Shell => stream::cwd::CwdTracking::Enabled,
    };
    let label = name.as_ref().to_string();
    stream::bridge(socket, opened.session, label, tracking).await;
    Ok(())
}

async fn handle_fallback_terminal_socket(
    socket: WebSocket,
    stream: StreamState,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream.spec, &stream.cwd) {
        Ok(pty) => {
            stream::bridge(
                socket,
                Box::new(pty),
                stream::PICK_CAPTURE_LABEL.to_string(),
                stream::cwd::CwdTracking::Disabled,
            )
            .await;
            Ok(())
        }
        Err(error) => {
            eprintln!(
                "mimux-server: spawn '{}' failed: {error}",
                stream.spec.program
            );
            reject(
                socket,
                &format!(
                    "mimux-server: failed to start '{}': {error}",
                    stream.spec.program
                ),
            )
            .await
        }
    }
}

pub(crate) async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<HashMap<String, String>>,
    State(state): State<AppState>,
) -> Response {
    let ws = limits::configure(ws);
    let stream = state.stream.clone();
    if let Some(raw_name) = q.get("term").cloned() {
        return ws.on_upgrade(move |socket| async move {
            if let Err(error) = handle_named_terminal_socket(socket, q, state, raw_name).await {
                eprintln!("mimux-server: terminal websocket failed: {error:#}");
            }
        });
    }
    ws.on_upgrade(move |socket| async move {
        if let Err(error) = handle_fallback_terminal_socket(socket, stream).await {
            eprintln!("mimux-server: terminal websocket failed: {error:#}");
        }
    })
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        thread::ThreadId,
    };

    use mimux_application::{
        ports::TerminalSession,
        terminal::open_terminal::{OpenedTerminal, TerminalMode},
    };

    use super::retain_after_mode_send;

    struct ShutdownProbe {
        shutdown_thread: Arc<Mutex<Option<ThreadId>>>,
    }

    impl TerminalSession for ShutdownProbe {
        fn take_io(&mut self) -> Option<mimux_application::ports::TerminalIo> {
            panic!("mode-send teardown must not take the terminal reader")
        }

        fn resize(&self, _cols: u16, _rows: u16) {
            panic!("mode-send teardown must not resize the terminal")
        }

        fn child_pid(&self) -> Option<u32> {
            panic!("mode-send teardown must not inspect the terminal child")
        }

        fn shutdown(self: Box<Self>) {
            *self.shutdown_thread.lock().expect("shutdown thread lock") =
                Some(std::thread::current().id());
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn failed_mode_send_shuts_down_terminal_off_runtime_worker() {
        let runtime_thread = std::thread::current().id();
        let shutdown_thread = Arc::new(Mutex::new(None));
        let opened = OpenedTerminal {
            session: Box::new(ShutdownProbe {
                shutdown_thread: Arc::clone(&shutdown_thread),
            }),
            mode: TerminalMode::Shell,
        };

        let retained = retain_after_mode_send::<()>(Err(()), opened).await;

        assert!(retained.is_err());
        let shutdown_thread = shutdown_thread
            .lock()
            .expect("shutdown thread lock")
            .expect("terminal shutdown ran");
        assert_ne!(shutdown_thread, runtime_thread);
    }
}
