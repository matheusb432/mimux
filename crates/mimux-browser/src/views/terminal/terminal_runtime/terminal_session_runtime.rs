use std::{cell::Cell, rc::Rc};

use bytes::Bytes;
use futures_util::future::{join, select};
use gloo_timers::future::TimeoutFuture;
use js_sys::Uint8Array;
use leptos::prelude::*;
use mimux_models::{RecentFiles, SessionName};
use mimux_transport::client::ConnState;
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalDimensions, TerminalDimensionsError, TerminalReconnectPolicy,
    TerminalRejection, TerminalServerFrame, TerminalStreamState, TerminalTarget,
    decode_terminal_server_frame,
};
use send_wrapper::SendWrapper;
use thiserror::Error;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::MessageEvent;

use super::{
    super::{
        api::{TerminalWebsocketUrlError, terminal_websocket_url},
        terminal_model::{
            terminal_input::{TerminalInput, TerminalModifier, encode_terminal_input},
            terminal_pointer_input::{WheelAction, WheelGesture, WheelTicks, wheel_report_bytes},
            terminal_selection::{TerminalGridCell, to_xterm_selection},
        },
        terminal_session_state::TerminalSessionState,
        terminal_state::{
            MountedTerminalCapabilities, SessionGeneration, TerminalFailure, TerminalSessions,
            TerminalSessionsContext, TerminalWheelGesture,
        },
    },
    terminal_connection::{
        TerminalBinarySink, TerminalConnection, TerminalConnectionConfig, TerminalConnectionHandle,
    },
    terminal_renderer::terminal_renderer_contract::{
        TerminalRenderer, TerminalRendererConfig, create_terminal_renderer,
    },
};
use crate::shared::error::opaque_diagnostic;

/// Waits for the embedded terminal faces before xterm measures its cell width.
///
/// Font loading is best-effort so a missing font cannot block terminal mount.
pub(in crate::views::terminal) async fn await_terminal_font(
    configuration: &TerminalRendererConfig,
) {
    const FONT_LOAD_TIMEOUT_MS: u32 = 5_000;

    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let [medium_descriptor, bold_descriptor] = configuration.font_face_load_descriptors();
    let fonts = doc.fonts();
    let medium_font_load = wasm_bindgen_futures::JsFuture::from(fonts.load(&medium_descriptor));
    let bold_font_load = wasm_bindgen_futures::JsFuture::from(fonts.load(&bold_descriptor));
    let font_load = join(medium_font_load, bold_font_load);
    let timeout = TimeoutFuture::new(FONT_LOAD_TIMEOUT_MS);
    futures_util::pin_mut!(font_load);
    futures_util::pin_mut!(timeout);
    let _ = select(font_load, timeout).await;
}

fn browser_is_visible() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| !document.hidden())
}

fn terminal_dimensions(
    columns: u16,
    rows: u16,
) -> Result<TerminalDimensions, TerminalDimensionsError> {
    TerminalDimensions::try_new(u32::from(columns), u32::from(rows))
}

fn accepts_terminal_input(state: ConnState) -> bool {
    matches!(
        state,
        ConnState::Connecting | ConnState::Connected | ConnState::Degraded
    )
}

fn record_recent_files(
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &SessionName,
    generation: SessionGeneration,
    recent_files: RecentFiles,
) {
    terminal_sessions.update(|sessions| {
        sessions.set_recent_files(session_name, generation, recent_files);
    });
}

fn drive_wheel_gesture(
    gesture: WheelGesture,
    renderer: &dyn TerminalRenderer,
    send: &TerminalBinarySink,
    is_active: &dyn Fn() -> bool,
    delta: i32,
) {
    if !is_active() {
        return;
    }
    match gesture.action(WheelTicks(delta)) {
        WheelAction::Idle => {}
        WheelAction::Scrollback(lines) => renderer.scroll_lines(lines),
        WheelAction::Report(ticks) => send_wheel_reports(renderer, send, ticks),
    }
}

