//! WebSocket upgrade handler: dispatches rich mode (session overlay) vs the raw
//! PTY bridge depending on whether `?session=<name>` resolves to a tracked
//! record with a native transcript on disk.

use std::collections::HashMap as StdHashMap;

use application::{sessions::resolve::ResolveSession, terminal::resolve_open::ResolveTerminalOpen};
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use cqrsy::{Handle, Sender};
use domain::{sessions::SessionMode, terminal::SessionName};

use crate::{ECHO_TERM, state::StreamState, stream};

mod limits;

async fn close_with_reason(mut socket: WebSocket, reason: &str) {
    let _ = socket.send(Message::text(reason)).await;
    let _ = socket.send(Message::Close(None)).await;
}

pub(crate) async fn ws_handler<H>(
    ws: WebSocketUpgrade,
    Query(q): Query<StdHashMap<String, String>>,
    State(handler): State<H>,
    State(stream): State<StreamState>,
) -> Response
where
    H: Sender<ResolveSession> + Sender<ResolveTerminalOpen> + Handle,
{
    let ws = limits::configure(ws);
    // An explicit ?session=<name> always resolves through the shared resolver —
    // never falls through to the legacy bridge, even when unresolved.
    if let Some(name) = q.get("session").cloned() {
        let mode = handler.send(ResolveSession { name: name.clone() }).await;
        return match mode {
            SessionMode::Rich(path) => {
                // Take the name-keyed hub before upgrade: a reconnect for the same
                // session resumes into its existing seq space and replay ring.
                let hub = stream.registry.hub(&name, &path);
                let registry = stream.registry.clone();
                let repo = stream.repo.clone();
                ws.on_upgrade(move |socket| {
                    stream::rich::handle_rich(socket, name, path, hub, registry, repo)
                })
            }
            SessionMode::TrackedOnly(_) => ws.on_upgrade(move |socket| async move {
                close_with_reason(
                    socket,
                    &format!(
                        "session '{name}' has no transcript yet — open it in Terminal instead"
                    ),
                )
                .await;
            }),
            SessionMode::Unknown => ws.on_upgrade(move |socket| async move {
                close_with_reason(socket, &format!("unknown session '{name}'")).await;
            }),
        };
    }
    // Raw terminal attach: ?term=<name>[&cwd=<abs>]
    if let Some(raw_name) = q.get("term").cloned() {
        let stream = stream.clone();
        return ws.on_upgrade(move |socket| async move {
            match SessionName::try_new(raw_name) {
                Ok(name) => {
                    // ?cwd absent → resolve live-vs-shell; present but not an existing
                    // dir → spec requires surfacing the error and closing, NOT silently
                    // opening in the server cwd.
                    let cwd = match q.get("cwd") {
                        None => None,
                        Some(c) => {
                            if let Some(dir) = stream::validate_cwd(c) {
                                Some(dir)
                            } else {
                                close_with_reason(socket, &format!("repo path not found: {c}"))
                                    .await;
                                return;
                            }
                        }
                    };
                    if name.as_ref() == ECHO_TERM {
                        stream::echo_attach(socket, &stream).await;
                        return;
                    }
                    let plan = handler
                        .send(ResolveTerminalOpen {
                            name: name.clone(),
                            cwd,
                        })
                        .await;
                    let label = name.as_ref().to_string();
                    stream::term_attach(socket, stream, plan, label).await;
                }
                Err(_) => {
                    close_with_reason(socket, "invalid session name").await;
                }
            }
        });
    }
    // Fallback: the existing terminal/pty bridge, unchanged.
    ws.on_upgrade(move |socket| async move {
        match infra::pty::PtyProcess::spawn(&stream.spec, &stream.cwd) {
            Ok(pty) => {
                stream::bridge::bridge(
                    socket,
                    Box::new(pty),
                    stream::PICK_CAPTURE_LABEL.to_string(),
                    stream::cwd::CwdTracking::Disabled,
                )
                .await;
            }
            Err(e) => {
                eprintln!("sapp-serve: spawn '{}' failed: {e}", stream.spec.program);
                close_with_reason(
                    socket,
                    &format!("sapp-serve: failed to start '{}': {e}", stream.spec.program),
                )
                .await;
            }
        }
    })
}
