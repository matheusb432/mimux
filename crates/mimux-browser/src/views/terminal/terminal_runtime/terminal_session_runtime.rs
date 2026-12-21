use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};

use bytes::Bytes;
use futures_util::future::join_all;
use leptos::prelude::*;
use leptos_i18n::I18nContext;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession,
    connections::client_event::{ClientEventKind, TerminalFailureCause},
    terminal::AttachedTerminal,
};
use mimux_transport::client::{ConnState, ResumeStrategy};
use mimux_wire::{
    pb,
    terminal::{
        TerminalClientFrame, TerminalData, TerminalDimensions, TerminalDimensionsError,
        TerminalHello, TerminalRecentFilesUpdate, TerminalReconnectPolicy, TerminalRejection,
        TerminalServerFrame, TerminalServerFrameDecoder, TerminalStreamState, TerminalTarget,
        TerminalView, encode_terminal_hello,
        input::{TerminalInput, TerminalModifier, encode_terminal_input},
        recent_files_fingerprint,
    },
};
use send_wrapper::SendWrapper;
use thiserror::Error;
use wasm_bindgen::{JsCast, prelude::Closure};

use super::{
    super::{
        terminal_grid::TerminalGrid,
        terminal_model::{
            terminal_path::TerminalScreenRow,
            terminal_pointer_input::{
                CellRect, WheelAction, WheelGesture, WheelTicks, wheel_report_bytes,
            },
            terminal_selection::{TerminalGridLayout, TerminalSelectionEndpoints},
        },
        terminal_session_state::TerminalSessionState,
        terminal_state::{
            MountedTerminalCapabilities, SessionGeneration, TerminalFailure, TerminalSessions,
            TerminalSessionsContext, TerminalWheelGesture, held_input_notice_message,
        },
    },
    terminal_connection::{
        TerminalBinarySink, TerminalConnection, TerminalConnectionConfig, TerminalConnectionHandle,
    },
    terminal_renderer::terminal_renderer_contract::{
        TerminalFitRows, TerminalRenderer, TerminalRendererConfig, create_terminal_renderer,
    },
};
use crate::{
    shared::{
        deadline::within,
        error::opaque_diagnostic,
        foreground::ForegroundContext,
        keyboard_viewport::{SoftwareKeyboardContext, SoftwareKeyboardShowing},
        streaming::{SessionReach, session_reach},
        toast::toast_context::ToastContext,
        wire_contract::use_wire_contract_check,
    },
    views::settings::network_saving_preference::NetworkSavingPreference,
};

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
    let fonts = doc.fonts();
    let font_load = join_all(
        configuration
            .font_face_load_descriptors()
            .map(|descriptor| wasm_bindgen_futures::JsFuture::from(fonts.load(&descriptor))),
    );
    let _ = within(FONT_LOAD_TIMEOUT_MS, font_load).await;
}

fn browser_is_visible() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| !document.hidden())
}

/// Only the session on screen sizes the windows it shares with other clients, and a page in the
/// background takes no output until it returns.
fn terminal_view(page_visible: bool, generation_active: bool) -> TerminalView {
    match (page_visible, generation_active) {
        (false, _) => TerminalView::Withheld,
        (true, false) => TerminalView::Hidden,
        (true, true) => TerminalView::Shown,
    }
}

fn terminal_dimensions(
    columns: u16,
    rows: u16,
) -> Result<TerminalDimensions, TerminalDimensionsError> {
    TerminalDimensions::try_new(u32::from(columns), u32::from(rows))
}

/// The connection holds input typed while it connects or reconnects and sends it once attached.
fn accepts_terminal_input(state: ConnState) -> bool {
    matches!(
        state,
        ConnState::Connecting | ConnState::Connected | ConnState::Reconnecting { .. }
    )
}

fn input_accepted_untracked(
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    connection_state: RwSignal<ConnState>,
) -> bool {
    terminal_sessions.is_generation_active_untracked(generation)
        && accepts_terminal_input(connection_state.get_untracked())
}