/// Captures one wheel route when a continuous pointer gesture begins.
fn wheel_gesture_factory(
    renderer: Rc<dyn TerminalRenderer>,
    send: TerminalBinarySink,
    is_active: Rc<dyn Fn() -> bool>,
) -> Rc<dyn Fn() -> TerminalWheelGesture> {
    Rc::new(move || {
        let gesture = WheelGesture::begin(renderer.mouse_tracking());
        let gesture_renderer = Rc::clone(&renderer);
        let gesture_send = Rc::clone(&send);
        let gesture_is_active = Rc::clone(&is_active);
        Rc::new(move |delta: i32| {
            drive_wheel_gesture(
                gesture,
                gesture_renderer.as_ref(),
                &gesture_send,
                gesture_is_active.as_ref(),
                delta,
            );
        })
    })
}

/// Sends one SGR wheel report per requested tick.
fn send_wheel_reports(
    renderer: &dyn TerminalRenderer,
    send: &TerminalBinarySink,
    ticks: WheelTicks,
) {
    let (columns, rows) = renderer.dims();
    let bytes = wheel_report_bytes(ticks, columns, rows);
    for _ in 0..ticks.magnitude() {
        send(&bytes);
    }
}

#[derive(Debug, Error)]
pub(in crate::views::terminal) enum TerminalMountError {
    #[error("the terminal renderer requires a browser window")]
    MissingWindow,
    #[error("the browser location did not expose its protocol")]
    MissingProtocol(#[source] anyhow::Error),
    #[error("the browser location did not expose its host")]
    MissingHost(#[source] anyhow::Error),
    #[error("the browser location did not produce a valid terminal WebSocket URL")]
    InvalidTerminalWebsocketUrl(#[from] TerminalWebsocketUrlError),
    #[error("the terminal renderer could not observe browser resizes")]
    ResizeListener(#[source] anyhow::Error),
}

/// State and completion callback for one mounted terminal runtime.
pub(in crate::views::terminal) struct TerminalRuntimeRegistration {
    terminal_sessions_ctx: TerminalSessionsContext,
    terminal_session_state: TerminalSessionState,
    generation: SessionGeneration,
    on_ended: Rc<dyn Fn()>,
    on_missing: Rc<dyn Fn(SessionName)>,
}

fn record_terminal_rejection(
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &SessionName,
    generation: SessionGeneration,
    error: TerminalRejection,
) {
    terminal_sessions.update(|sessions| {
        sessions.set_failure(session_name, generation, TerminalFailure::Rejected(error));
    });
}

fn notify_terminal_ended(on_ended: Rc<dyn Fn()>) {
    leptos::task::spawn_local(async move {
        on_ended();
    });
}

fn update_session_connection(
    sessions: &mut TerminalSessions,
    session_name: &SessionName,
    generation: SessionGeneration,
    state: ConnState,
) {
    if !sessions.set_connection(session_name, generation, state)
        || state != ConnState::Failed
        || sessions
            .find(session_name)
            .is_some_and(|session| session.failure.is_some())
    {
        return;
    }
    sessions.set_failure(session_name, generation, TerminalFailure::RetryExhausted);
}

fn handle_connection_state(
    state: ConnState,
    ended_received: &Cell<bool>,
    on_ended: &Rc<dyn Fn()>,
    connection_state: RwSignal<ConnState>,
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &SessionName,
    generation: SessionGeneration,
) {
    if state == ConnState::Failed && ended_received.replace(false) {
        notify_terminal_ended(Rc::clone(on_ended));
        return;
    }
    connection_state.set(state);
    terminal_sessions.update(|sessions| {
        update_session_connection(sessions, session_name, generation, state);
    });
}

fn handle_terminal_input(
    input: TerminalInput,
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    connection_state: RwSignal<ConnState>,
    armed_modifier: RwSignal<Option<TerminalModifier>>,
    send_input: &TerminalBinarySink,
) {
    if !terminal_sessions.is_generation_active_untracked(generation)
        || !accepts_terminal_input(connection_state.get_untracked())
    {
        return;
    }
    let current_modifier = armed_modifier.get_untracked();
    let encoding = encode_terminal_input(input, current_modifier);
    let next_modifier = encoding.armed_modifier();
    if current_modifier != next_modifier {
        armed_modifier.set(next_modifier);
    }
    send_input(encoding.bytes());
}

fn send_if_active(
    bytes: &[u8],
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    connection_state: RwSignal<ConnState>,
    send: &TerminalBinarySink,
) {
    if terminal_sessions.is_generation_active_untracked(generation)
        && accepts_terminal_input(connection_state.get_untracked())
    {
        send(bytes);
    }
}

impl TerminalRuntimeRegistration {
    pub(in crate::views::terminal) fn new(
        terminal_sessions_ctx: TerminalSessionsContext,
        terminal_session_state: TerminalSessionState,
        generation: SessionGeneration,
        on_ended: Rc<dyn Fn()>,
        on_missing: Rc<dyn Fn(SessionName)>,
    ) -> Self {
        Self {
            terminal_sessions_ctx,
            terminal_session_state,
            generation,
            on_ended,
            on_missing,
        }
    }
}

/// Mounts the renderer and PTY connection and returns their ordered teardown.
#[expect(
    clippy::too_many_lines,
    reason = "one browser resource lifecycle owns socket, resize, visibility, input, and teardown"
)]
pub(in crate::views::terminal) fn mount_terminal_session(
    host_element: &web_sys::Element,
    configuration: &TerminalRendererConfig,
    session_name: &SessionName,
    registration: TerminalRuntimeRegistration,
) -> Result<Box<dyn FnOnce()>, TerminalMountError> {
    const SETTLE_MS: i32 = 120;
    let TerminalRuntimeRegistration {
        terminal_sessions_ctx,
        terminal_session_state,
        generation,
        on_ended,
        on_missing,
    } = registration;
    let terminal_sessions = terminal_sessions_ctx.sessions;

    let resize_window = web_sys::window().ok_or(TerminalMountError::MissingWindow)?;
    let location = resize_window.location();
    let protocol = location
        .protocol()
        .map_err(|error| TerminalMountError::MissingProtocol(opaque_diagnostic(&error)))?;
    let host = location
        .host()
        .map_err(|error| TerminalMountError::MissingHost(opaque_diagnostic(&error)))?;
    let url = terminal_websocket_url(&protocol, &host)?;

    let renderer: Rc<dyn TerminalRenderer> = Rc::from(create_terminal_renderer(configuration));
    renderer.mount(host_element);

    let frame_session_name = session_name.clone();
    let ended_received = Rc::new(Cell::new(false));
    let frame_ended_received = Rc::clone(&ended_received);

    // Application heartbeats require explicit acknowledgements; WebSocket Pong frames do not count
    // for liveness.
    let frame_renderer = Rc::clone(&renderer);
    let received_stream = Cell::new(false);
    let frame_handler = Box::new(
        move |connection: &TerminalConnectionHandle, event: &MessageEvent| {
            let Ok(buffer) = event.data().dyn_into::<js_sys::ArrayBuffer>() else {
                connection.close_protocol();
                return;
            };
            let encoded = Bytes::from(Uint8Array::new(&buffer).to_vec());
            let Ok(frame) = decode_terminal_server_frame(encoded) else {
                connection.close_protocol();
                return;
            };
            let ready = matches!(
                connection.state(),
                ConnState::Connected | ConnState::Degraded
            );
            match frame {
                TerminalServerFrame::Hello {
                    reconnect_policy,
                    stream_state,
                } if !ready => {
                    if received_stream.replace(true) && stream_state == TerminalStreamState::Fresh {
                        frame_renderer.start_fresh_stream();
                    }
                    connection.set_automatic_reconnect(matches!(
                        reconnect_policy,
                        TerminalReconnectPolicy::Automatic
                    ));
                    connection.accept_handshake();
                    connection.reconcile_renderer();
                }
                TerminalServerFrame::Rejected {
                    error: TerminalRejection::SessionNotFound { session_name },
                } if !ready => {
                    on_missing(session_name);
                    connection.reject();
                }
                TerminalServerFrame::Rejected { error } if !ready => {
                    record_terminal_rejection(
                        terminal_sessions,
                        &frame_session_name,
                        generation,
                        error,
                    );
                    connection.reject();
                }
                TerminalServerFrame::Hello { .. } | TerminalServerFrame::Rejected { .. } => {
                    connection.close_protocol();
                }
                _ if !ready => connection.close_protocol(),
                TerminalServerFrame::Output(data) => {
                    connection.record_valid_frame();
                    frame_renderer.write(&Uint8Array::from(data.as_bytes()));
                }
                TerminalServerFrame::RecentFiles(recent_files) => {
                    connection.record_valid_frame();
                    record_recent_files(
                        terminal_sessions,
                        &frame_session_name,
                        generation,
                        recent_files,
                    );
                }
                TerminalServerFrame::Heartbeat => {
                    connection.record_valid_frame();
                    connection.send_frame(&TerminalClientFrame::HeartbeatAck);
                }
                TerminalServerFrame::Ended => {
                    connection.record_valid_frame();
                    connection.set_automatic_reconnect(false);
                    frame_ended_received.set(true);
                }
            }
        },
    ) as Box<dyn Fn(&TerminalConnectionHandle, &MessageEvent)>;

    let open_renderer = Rc::clone(&renderer);
    let open_session_name = session_name.clone();
    let open_handler = Box::new(move |connection: &TerminalConnectionHandle| {
        open_renderer.cancel_pending_fit();
        let (columns, rows) = open_renderer.dims();
        let dimensions = terminal_dimensions(columns, rows).unwrap_or_default();
        connection.send_frame(&TerminalClientFrame::Hello {
            target: TerminalTarget::Named(open_session_name.clone()),
            dimensions,
        });
    }) as Box<dyn Fn(&TerminalConnectionHandle)>;

    let state_session_name = session_name.clone();
    let connection_state = terminal_session_state.connection;
    let state_ended_received = ended_received;
    let state_ended_handler = on_ended;
    let resume_renderer = Rc::clone(&renderer);
    let resume_handler = Box::new(move |connection: &TerminalConnectionHandle| {
        if !terminal_sessions_ctx.is_generation_active_untracked(generation)
            || !browser_is_visible()
            || !matches!(
                connection.state(),
                ConnState::Connected | ConnState::Degraded
            )
        {
            return;
        }
        resume_renderer.fit();
    }) as Box<dyn Fn(&TerminalConnectionHandle)>;
    let connection = TerminalConnection::start(TerminalConnectionConfig {
        url,
        reconnect_policy_initial: mimux_wire::terminal::TerminalReconnectPolicy::Explicit,
        on_frame: frame_handler,
        on_open: open_handler,
        on_resume: resume_handler,
        resume_eligibility: Box::new(move || {
            terminal_sessions_ctx.is_generation_active_untracked(generation)
        }),
        on_state: Box::new(move |state| {
            handle_connection_state(
                state,
                &state_ended_received,
                &state_ended_handler,
                connection_state,
                terminal_sessions,
                &state_session_name,
                generation,
            );
        }),
    });

    {
        // The byte sink follows socket replacement, so input survives reconnects and resume.
        let send_input = connection.binary_sink();
        let connection_state = terminal_session_state.connection;
        let armed_modifier = terminal_sessions_ctx.armed_modifier;
        renderer.on_input(Box::new(move |input| {
            handle_terminal_input(
                input,
                terminal_sessions_ctx,
                generation,
                connection_state,
                armed_modifier,
                &send_input,
            );
        }));
    }

    // Keyboard animation emits resize events every frame, while fit performs synchronous layout.
    // Fit once at burst start to keep the cursor visible, then once after the burst to avoid WebKit
    // jank.
    let resize_renderer = Rc::clone(&renderer);
    let resize_connection = connection.clone();
    let fit_now: Rc<dyn Fn()> = Rc::new(move || {
        if !terminal_sessions_ctx.is_generation_active_untracked(generation)
            || !browser_is_visible()
            || !matches!(
                resize_connection.state(),
                ConnState::Connected | ConnState::Degraded
            )
        {
            return;
        }
        resize_renderer.fit();
    });
    let dimension_connection = connection.clone();
    renderer.on_resize(Rc::new(move |columns, rows| {
        if terminal_sessions_ctx.is_generation_active_untracked(generation)
            && browser_is_visible()
            && matches!(
                dimension_connection.state(),
                ConnState::Connected | ConnState::Degraded
            )
            && let Ok(dimensions) = terminal_dimensions(columns, rows)
        {
            dimension_connection.send_frame(&TerminalClientFrame::Resize(dimensions));
        }
    }));
    let in_burst: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let fit_trailing = Rc::clone(&fit_now);
    let in_burst_trailing = Rc::clone(&in_burst);
    let do_fit = Closure::<dyn FnMut()>::new(move || {
        in_burst_trailing.set(false);
        (fit_trailing)();
    });
    let pending_fit: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));
    let debounce_window = resize_window.clone();
    let pending_debounce = Rc::clone(&pending_fit);
    let fit_leading = Rc::clone(&fit_now);
    let resize_callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if !in_burst.get() {
            in_burst.set(true);
            (fit_leading)();
        }
        if let Some(handle) = pending_debounce.take() {
            debounce_window.clear_timeout_with_handle(handle);
        }
        if let Ok(handle) = debounce_window.set_timeout_with_callback_and_timeout_and_arguments_0(
            do_fit.as_ref().unchecked_ref(),
            SETTLE_MS,
        ) {
            pending_debounce.set(Some(handle));
        }
    });
    if let Err(error) = resize_window
        .add_event_listener_with_callback("resize", resize_callback.as_ref().unchecked_ref())
    {
        connection.shutdown();
        renderer.dispose();
        return Err(TerminalMountError::ResizeListener(opaque_diagnostic(
            &error,
        )));
    }

    // Overlay keyboards resize VisualViewport without firing window resize.
    let visual_viewport = resize_window.visual_viewport();
    if let Some(visual_viewport) = &visual_viewport {
        let _ = visual_viewport
            .add_event_listener_with_callback("resize", resize_callback.as_ref().unchecked_ref());
    }

    // Shared chrome uses renderer and socket capabilities without owning either resource.
    let focus_renderer = Rc::clone(&renderer);
    let focus = Rc::new(move || focus_renderer.focus()) as Rc<dyn Fn()>;
    let blur_renderer = Rc::clone(&renderer);
    let blur = Rc::new(move || blur_renderer.blur()) as Rc<dyn Fn()>;
    let paste_renderer = Rc::clone(&renderer);
    let paste = Rc::new(move |text: &str| paste_renderer.paste(text)) as Rc<dyn Fn(&str)>;
    let dimensions_renderer = Rc::clone(&renderer);
    let dimensions = Rc::new(move || dimensions_renderer.dims()) as Rc<dyn Fn() -> (u16, u16)>;
    let selection_renderer = Rc::clone(&renderer);
    let select = Rc::new(move |anchor, focus| {
        let selection = to_xterm_selection(
            anchor,
            focus,
            selection_renderer.dims(),
            selection_renderer.viewport_y(),
        );
        selection_renderer.select(selection.column, selection.row, selection.length);
    }) as Rc<dyn Fn(TerminalGridCell, TerminalGridCell)>;
    let selection_text_renderer = Rc::clone(&renderer);
    let selection_text =
        Rc::new(move || selection_text_renderer.selection_text()) as Rc<dyn Fn() -> String>;
    let clear_selection_renderer = Rc::clone(&renderer);
    let clear_selection =
        Rc::new(move || clear_selection_renderer.clear_selection()) as Rc<dyn Fn()>;
    let guarded_send = {
        let send = connection.binary_sink();
        let connection_state = terminal_session_state.connection;
        Rc::new(move |bytes: &[u8]| {
            send_if_active(
                bytes,
                terminal_sessions_ctx,
                generation,
                connection_state,
                &send,
            );
        }) as TerminalBinarySink
    };
    let wheel_gesture_is_active =
        Rc::new(move || terminal_sessions_ctx.is_generation_active_untracked(generation))
            as Rc<dyn Fn() -> bool>;
    let retry_connection = connection.clone();
    let resume_connection = connection.clone();
    let preview_renderer = Rc::clone(&renderer);
    let mounted_capabilities = MountedTerminalCapabilities {
        send: Rc::clone(&guarded_send),
        focus,
        blur,
        paste,
        begin_wheel_gesture: wheel_gesture_factory(
            Rc::clone(&renderer),
            guarded_send,
            wheel_gesture_is_active,
        ),
        dimensions,
        select,
        selection_text,
        clear_selection,
        resume: Rc::new(move || resume_connection.resume_if_pending()),
        refit: Rc::clone(&fit_now),
        preview: Rc::new(move || preview_renderer.refresh()),
        retry: Rc::new(move || retry_connection.retry()),
    };
    terminal_sessions_ctx.register_mounted_capabilities(generation, mounted_capabilities);

    // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
    let wrapped_renderer = SendWrapper::new(renderer);
    let wrapped_connection = SendWrapper::new(connection);
    let wrapped_resize_window = SendWrapper::new(resize_window);
    let wrapped_visual_viewport = SendWrapper::new(visual_viewport);
    let wrapped_resize_callback = SendWrapper::new(resize_callback);
    let wrapped_pending_fit = SendWrapper::new(pending_fit);
    Ok(Box::new(move || {
        terminal_sessions_ctx.unregister_mounted_capabilities(generation);
        wrapped_connection.shutdown();
        wrapped_renderer.dispose();
        // Remove browser listeners before dropping their callback trampoline.
        wrapped_resize_window
            .remove_event_listener_with_callback(
                "resize",
                wrapped_resize_callback.as_ref().unchecked_ref(),
            )
            .ok();
        if let Some(visual_viewport) = wrapped_visual_viewport.as_ref() {
            visual_viewport
                .remove_event_listener_with_callback(
                    "resize",
                    wrapped_resize_callback.as_ref().unchecked_ref(),
                )
                .ok();
        }
        // Cancel pending work before dropping the callback it targets.
        if let Some(handle) = Cell::take(&wrapped_pending_fit) {
            wrapped_resize_window.clear_timeout_with_handle(handle);
        }
        drop(wrapped_pending_fit);
        drop(wrapped_visual_viewport);
        drop(wrapped_resize_callback);
        drop(wrapped_connection);
        drop(wrapped_resize_window);
        drop(wrapped_renderer);
    }))
}

#[cfg(test)]
mod tests {
    use mimux_transport::client::ConnState;

    use super::accepts_terminal_input;

    #[test]
    fn terminal_input_can_pipeline_during_the_application_handshake() {
        assert!(accepts_terminal_input(ConnState::Connecting));
        assert!(accepts_terminal_input(ConnState::Connected));
        assert!(accepts_terminal_input(ConnState::Degraded));
        assert!(!accepts_terminal_input(ConnState::Failed));
    }
}
