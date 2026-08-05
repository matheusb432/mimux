//! WebSocket upgrade handler for terminal PTY streams.

use std::collections::HashMap;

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

use crate::{ECHO_TERM, state::AppState, stream};

mod limits;

async fn close_with_reason(mut socket: WebSocket, reason: &str) {
    let _ = socket.send(Message::text(reason)).await;
    let _ = socket.send(Message::Close(None)).await;
}

fn invalid_cwd_reason(path: &str) -> String {
    format!("repo path not found: {path}")
}

async fn close_terminal_error(mut socket: WebSocket, error: Error) {
    match &error {
        Error::WorkingDirectoryNotFound { path } => {
            close_with_reason(socket, &invalid_cwd_reason(path)).await;
        }
        Error::Terminal(_) => {
            let message = format!("mimux-server: {error}\r\n");
            let _ = socket.send(Message::binary(message.into_bytes())).await;
            let _ = socket.send(Message::Close(None)).await;
        }
    }
}

async fn retain_after_mode_send<E>(
    result: Result<(), E>,
    opened: OpenedTerminal,
) -> Option<OpenedTerminal> {
    if result.is_ok() {
        return Some(opened);
    }

    let session = opened.session;
    if let Err(error) = tokio::task::spawn_blocking(move || session.shutdown()).await {
        eprintln!("mimux-server: terminal shutdown task failed: {error}");
    }
    None
}

async fn encode_terminal_mode(opened: OpenedTerminal) -> Option<(String, OpenedTerminal)> {
    let attach = opened.mode == TerminalMode::Attach;
    match encode_terminal_server_message(&TerminalServerMessage::Mode { attach }) {
        Ok(mode) => Some((mode, opened)),
        Err(error) => {
            eprintln!("mimux-server: failed to encode terminal mode: {error}");
            let _ = retain_after_mode_send::<()>(Err(()), opened).await;
            None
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
            match SessionName::try_new(raw_name) {
                Ok(name) => {
                    if name.as_ref() == ECHO_TERM {
                        if let Some(cwd) = q.get("cwd")
                            && stream::validate_cwd(cwd).is_none()
                        {
                            close_with_reason(socket, &invalid_cwd_reason(cwd)).await;
                            return;
                        }
                        stream::echo_attach(socket, &stream).await;
                        return;
                    }
                    let terminal = state.terminal.clone();
                    let projects = state.projects.clone();
                    let file_system = state.file_system;
                    let open_name = name.clone();
                    let cwd = q.get("cwd").cloned();
                    let opened = match tokio::task::spawn_blocking(move || {
                        open_terminal::execute(
                            OpenTerminal {
                                name: open_name,
                                cwd,
                            },
                            terminal.as_ref(),
                            projects.as_ref(),
                            &file_system,
                        )
                    })
                    .await
                    {
                        Ok(Ok(opened)) => opened,
                        Ok(Err(error)) => {
                            close_terminal_error(socket, error).await;
                            return;
                        }
                        Err(error) => {
                            eprintln!("mimux-server: terminal open task failed: {error}");
                            close_with_reason(socket, "terminal open failed").await;
                            return;
                        }
                    };
                    let mut socket = socket;
                    let Some((mode, opened)) = encode_terminal_mode(opened).await else {
                        return;
                    };
                    let Some(opened) =
                        retain_after_mode_send(socket.send(Message::text(mode)).await, opened)
                            .await
                    else {
                        return;
                    };
                    let tracking = match opened.mode {
                        TerminalMode::Attach => stream::cwd::CwdTracking::Disabled,
                        TerminalMode::Shell => stream::cwd::CwdTracking::Enabled,
                    };
                    let label = name.as_ref().to_string();
                    stream::bridge(socket, opened.session, label, tracking).await;
                }
                Err(_) => {
                    close_with_reason(socket, "invalid session name").await;
                }
            }
        });
    }
    // Requests without `term` use the fixed-session or interactive-picker fallback.
    ws.on_upgrade(move |socket| async move {
        match mimux_infra::pty::PtyProcess::spawn(&stream.spec, &stream.cwd) {
            Ok(pty) => {
                stream::bridge(
                    socket,
                    Box::new(pty),
                    stream::PICK_CAPTURE_LABEL.to_string(),
                    stream::cwd::CwdTracking::Disabled,
                )
                .await;
            }
            Err(e) => {
                eprintln!("mimux-server: spawn '{}' failed: {e}", stream.spec.program);
                close_with_reason(
                    socket,
                    &format!(
                        "mimux-server: failed to start '{}': {e}",
                        stream.spec.program
                    ),
                )
                .await;
            }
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

        assert!(retained.is_none());
        let shutdown_thread = shutdown_thread
            .lock()
            .expect("shutdown thread lock")
            .expect("terminal shutdown ran");
        assert_ne!(shutdown_thread, runtime_thread);
    }
}