fn record_recent_files(
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &HostSession,
    generation: SessionGeneration,
    update: TerminalRecentFilesUpdate,
) {
    terminal_sessions.update(|sessions| {
        sessions.update_recent_files(session_name, generation, update);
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

/// Sends one SGR wheel report per requested tick in a single input frame.
fn send_wheel_reports(
    renderer: &dyn TerminalRenderer,
    send: &TerminalBinarySink,
    ticks: WheelTicks,
) {
    let (columns, rows) = renderer.dims();
    send(&wheel_report_bytes(ticks, columns, rows));
}

fn grid_layout(
    host: &web_sys::Element,
    renderer: &dyn TerminalRenderer,
) -> Option<TerminalGridLayout> {
    let screen = host.query_selector(".xterm-screen").ok().flatten()?;
    let rect = screen.get_bounding_client_rect();
    let (columns, rows) = renderer.dims();
    Some(TerminalGridLayout {
        screen: CellRect {
            left: rect.left(),
            top: rect.top(),
            width: rect.width(),
            height: rect.height(),
        },
        columns,
        rows,
        viewport_y: renderer.viewport_y(),
    })
}

#[derive(Debug, Error)]
pub(in crate::views::terminal) enum TerminalMountError {
    #[error("the terminal renderer requires a browser window")]
    MissingWindow,
    #[error("the terminal renderer could not observe browser resizes")]
    ResizeListener(#[source] anyhow::Error),
}

/// State and completion callback for one mounted terminal runtime.
pub(in crate::views::terminal) struct TerminalRuntimeRegistration {
    client: mimux_client::MimuxClient,
    foreground: ForegroundContext,
    software_keyboard: SoftwareKeyboardContext,
    network_saving: NetworkSavingPreference,
    terminal_sessions_ctx: TerminalSessionsContext,
    terminal_session_state: TerminalSessionState,
    generation: SessionGeneration,
    on_ended: Rc<dyn Fn()>,
    request_wire_contract_check: Rc<dyn Fn()>,
    toasts: ToastContext,
    i18n: I18nContext<Locale>,
}

fn record_terminal_rejection(
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &HostSession,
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
    session_name: &HostSession,
    generation: SessionGeneration,
    state: ConnState,
    reach: SessionReach,
) {
    if !sessions.set_connection(session_name, generation, state) {
        return;
    }
    let ConnState::Failed(failure) = state else {
        return;
    };
    if sessions
        .find(session_name)
        .is_some_and(|session| session.failure.is_none())
    {
        sessions.set_failure(
            session_name,
            generation,
            TerminalFailure::from_connection_failure(failure, reach),
        );
    }
}

/// What the client event log calls a failure the connection caused or the box refused.
const fn terminal_failure_cause(failure: &TerminalFailure) -> Option<TerminalFailureCause> {
    match failure {
        TerminalFailure::RetryExhausted | TerminalFailure::TerminalsUnreachable => {
            Some(TerminalFailureCause::RetriesSpent)
        }
        TerminalFailure::ConnectionLost | TerminalFailure::WebTransportMissing => {
            Some(TerminalFailureCause::ConnectionLost)
        }
        TerminalFailure::Rejected(_) => Some(TerminalFailureCause::Rejected),
        TerminalFailure::CreationFailed(_) | TerminalFailure::TerminalClosed => None,
    }
}

fn handle_connection_state(
    state: ConnState,
    ended_received: &Cell<bool>,
    on_ended: &Rc<dyn Fn()>,
    connection_state: RwSignal<ConnState>,
    terminal_sessions: RwSignal<TerminalSessions>,
    session_name: &HostSession,
    generation: SessionGeneration,
) {
    if matches!(state, ConnState::Failed(_)) && ended_received.replace(false) {
        notify_terminal_ended(Rc::clone(on_ended));
        return;
    }
    connection_state.set(state);
    terminal_sessions.update(|sessions| {
        update_session_connection(sessions, session_name, generation, state, session_reach());
    });
    if !matches!(state, ConnState::Failed(_)) {
        return;
    }
    let cause = terminal_sessions.with_untracked(|sessions| {
        sessions
            .find(session_name)
            .filter(|session| session.generation == generation)
            .and_then(|session| session.failure.as_ref())
            .and_then(terminal_failure_cause)
    });
    if let Some(cause) = cause {
        crate::shared::client_events::record(ClientEventKind::TerminalFailed { cause });
    }
}

fn handle_terminal_input(
    input: TerminalInput,
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    connection_state: RwSignal<ConnState>,
    armed_modifier: RwSignal<Option<TerminalModifier>>,
    send_input: &TerminalBinarySink,
) {
    if !input_accepted_untracked(terminal_sessions, generation, connection_state) {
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
    if input_accepted_untracked(terminal_sessions, generation, connection_state) {
        send(bytes);
    }
}

/// Sends settled renderer dimensions to the server and holds the repaint for its redraw.
///
/// Local fits during a resize burst are not sent, so the program redraws once per burst.
struct TerminalDimensionSync {
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    renderer: Rc<dyn TerminalRenderer>,
    connection: OnceCell<TerminalConnection>,
    dimensions_sent: Rc<Cell<Option<TerminalDimensions>>>,
    resize_burst_active: Rc<Cell<bool>>,
}

impl TerminalDimensionSync {
    fn sync(&self) {
        let Some(connection) = self.connection.get() else {
            return;
        };
        if self.resize_burst_active.get()
            || !self
                .terminal_sessions
                .is_generation_active_untracked(self.generation)
            || !browser_is_visible()
            || connection.state() != ConnState::Connected
        {
            return;
        }
        let (columns, rows) = self.renderer.preferred_dimensions();
        let Ok(dimensions) = terminal_dimensions(columns, rows) else {
            return;
        };
        if self.dimensions_sent.replace(Some(dimensions)) == Some(dimensions) {
            return;
        }
        connection.send_frame(&TerminalClientFrame::Resize(dimensions));
        self.renderer.hold_repaint();
    }
}

impl TerminalRuntimeRegistration {
    pub(in crate::views::terminal) fn new(
        client: mimux_client::MimuxClient,
        terminal_sessions_ctx: TerminalSessionsContext,
        terminal_session_state: TerminalSessionState,
        generation: SessionGeneration,
        on_ended: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            client,
            foreground: expect_context(),
            software_keyboard: expect_context(),
            network_saving: expect_context(),
            terminal_sessions_ctx,
            terminal_session_state,
            generation,
            on_ended,
            request_wire_contract_check: use_wire_contract_check(),
            toasts: expect_context(),
            i18n: use_i18n(),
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
    session_name: &HostSession,
    registration: TerminalRuntimeRegistration,
) -> Result<Box<dyn FnOnce()>, TerminalMountError> {
    const RESIZE_SETTLE_MS: i32 = 120;
    let TerminalRuntimeRegistration {
        client,
        foreground,
        software_keyboard,
        network_saving,
        terminal_sessions_ctx,
        terminal_session_state,
        generation,
        on_ended,
        request_wire_contract_check,
        toasts,
        i18n,
    } = registration;
    let terminal_sessions = terminal_sessions_ctx.sessions;
    // Keyboard toggles would otherwise resize the program, which redraws its whole screen.
    let fit_rows = move || {
        software_keyboard
            .showing
            .get_untracked()
            .map_or(TerminalFitRows::Fill, TerminalFitRows::Keep)
    };

    let resize_window = web_sys::window().ok_or(TerminalMountError::MissingWindow)?;
    // The short edge keeps landscape phones eligible for the same size priority.
    let phone = resize_window
        .match_media(
            "(pointer: coarse) and (max-width: 767px), (pointer: coarse) and (max-height: 767px)",
        )
        .ok()
        .flatten()
        .is_some_and(|media| media.matches());
    let grid_font_size = configuration.font_size;
    // A hidden host cannot fit, so it starts at the grid the visible terminal measured.
    let renderer: Rc<dyn TerminalRenderer> = Rc::from(create_terminal_renderer(
        configuration,
        terminal_sessions_ctx.terminal_grid_dimensions_untracked(grid_font_size),
    ));
    let dimensions_sent = Rc::new(Cell::new(None));
    let resize_burst_active = Rc::new(Cell::new(false));
    let dimension_sync = Rc::new(TerminalDimensionSync {
        terminal_sessions: terminal_sessions_ctx,
        generation,
        renderer: Rc::clone(&renderer),
        connection: OnceCell::new(),
        dimensions_sent: Rc::clone(&dimensions_sent),
        resize_burst_active: Rc::clone(&resize_burst_active),
    });
    {
        let dimension_sync = Rc::clone(&dimension_sync);
        renderer.on_fit(Rc::new(move |columns, rows| {
            if let Ok(dimensions) = terminal_dimensions(columns, rows) {
                terminal_sessions_ctx.publish_terminal_grid(TerminalGrid {
                    font_size: grid_font_size,
                    dimensions,
                });
            }
            dimension_sync.sync();
        }));
    }
    renderer.mount(host_element, fit_rows());

    let frame_session_name = session_name.clone();
    let ended_received = Rc::new(Cell::new(false));
    let frame_ended_received = Rc::clone(&ended_received);

    let frame_renderer = Rc::clone(&renderer);
    let received_stream = Cell::new(false);
    // Each stream starts a new compression history.
    let decoder = Rc::new(RefCell::new(TerminalServerFrameDecoder::default()));
    let open_decoder = Rc::clone(&decoder);
    let frame_handler = Box::new(
        move |connection: &TerminalConnectionHandle, encoded: Bytes| {
            let Ok(frame) = decoder.borrow_mut().decode(encoded) else {
                // An updated server speaks a contract this page may not know.
                request_wire_contract_check();
                connection.close_protocol();
                return;
            };
            let ready = connection.state() == ConnState::Connected;
            match frame {
                TerminalServerFrame::Hello {
                    reconnect_policy,
                    stream_state,
                    ..
                } if !ready => {
                    if received_stream.replace(true) && stream_state == TerminalStreamState::Fresh {
                        frame_renderer.start_fresh_stream();
                    } else {
                        frame_renderer.hold_repaint();
                    }
                    connection.set_automatic_reconnect(matches!(
                        reconnect_policy,
                        TerminalReconnectPolicy::Automatic
                    ));
                    connection.accept_handshake();
                    connection.reconcile_renderer();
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
                TerminalServerFrame::Resize(dimensions) => frame_renderer.follow_grid(dimensions),
                TerminalServerFrame::Output(data) => {
                    frame_renderer.write(data.as_bytes());
                }
                TerminalServerFrame::RecentFiles(recent_files) => {
                    record_recent_files(
                        terminal_sessions,
                        &frame_session_name,
                        generation,
                        recent_files,
                    );
                }
                TerminalServerFrame::ResumeProbeAck(nonce) => {
                    connection.acknowledge_resume_probe(nonce);
                }
                TerminalServerFrame::Ended => {
                    connection.set_automatic_reconnect(false);
                    frame_ended_received.set(true);
                }
                TerminalServerFrame::Attached(attached) => {
                    terminal_sessions.update(|sessions| {
                        sessions.set_attached(&frame_session_name, generation, attached);
                    });
                }
            }
        },
    ) as Box<dyn Fn(&TerminalConnectionHandle, Bytes)>;

    let open_renderer = Rc::clone(&renderer);
    let open_session_name = session_name.clone();
    let open_client = client.clone();
    let open_foreground = foreground.clone();
    let view_sent = Rc::new(Cell::new(TerminalView::Shown));
    let view_open = Rc::clone(&view_sent);
    let open_request = Box::new(move || {
        let (columns, rows) = open_renderer.preferred_dimensions();
        let dimensions = terminal_dimensions(columns, rows).unwrap_or_default();
        dimensions_sent.set(Some(dimensions));
        let visibility = terminal_view(
            open_foreground.is_visible_untracked(),
            terminal_sessions_ctx.is_generation_active_untracked(generation),
        )
        .visibility();
        // A hello cannot withhold output, so a page hidden meanwhile says so once connected.
        view_open.set(visibility.into());
        // The stream opens at once, on the box the route leads to now, which names its own
        // sessions with no host.
        let session = open_client
            .gateway_machine()
            .relative_session(&open_session_name);
        let held_recent_files = terminal_sessions.with_untracked(|sessions| {
            // An empty list costs less to resend than naming it.
            sessions
                .find(&open_session_name)
                .filter(|open| !open.recent_files.is_empty())
                .map(|open| recent_files_fingerprint(&open.recent_files))
        });
        pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
            resize_notifications: true,
            phone,
            target: TerminalTarget::Named(session),
            dimensions,
            visibility,
            output_cadence: network_saving.terminal_output_cadence_untracked(),
            held_recent_files,
        }))
    });
    let visibility_foreground = foreground.clone();

    let state_session_name = session_name.clone();
    let connection_state = terminal_session_state.connection;
    let state_ended_handler = on_ended;
    let resume_renderer = Rc::clone(&renderer);
    let resume_handler = Box::new(move |connection: &TerminalConnectionHandle| {
        if !terminal_sessions_ctx.is_generation_active_untracked(generation)
            || !browser_is_visible()
            || connection.state() != ConnState::Connected
        {
            return;
        }
        resume_renderer.fit(fit_rows());
    }) as Box<dyn Fn(&TerminalConnectionHandle)>;
    let connection = TerminalConnection::start(TerminalConnectionConfig {
        client,
        foreground,
        open_request,
        resume_strategy: ResumeStrategy::Probe,
        // Every server that opens terminal streams keeps a named session's terminal across its
        // streams, so a stream lost before its hello is reattached.
        reconnect_policy_initial: TerminalReconnectPolicy::Automatic,
        on_frame: frame_handler,
        on_open: Box::new(move |_| {
            open_decoder.replace(TerminalServerFrameDecoder::default());
        }),
        on_resume: resume_handler,
        resume_eligibility: Box::new(move || {
            terminal_sessions_ctx.is_generation_active_untracked(generation)
        }),
        on_state: Box::new(move |state| {
            handle_connection_state(
                state,
                &ended_received,
                &state_ended_handler,
                connection_state,
                terminal_sessions,
                &state_session_name,
                generation,
            );
        }),
        on_held_input_notice: Box::new(move |notice| {
            toasts.warning(held_input_notice_message(
                i18n.get_locale_untracked(),
                notice,
            ));
        }),
        on_open_failed: Box::new(|failure| {
            crate::shared::client_events::record(ClientEventKind::TerminalOpenFailed {
                stage: failure.stage,
                after: failure.after,
            });
        }),
    });

    {
        // The byte sink follows socket replacement, so input survives reconnects and resume.
        let send_input = connection.input_sink();
        let armed_modifier = terminal_sessions_ctx.armed_modifier;
        let replies = connection.clone();
        renderer.on_input(
            Box::new(move |input| {
                handle_terminal_input(
                    input,
                    terminal_sessions_ctx,
                    generation,
                    connection_state,
                    armed_modifier,
                    &send_input,
                );
            }),
            Box::new(move |text| {
                if replies.state() == ConnState::Connected
                    && terminal_sessions_ctx.is_generation_active_untracked(generation)
                    && let Ok(data) = TerminalData::try_new(text)
                {
                    replies.send_frame(&TerminalClientFrame::AutomaticInput(data));
                }
            }),
        );
    }

    let _ = dimension_sync.connection.set(connection.clone());

    // Keyboard animation emits resize events every frame, while fit performs synchronous layout.
    // Fit once at burst start to keep the cursor visible, then once after the burst to avoid WebKit
    // jank.
    let resize_renderer = Rc::clone(&renderer);
    let fit_now: Rc<dyn Fn()> = Rc::new(move || {
        if !terminal_sessions_ctx.is_generation_active_untracked(generation)
            || !browser_is_visible()
        {
            return;
        }
        resize_renderer.fit(fit_rows());
    });
    let selection_layout_changed = terminal_sessions_ctx.selection_layout_changed;
    renderer.on_selection_layout_change(Rc::new(move || {
        if terminal_sessions_ctx.is_generation_active_untracked(generation) {
            selection_layout_changed.notify();
        }
    }));
    let fit_trailing = Rc::clone(&fit_now);
    let in_burst_trailing = Rc::clone(&resize_burst_active);
    let do_fit = Closure::<dyn FnMut()>::new(move || {
        in_burst_trailing.set(false);
        (fit_trailing)();
    });
    let pending_fit: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));
    let debounce_window = resize_window.clone();
    let pending_debounce = Rc::clone(&pending_fit);
    let fit_leading = Rc::clone(&fit_now);
    let in_burst = resize_burst_active;
    let fit_resized: Rc<dyn Fn()> = Rc::new(move || {
        if !in_burst.get() {
            in_burst.set(true);
            (fit_leading)();
        }
        if let Some(handle) = pending_debounce.take() {
            debounce_window.clear_timeout_with_handle(handle);
        }
        if let Ok(handle) = debounce_window.set_timeout_with_callback_and_timeout_and_arguments_0(
            do_fit.as_ref().unchecked_ref(),
            RESIZE_SETTLE_MS,
        ) {
            pending_debounce.set(Some(handle));
        }
    });
    let resize_fit = Rc::clone(&fit_resized);
    let resize_callback =
        Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| resize_fit());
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
    let layout_renderer = Rc::clone(&renderer);
    let layout_host = host_element.clone();
    let grid_layout = Rc::new(move || grid_layout(&layout_host, layout_renderer.as_ref()))
        as Rc<dyn Fn() -> Option<TerminalGridLayout>>;
    let screen_row_renderer = Rc::clone(&renderer);
    let screen_row = Rc::new(move |buffer_row| screen_row_renderer.screen_row(buffer_row))
        as Rc<dyn Fn(u32) -> Option<TerminalScreenRow>>;
    let selection_renderer = Rc::clone(&renderer);
    let select = Rc::new(move |endpoints| selection_renderer.select(endpoints))
        as Rc<dyn Fn(TerminalSelectionEndpoints)>;
    let selection_range_renderer = Rc::clone(&renderer);
    let selection_range = Rc::new(move || selection_range_renderer.selection_range());
    let selection_text_renderer = Rc::clone(&renderer);
    let selection_text =
        Rc::new(move || selection_text_renderer.selection_text()) as Rc<dyn Fn() -> String>;
    let clear_selection_renderer = Rc::clone(&renderer);
    let clear_selection =
        Rc::new(move || clear_selection_renderer.clear_selection()) as Rc<dyn Fn()>;
    let guarded_send = {
        let send = connection.input_sink();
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
    let show_connection = connection.clone();
    let show = Rc::new(move |attached| {
        if terminal_sessions_ctx.is_generation_active_untracked(generation)
            && connection_state.get_untracked() == ConnState::Connected
        {
            show_connection.send_frame(&TerminalClientFrame::Show(attached));
        }
    }) as Rc<dyn Fn(AttachedTerminal)>;
    let mounted_capabilities = MountedTerminalCapabilities {
        send: Rc::clone(&guarded_send),
        show,
        focus,
        blur,
        paste,
        begin_wheel_gesture: wheel_gesture_factory(
            Rc::clone(&renderer),
            guarded_send,
            wheel_gesture_is_active,
        ),
        grid_layout,
        screen_row,
        select,
        selection_range,
        selection_text,
        clear_selection,
        resume: Rc::new(move || resume_connection.resume_if_pending()),
        refit: Rc::clone(&fit_now),
        retry: Rc::new(move || retry_connection.retry()),
    };
    terminal_sessions_ctx.register_mounted_capabilities(generation, mounted_capabilities);

    let visibility_connection = connection.clone();
    let demand_connection = connection.clone();
    let stream_preferences_owner = Owner::new();
    stream_preferences_owner.with(|| {
        Effect::new(move |_| {
            terminal_sessions_ctx.is_generation_active(generation);
            demand_connection.reconcile_visibility();
        });
        // A keyboard measured late, after its viewport resize events, still refits the rows.
        Effect::new(
            move |showing_before: Option<Option<SoftwareKeyboardShowing>>| {
                let showing = software_keyboard.showing.get();
                if showing_before.is_some_and(|before| before != showing) {
                    fit_resized();
                }
                showing
            },
        );
        Effect::new(move |_| {
            let view = terminal_view(
                visibility_foreground.is_visible(),
                terminal_sessions_ctx.is_generation_active(generation),
            );
            if connection_state.get() == ConnState::Connected && view_sent.get() != view {
                view_sent.set(view);
                visibility_connection.send_frame(&TerminalClientFrame::Visibility(view));
            }
        });
    });

    // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
    let wrapped_renderer = SendWrapper::new(renderer);
    let wrapped_connection = SendWrapper::new(connection);
    let wrapped_resize_window = SendWrapper::new(resize_window);
    let wrapped_visual_viewport = SendWrapper::new(visual_viewport);
    let wrapped_resize_callback = SendWrapper::new(resize_callback);
    let wrapped_pending_fit = SendWrapper::new(pending_fit);
    Ok(Box::new(move || {
        stream_preferences_owner.cleanup();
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
    use mimux_models::{HostSession, SessionName};
    use mimux_transport::{
        client::{ConnFailure, ConnState},
        limits::ReconnectAttempt,
    };

    use super::{
        SessionReach, TerminalFailure, TerminalSessions, accepts_terminal_input,
        update_session_connection,
    };

    #[test]
    fn a_failed_connection_counts_tries_only_when_it_spent_them() {
        let name = HostSession::local(SessionName::try_new("work".to_owned()).unwrap());
        let last_attempt = ConnState::Reconnecting {
            attempt: ReconnectAttempt::Fifth,
        };
        for (before, failed, reach, failure) in [
            (
                ConnState::Connected,
                ConnFailure::Final,
                SessionReach::Opened,
                TerminalFailure::ConnectionLost,
            ),
            (
                last_attempt,
                ConnFailure::Final,
                SessionReach::Opened,
                TerminalFailure::ConnectionLost,
            ),
            (
                last_attempt,
                ConnFailure::AttemptsSpent,
                SessionReach::Opened,
                TerminalFailure::RetryExhausted,
            ),
            (
                last_attempt,
                ConnFailure::AttemptsSpent,
                SessionReach::Unanswered,
                TerminalFailure::RetryExhausted,
            ),
            (
                last_attempt,
                ConnFailure::AttemptsSpent,
                SessionReach::Blocked,
                TerminalFailure::TerminalsUnreachable,
            ),
            (
                ConnState::Connecting,
                ConnFailure::Final,
                SessionReach::Unsupported,
                TerminalFailure::WebTransportMissing,
            ),
        ] {
            let mut sessions = TerminalSessions::default();
            sessions.open(name.clone()).unwrap();
            let generation = sessions.find(&name).unwrap().generation;

            update_session_connection(&mut sessions, &name, generation, before, reach);
            let state = ConnState::Failed(failed);
            update_session_connection(&mut sessions, &name, generation, state, reach);

            assert_eq!(
                sessions.find(&name).unwrap().failure,
                Some(failure),
                "{before:?} then {failed:?}, {reach:?}"
            );
        }
    }

    #[test]
    fn terminal_input_is_taken_while_connecting_or_reconnecting() {
        assert!(accepts_terminal_input(ConnState::Connecting));
        assert!(accepts_terminal_input(ConnState::Connected));
        assert!(accepts_terminal_input(ConnState::Reconnecting {
            attempt: ReconnectAttempt::Second,
        }));
        assert!(!accepts_terminal_input(ConnState::Paused));
        assert!(!accepts_terminal_input(ConnState::Failed(
            ConnFailure::Final
        )));
    }
}
