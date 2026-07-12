//! Long-lived streaming pumps and helpers kept in the server process root.

use std::path::PathBuf;

use application::{
    ports::ShellClient,
    terminal::{child::ChildSpec, open::TerminalPlan},
};
use axum::extract::ws::{Message, WebSocket};
use infra::pty::PtyProcess;

use crate::state::StreamState;

pub(crate) mod bridge;
pub(crate) mod cancellation;
pub(crate) mod cwd;
pub(crate) mod rich;

/// Capture labels for the two bridges whose child is not a named session.
pub(crate) const PICK_CAPTURE_LABEL: &str = "pick";
pub(crate) const ECHO_CAPTURE_LABEL: &str = "echo";

/// Returns `Some(p)` iff `raw` is non-empty and `PathBuf::from(raw)` is an existing directory.
pub(crate) fn validate_cwd(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    path.is_dir().then_some(path)
}

/// Open `plan` on a PTY and bridge it. Sends the mode frame first so the
/// client can distinguish attach tabs (close = detach) from plain shells.
pub(crate) async fn term_attach(
    mut socket: WebSocket,
    state: StreamState,
    plan: TerminalPlan,
    label: String,
) {
    let attach = matches!(plan, TerminalPlan::AttachSession(_));
    let session = match state.shell.open(&plan) {
        Ok(s) => s,
        Err(e) => {
            let msg = format!("sapp-serve: failed to open terminal: {e}\r\n");
            let _ = socket.send(Message::binary(msg.into_bytes())).await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };
    let mode = transport::protocol::encode_term_server(&transport::protocol::TermServerMsg::Mode {
        attach,
    });
    let _ = socket.send(Message::text(mode)).await;
    let tracking = match plan {
        TerminalPlan::OpenShell { .. } => crate::stream::cwd::CwdTracking::Enabled,
        TerminalPlan::AttachSession(_) => crate::stream::cwd::CwdTracking::Disabled,
    };
    bridge::bridge(socket, session, label, tracking).await;
}

/// The reserved echo terminal: a hermetic `cat` PTY, bypassing resolution and
/// zellij entirely. Always a plain (non-attach) mode.
pub(crate) async fn echo_attach(mut socket: WebSocket, state: &StreamState) {
    let spec = ChildSpec {
        program: "cat".into(),
        args: vec![],
    };
    let pty = match PtyProcess::spawn_raw(&spec, &state.cwd) {
        Ok(p) => p,
        Err(e) => {
            let msg = format!("sapp-serve: failed to open terminal: {e}\r\n");
            let _ = socket.send(Message::binary(msg.into_bytes())).await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };
    let _ = socket
        .send(Message::text(transport::protocol::encode_term_server(
            &transport::protocol::TermServerMsg::Mode { attach: false },
        )))
        .await;
    bridge::bridge(
        socket,
        Box::new(pty),
        ECHO_CAPTURE_LABEL.to_string(),
        crate::stream::cwd::CwdTracking::Disabled,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::validate_cwd;

    #[test]
    fn validate_cwd_accepts_existing_dir_rejects_other() {
        let tmp = std::env::temp_dir();
        assert_eq!(validate_cwd(&tmp.to_string_lossy()), Some(tmp.clone()));
        assert_eq!(validate_cwd("/no/such/dir/xyz"), None);
        assert_eq!(validate_cwd(""), None);
    }
}
