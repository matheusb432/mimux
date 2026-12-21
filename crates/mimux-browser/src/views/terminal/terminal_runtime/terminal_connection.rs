//! Browser adapter for the pure terminal connection state machine.
//!
//! It owns the current WebTransport stream, one reconnect timer, one release timer that detaches
//! the stream after it stays out of view, and a foreground subscription.
//! Browser closures hold weak references so [`TerminalConnection::shutdown`] can release the entire
//! driver.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use bytes::Bytes;
use mimux_client::MimuxClient;
use mimux_models::connections::client_event::TerminalOpenStage;
use mimux_transport::{
    Millis,
    client::{
        ConnCore, ConnEffect, ConnInput, ConnState, ConnectionDeadline, InputRoute, ResumeStrategy,
    },
    held_input::{HeldInput, HeldInputNotice, HeldInputRelease, HoldOutcome},
    pause::{StreamDemand, StreamVisibility},
};
use mimux_wire::{
    pb,
    terminal::{
        TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData, TerminalDataError,
        TerminalReconnectPolicy, encode_terminal_client_frame,
    },
};
use num_traits::ToPrimitive as _;
use wasm_bindgen::{JsCast, prelude::Closure};

use crate::shared::{
    foreground::{ForegroundContext, ForegroundEvent, ForegroundSubscription, now_ms},
    streaming::{
        BrowserStream, StreamConnectionAttempt, StreamOpenError, StreamOpener, StreamSender,
        retry_session_soon, session_opened, stream_connection, stream_hold::held_streams_released,
    },
};

type TickClosure = Closure<dyn FnMut()>;
const RENDERER_RESUME_LAYOUT_SETTLE_MS: i32 = 120;

/// Sends bytes through the current stream, including after reconnection.
pub type TerminalBinarySink = Rc<dyn Fn(&[u8])>;
/// Builds the stream's opening request when each stream starts opening.
pub type TerminalOpenRequest = Box<dyn Fn() -> pb::stream_open::Request>;
/// Handles an inbound frame after liveness has been refreshed.
pub type TerminalFrameHandler = Box<dyn Fn(&TerminalConnectionHandle, Bytes)>;
/// Runs after each stream opens.
pub type TerminalOpenHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reconciles browser renderer state after page resume layout settles.
pub type TerminalResumeHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reports whether this connection's terminal is the session in view, so it can resume and keeps
/// its stream.
pub type TerminalResumeEligibility = Box<dyn Fn() -> bool>;
/// Observes connection-state changes.
pub type ConnectionStateHandler = Box<dyn Fn(ConnState)>;
/// Tells the user that input typed while the stream could not take it stopped being kept.
pub type HeldInputNoticeHandler = Box<dyn Fn(HeldInputNotice)>;
/// Observes each attempt to open a stream that failed.
pub type OpenFailureHandler = Box<dyn Fn(TerminalOpenFailure)>;

/// An attempt to open a stream that failed: where, and how long after it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalOpenFailure {
    pub stage: TerminalOpenStage,
    pub after: Duration,
}

/// The stream attempt in progress, until it is accepted or fails.
#[derive(Clone, Copy)]
struct OpenAttempt {
    started_at: Millis,
    request_sent: bool,
}

/// Terminal-specific behavior supplied to the connection driver.
struct TerminalConnectionHandlers {
    client: MimuxClient,
    open_request: TerminalOpenRequest,
    reconnect_policy_initial: TerminalReconnectPolicy,
    on_frame: TerminalFrameHandler,
    on_open: TerminalOpenHandler,
    on_resume: TerminalResumeHandler,
    resume_eligibility: TerminalResumeEligibility,
    on_state: ConnectionStateHandler,
    on_held_input_notice: HeldInputNoticeHandler,
    on_open_failed: OpenFailureHandler,
}

struct TerminalConnectionInner {
    core: RefCell<ConnCore>,
    stream: RefCell<Option<StreamSender>>,
    stream_abort: RefCell<Option<futures_util::future::AbortHandle>>,
    stream_connection: RefCell<Option<StreamConnectionAttempt>>,
    /// Names this connection's streams to the shared session across its attempts.
    opener: StreamOpener,
    open_attempt: Cell<Option<OpenAttempt>>,
    /// Follows the shared session's opens, which reopen a stream waiting for one.
    session_open_follower: RefCell<Option<futures_util::future::AbortHandle>>,
    generation: Cell<u64>,
    timer: Cell<Option<i32>>,
    renderer_resume_timer: Cell<Option<i32>>,
    /// Wall-clock visibility, since Apple's monotonic clock stops while the device sleeps.
    visibility: Cell<StreamVisibility>,
    release_timer: Cell<Option<i32>>,
    browser_resume_pending: Cell<bool>,
    /// Input typed while the stream cannot take it, until it attaches or answers its probe.
    held_input: RefCell<HeldInput>,
    /// Set during shutdown so late browser events cannot reconnect.
    suspended: Cell<bool>,
    handlers: TerminalConnectionHandlers,
    timeout_callback: RefCell<Option<TickClosure>>,
    renderer_resume_callback: RefCell<Option<TickClosure>>,
    release_callback: RefCell<Option<TickClosure>>,
    foreground: ForegroundContext,
    foreground_subscription: RefCell<Option<ForegroundSubscription>>,
}

/// Lets hooks send control frames without owning the stream.
pub struct TerminalConnectionHandle {
    connection: Rc<TerminalConnectionInner>,
}

impl TerminalConnectionHandle {
    pub fn reconcile_renderer(&self) {
        schedule_renderer_resume(&self.connection);
    }

    pub fn send_encoded_frame(&self, encoded: &[u8]) {
        send_encoded_frame(&self.connection, encoded);
    }

    /// Marks the terminal handshake as accepted by the server.
    pub fn accept_handshake(&self) {
        self.connection.open_attempt.set(None);
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::HandshakeAccepted);
        release_held_input(&self.connection);
    }

    pub fn acknowledge_resume_probe(&self, nonce: u64) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::ResumeProbeAcknowledged {
                nonce,
                now: now_ms(),
            });
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.connection.core.borrow().state()
    }

    /// Closes the current stream with a protocol error.
    pub fn close_protocol(&self) {
        close_stream(&self.connection);
    }

    /// Enables or disables reconnect after the current stream closes.
    pub fn set_automatic_reconnect(&self, enabled: bool) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::AutomaticReconnectChanged(enabled));
    }

    /// Marks the current open attempt as rejected by the server.
    pub fn reject(&self) {
        self.connection.open_attempt.set(None);
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::Rejected);
    }
}

/// A cloneable handle to one connection lifecycle.
#[derive(Clone)]
pub struct TerminalConnection {
    connection: Rc<TerminalConnectionInner>,
}

/// Configuration for [`TerminalConnection::start`].
pub struct TerminalConnectionConfig {
    pub client: MimuxClient,
    pub foreground: ForegroundContext,
    pub open_request: TerminalOpenRequest,
    pub resume_strategy: ResumeStrategy,
    pub reconnect_policy_initial: TerminalReconnectPolicy,
    pub on_frame: TerminalFrameHandler,
    pub on_open: TerminalOpenHandler,
    pub on_resume: TerminalResumeHandler,
    pub resume_eligibility: TerminalResumeEligibility,
    pub on_state: ConnectionStateHandler,
    pub on_held_input_notice: HeldInputNoticeHandler,
    pub on_open_failed: OpenFailureHandler,
}

fn start_connection_attempt(
    core: &mut ConnCore,
    input: ConnInput,
    policy: TerminalReconnectPolicy,
) {
    debug_assert!(matches!(input, ConnInput::Connect(_) | ConnInput::Retry(_)));
    core.handle_input(input);
    // A terminal's server hello owns reconnect policy. Until it arrives, the caller's initial
    // policy governs a loss after the open request went out, since reconnecting could silently
    // replace a connection-owned terminal, such as a picker's, whose handshake was lost in transit.
    core.handle_input(ConnInput::AutomaticReconnectChanged(
        policy == TerminalReconnectPolicy::Automatic,
    ));
}

impl TerminalConnection {
    /// Subscribes to foreground events and opens the first stream once the terminal is shown.
    #[must_use]
    pub fn start(config: TerminalConnectionConfig) -> Self {
        let TerminalConnectionConfig {
            client,
            foreground,
            open_request,
            resume_strategy,
            reconnect_policy_initial,
            on_frame,
            on_open,
            on_resume,
            resume_eligibility,
            on_state,
            on_held_input_notice,
            on_open_failed,
        } = config;

        let visibility_since = wall_clock_ms();
        let visibility = StreamVisibility::new(
            resume_eligibility(),
            foreground.is_visible_untracked(),
            visibility_since,
        );
        let mut core = ConnCore::new(jitter_seed(), resume_strategy);
        // A terminal out of view, such as every tab but the one shown when the page starts, opens
        // its first stream once shown.
        core.handle_input(ConnInput::DemandChanged(
            visibility.demand(visibility_since),
            now_ms(),
        ));
        start_connection_attempt(
            &mut core,
            ConnInput::Connect(now_ms()),
            reconnect_policy_initial,
        );
        let connection = Rc::new(TerminalConnectionInner {
            core: RefCell::new(core),
            stream: RefCell::new(None),
            stream_abort: RefCell::new(None),
            stream_connection: RefCell::new(None),
            opener: StreamOpener::new(),
            open_attempt: Cell::new(None),
            session_open_follower: RefCell::new(None),
            generation: Cell::new(0),
            timer: Cell::new(None),
            renderer_resume_timer: Cell::new(None),
            visibility: Cell::new(visibility),
            release_timer: Cell::new(None),
            browser_resume_pending: Cell::new(!foreground.is_visible_untracked()),
            held_input: RefCell::new(HeldInput::default()),
            suspended: Cell::new(false),
            handlers: TerminalConnectionHandlers {
                client,
                open_request,
                reconnect_policy_initial,
                on_frame,
                on_open,
                on_resume,
                resume_eligibility,
                on_state,
                on_held_input_notice,
                on_open_failed,
            },
            timeout_callback: RefCell::new(None),
            renderer_resume_callback: RefCell::new(None),
            release_callback: RefCell::new(None),
            foreground,
            foreground_subscription: RefCell::new(None),
        });

        install_callbacks(&connection);
        subscribe_foreground(&connection);
        follow_session_opens(&connection);

        // The core produced its initial effects before browser callbacks were installed.
        apply_pending_effects(&connection);
        reconcile_demand(&connection);

        Self { connection }
    }

    /// Encodes terminal input on the current stream across reconnections.
    #[must_use]
    pub fn input_sink(&self) -> TerminalBinarySink {
        let connection = Rc::clone(&self.connection);
        Rc::new(move |bytes: &[u8]| send_input(&connection, bytes))
    }

    /// Sends an already encoded protocol frame without wrapping it as terminal input.
    pub fn send_encoded_frame(&self, encoded: &[u8]) {
        send_encoded_frame(&self.connection, encoded);
    }

    /// Sends a validated client frame on the current stream.
    pub fn send_frame(&self, frame: &TerminalClientFrame) {
        send_frame(&self.connection, frame);
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.connection.core.borrow().state()
    }

    /// Starts a fresh bounded reconnect cycle, letting a backing-off shared session try at once.
    pub fn retry(&self) {
        retry_session_soon();
        clear_timer(&self.connection);
        start_connection_attempt(
            &mut self.connection.core.borrow_mut(),
            ConnInput::Retry(now_ms()),
            self.connection.handlers.reconnect_policy_initial,
        );
        apply_pending_effects(&self.connection);
    }

    /// Resumes a connection deferred while its terminal was not active.
    pub fn resume_if_pending(&self) {
        resume_browser_connection_if_eligible(&self.connection);
    }

    /// Applies a change to whether this terminal is the session in view.
    pub fn reconcile_visibility(&self) {
        reconcile_demand(&self.connection);
    }

    /// Removes listeners and timers, closes the stream, and releases callbacks.
    pub fn shutdown(&self) {
        self.connection.suspended.set(true);
        clear_timer(&self.connection);
        clear_renderer_resume_timer(&self.connection);
        clear_window_timeout(&self.connection.release_timer);
        self.connection.foreground_subscription.borrow_mut().take();
        if let Some(follower) = self.connection.session_open_follower.borrow_mut().take() {
            follower.abort();
        }
        detach_and_close(&self.connection);
        // All browser references are detached before callback storage is dropped.
        self.connection.timeout_callback.borrow_mut().take();
        self.connection.renderer_resume_callback.borrow_mut().take();
        self.connection.release_callback.borrow_mut().take();
    }
}

/// Executes core effects until the core reports its next deadline state.
fn apply_pending_effects(connection: &Rc<TerminalConnectionInner>) {
    loop {
        let effect = connection.core.borrow_mut().poll_effect();
        match effect {
            ConnEffect::OpenSocket => open_stream(connection),
            ConnEffect::CloseSocket => {
                detach_and_close(connection);
            }
            ConnEffect::RecoverTransport => {
                let attempt = connection.stream_connection.borrow().clone();
                if let Some(attempt) = attempt {
                    let stage = match connection.open_attempt.get() {
                        Some(OpenAttempt {
                            request_sent: true, ..
                        }) => TerminalOpenStage::Hello,
                        _ if attempt.is_session_opening() => TerminalOpenStage::Session,
                        _ => TerminalOpenStage::Stream,
                    };
                    report_open_failure(connection, stage);
                    attempt.report_stream_unanswered();
                }
            }
            ConnEffect::ResumeProbeUnanswered => {
                if let Some(attempt) = connection.stream_connection.borrow().as_ref() {
                    attempt.recover_if_silent_since_return();
                }
            }
            ConnEffect::SendResumeProbe(nonce) => {
                send_frame(connection, &TerminalClientFrame::ResumeProbe(nonce));
            }
            ConnEffect::ResumeVerified => release_held_input(connection),
            ConnEffect::ReconcileRendererAfterResume => {
                schedule_renderer_resume(connection);
            }
            ConnEffect::StateChanged(state) => {
                if matches!(state, ConnState::Failed(_)) {
                    connection.held_input.borrow_mut().discard();
                }
                (connection.handlers.on_state)(state);
            }
            ConnEffect::Deadline(deadline) => {
                set_connection_timer(connection, deadline);
                return;
            }
        }
    }
}

/// Cancels the previous reader before opening its replacement, once streams may open.
fn open_stream(connection: &Rc<TerminalConnectionInner>) {
    detach_and_close(connection);
    match held_streams_released() {
        Some(released) => open_stream_once_released(connection, released),
        None => start_stream(connection),
    }
}

fn open_stream_once_released(
    connection: &Rc<TerminalConnectionInner>,
    released: impl Future<Output = ()> + 'static,
) {
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::OpeningHeld);
    let generation = connection.generation.get();
    let weak = Rc::downgrade(connection);
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    *connection.stream_abort.borrow_mut() = Some(abort);
    wasm_bindgen_futures::spawn_local(async move {
        let released = futures_util::future::Abortable::new(released, registration).await;
        if released.is_ok()
            && let Some(connection) = current_connection(&weak, generation)
        {
            connection
                .core
                .borrow_mut()
                .handle_input(ConnInput::OpeningReleased(now_ms()));
            start_stream(&connection);
            apply_pending_effects(&connection);
        }
    });
}

fn start_stream(connection: &Rc<TerminalConnectionInner>) {
    let generation = connection.generation.get();
    let weak = Rc::downgrade(connection);
    connection.open_attempt.set(Some(OpenAttempt {
        started_at: now_ms(),
        request_sent: false,
    }));
    let attempt = stream_connection(connection.handlers.client.clone(), connection.opener);
    *connection.stream_connection.borrow_mut() = Some(attempt.clone());
    let request = (connection.handlers.open_request)();
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    *connection.stream_abort.borrow_mut() = Some(abort);
    wasm_bindgen_futures::spawn_local(async move {
        let _ = futures_util::future::Abortable::new(
            run_stream(weak, generation, attempt, request),
            registration,
        )
        .await;
    });
}

async fn run_stream(
    weak: Weak<TerminalConnectionInner>,
    generation: u64,
    attempt: StreamConnectionAttempt,
    request: pb::stream_open::Request,
) {
    match BrowserStream::open(attempt, request).await {
        Ok(mut stream) => {
            if let Some(connection) = current_connection(&weak, generation) {
                if let Some(open_attempt) = connection.open_attempt.get() {
                    connection.open_attempt.set(Some(OpenAttempt {
                        request_sent: true,
                        ..open_attempt
                    }));
                }
                connection
                    .core
                    .borrow_mut()
                    .handle_input(ConnInput::OpenRequestSent);
            }
            consume_stream(&weak, generation, &mut stream).await;
            if let Some(connection) = current_connection(&weak, generation) {
                report_open_failure(&connection, TerminalOpenStage::Hello);
            }
        }
        Err(StreamOpenError::Unsupported) => {
            if let Some(connection) = current_connection(&weak, generation) {
                report_open_failure(&connection, TerminalOpenStage::Session);
                connection
                    .core
                    .borrow_mut()
                    .handle_input(ConnInput::Rejected);
                apply_pending_effects(&connection);
            }
            return;
        }
        Err(StreamOpenError::Refused { retry_at }) => {
            if let Some(connection) = current_connection(&weak, generation) {
                connection
                    .core
                    .borrow_mut()
                    .handle_input(ConnInput::OpenRefused {
                        now: now_ms(),
                        retry_at,
                    });
                apply_pending_effects(&connection);
            }
            return;
        }
        Err(StreamOpenError::Session(_)) => {
            if let Some(connection) = current_connection(&weak, generation) {
                report_open_failure(&connection, TerminalOpenStage::Session);
            }
        }
        Err(StreamOpenError::Stream(_)) => {
            if let Some(connection) = current_connection(&weak, generation) {
                report_open_failure(&connection, TerminalOpenStage::Stream);
            }
        }
    }
    if let Some(connection) = current_connection(&weak, generation) {
        connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::SocketClosed(now_ms()));
        apply_pending_effects(&connection);
    }
}

/// Reports the attempt in progress as failed at `stage`, once.
fn report_open_failure(connection: &TerminalConnectionInner, stage: TerminalOpenStage) {
    let Some(attempt) = connection.open_attempt.take() else {
        return;
    };
    (connection.handlers.on_open_failed)(TerminalOpenFailure {
        stage,
        after: Duration::from_millis(now_ms().saturating_sub(attempt.started_at)),
    });
}

async fn consume_stream(
    weak: &Weak<TerminalConnectionInner>,
    generation: u64,
    stream: &mut BrowserStream,
) {
    let Some(connection) = current_connection(weak, generation) else {
        return;
    };
    *connection.stream.borrow_mut() = Some(stream.sender.clone());
    (connection.handlers.on_open)(&TerminalConnectionHandle {
        connection: connection.clone(),
    });
    apply_pending_effects(&connection);
    drop(connection);
    while let Ok(Some(bytes)) = stream.next().await {
        let Some(connection) = current_connection(weak, generation) else {
            return;
        };
        (connection.handlers.on_frame)(
            &TerminalConnectionHandle {
                connection: connection.clone(),
            },
            bytes,
        );
        apply_pending_effects(&connection);
    }
}

fn current_connection(
    weak: &Weak<TerminalConnectionInner>,
    generation: u64,
) -> Option<Rc<TerminalConnectionInner>> {
    weak.upgrade().filter(|connection| {
        !connection.suspended.get() && connection.generation.get() == generation
    })
}

fn set_connection_timer(connection: &Rc<TerminalConnectionInner>, deadline: ConnectionDeadline) {
    clear_timer(connection);
    if !connection.foreground.is_visible_untracked() {
        return;
    }
    let ConnectionDeadline::At(deadline) = deadline else {
        return;
    };
    let Some(window) = web_sys::window() else {
        return;
    };
    let delay_ms = i32::try_from(deadline.saturating_sub(now_ms())).unwrap_or(i32::MAX);
    if let Some(callback) = connection.timeout_callback.borrow().as_ref()
        && let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            delay_ms,
        )
    {
        connection.timer.set(Some(handle));
    }
}

fn clear_window_timeout(timer: &Cell<Option<i32>>) {
    if let Some(handle) = timer.take()
        && let Some(window) = web_sys::window()
    {
        window.clear_timeout_with_handle(handle);
    }
}

fn clear_timer(connection: &TerminalConnectionInner) {
    clear_window_timeout(&connection.timer);
}

fn schedule_renderer_resume(connection: &Rc<TerminalConnectionInner>) {
    clear_renderer_resume_timer(connection);
    let Some(window) = web_sys::window() else {
        reconcile_renderer_after_resume(connection);
        return;
    };
    let renderer_resume_callback = connection.renderer_resume_callback.borrow();
    let Some(callback) = renderer_resume_callback.as_ref() else {
        return;
    };
    match window.set_timeout_with_callback_and_timeout_and_arguments_0(
        callback.as_ref().unchecked_ref(),
        RENDERER_RESUME_LAYOUT_SETTLE_MS,
    ) {
        Ok(handle) => connection.renderer_resume_timer.set(Some(handle)),
        Err(_) => reconcile_renderer_after_resume(connection),
    }
}

fn clear_renderer_resume_timer(connection: &TerminalConnectionInner) {
    clear_window_timeout(&connection.renderer_resume_timer);
}

fn reconcile_renderer_after_resume(connection: &Rc<TerminalConnectionInner>) {
    if connection.suspended.get() {
        return;
    }
    (connection.handlers.on_resume)(&TerminalConnectionHandle {
        connection: Rc::clone(connection),
    });
}

/// Invalidates the stream generation before cancelling its reader.
fn detach_and_close(connection: &TerminalConnectionInner) {
    connection
        .generation
        .set(connection.generation.get().wrapping_add(1));
    connection.stream.borrow_mut().take();
    connection.stream_connection.borrow_mut().take();
    connection.open_attempt.set(None);
    if let Some(abort) = connection.stream_abort.borrow_mut().take() {
        abort.abort();
    }
}

/// Sends input on the stream when it takes input, and holds it while the stream opens,
/// reconnects, or answers its probe.
fn send_input(connection: &Rc<TerminalConnectionInner>, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let route = connection.core.borrow().input_route();
    match route {
        InputRoute::Send => send_input_frames(connection, bytes),
        InputRoute::Hold => hold_input(connection, bytes),
        InputRoute::Discard => {}
    }
}

/// Queues `bytes` on the stream; what a stream that stopped taking frames did not queue is held
/// for its replacement, so no key goes out twice or is lost.
fn send_input_frames(connection: &Rc<TerminalConnectionInner>, bytes: &[u8]) {
    let mut queued = 0;
    for payload in input_payloads(bytes) {
        let Ok(data) = payload else {
            close_stream(connection);
            return;
        };
        let length = data.len();
        if !queue_frame(connection, &TerminalClientFrame::Input(data)) {
            hold_input(connection, &bytes[queued..]);
            close_stream(connection);
            return;
        }
        queued += length;
    }
}

fn hold_input(connection: &TerminalConnectionInner, bytes: &[u8]) {
    let outcome = connection
        .held_input
        .borrow_mut()
        .hold(bytes, wall_clock_ms());
    if let HoldOutcome::Refused {
        notice: Some(notice),
    } = outcome
    {
        (connection.handlers.on_held_input_notice)(notice);
    }
}

/// Splits input into frame payloads, since a paste can exceed one frame; the PTY reads the frames
/// as one byte stream.
fn input_payloads(bytes: &[u8]) -> impl Iterator<Item = Result<TerminalData, TerminalDataError>> {
    bytes
        .chunks(TERMINAL_DATA_BYTES_MAX)
        .map(|chunk| TerminalData::try_new(chunk.to_vec()))
}

/// Sends what was held once the stream takes input again.
fn release_held_input(connection: &Rc<TerminalConnectionInner>) {
    let release = connection.held_input.borrow_mut().release(wall_clock_ms());
    match release {
        HeldInputRelease::Send(bytes) => send_input_frames(connection, &bytes),
        HeldInputRelease::Dropped => {
            (connection.handlers.on_held_input_notice)(HeldInputNotice::Dropped);
        }
        HeldInputRelease::Nothing => {}
    }
}

fn send_frame(connection: &Rc<TerminalConnectionInner>, frame: &TerminalClientFrame) {
    let encoded = encode_terminal_client_frame(frame);
    send_encoded_frame(connection, &encoded);
}

/// Queues `frame` on the current stream, saying whether it did.
fn queue_frame(connection: &TerminalConnectionInner, frame: &TerminalClientFrame) -> bool {
    let encoded = encode_terminal_client_frame(frame);
    connection
        .stream
        .borrow()
        .as_ref()
        .is_some_and(|stream| stream.send(&encoded).is_ok())
}

fn send_encoded_frame(connection: &Rc<TerminalConnectionInner>, encoded: &[u8]) {
    let failed = connection
        .stream
        .borrow()
        .as_ref()
        .is_some_and(|stream| stream.send(encoded).is_err());
    if failed {
        close_stream(connection);
    }
}

fn close_stream(connection: &Rc<TerminalConnectionInner>) {
    detach_and_close(connection);
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::SocketClosed(now_ms()));
    apply_pending_effects(connection);
}

fn handle_timeout(weak_connection: &Weak<TerminalConnectionInner>) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    connection.timer.set(None);
    if connection.suspended.get() || !connection.foreground.is_visible_untracked() {
        return;
    }
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::Timeout(now_ms()));
    apply_pending_effects(&connection);
}

/// Detaches a stream that stayed out of view past its grace period, and stops reconnecting one
/// that is out of view.
fn reconcile_demand(connection: &Rc<TerminalConnectionInner>) {
    if connection.suspended.get() {
        return;
    }
    clear_window_timeout(&connection.release_timer);
    let now = wall_clock_ms();
    let mut visibility = connection.visibility.get();
    let shown_before = visibility.demand(now) == StreamDemand::Shown;
    visibility.set_tab_shown((connection.handlers.resume_eligibility)(), now);
    visibility.set_page_shown(connection.foreground.is_visible_untracked(), now);
    connection.visibility.set(visibility);
    let demand = visibility.demand(now);
    if demand == StreamDemand::Shown && !shown_before {
        // Showing a terminal admits a session that backs off at once, as a page return does.
        retry_session_soon();
    }
    let reopened = {
        let mut core = connection.core.borrow_mut();
        let stopped = matches!(core.state(), ConnState::Paused | ConnState::Failed(_));
        core.handle_input(ConnInput::DemandChanged(demand, now_ms()));
        stopped && core.state() == ConnState::Connecting
    };
    if reopened {
        // A fresh stream has nothing to verify after the page's return.
        connection.browser_resume_pending.set(false);
    }
    apply_pending_effects(connection);
    if demand == StreamDemand::Retained
        && let Some(release_at) = visibility.release_at()
    {
        set_release_timer(connection, release_at.saturating_sub(now));
    }
}

/// Unlike reconnect timers, this one runs while the page is hidden, which is when it matters.
fn set_release_timer(connection: &TerminalConnectionInner, delay_ms: Millis) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let delay_ms = i32::try_from(delay_ms).unwrap_or(i32::MAX);
    if let Some(callback) = connection.release_callback.borrow().as_ref()
        && let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            delay_ms,
        )
    {
        connection.release_timer.set(Some(handle));
    }
}

fn handle_release(weak_connection: &Weak<TerminalConnectionInner>) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    connection.release_timer.set(None);
    reconcile_demand(&connection);
}

fn wall_clock_ms() -> Millis {
    js_sys::Date::now().to_u64().unwrap_or(0)
}

fn handle_renderer_resume(weak_connection: &Weak<TerminalConnectionInner>) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    connection.renderer_resume_timer.set(None);
    reconcile_renderer_after_resume(&connection);
}

/// Timer callbacks borrow the driver weakly so shutdown releases it.
fn install_callbacks(connection: &Rc<TerminalConnectionInner>) {
    let weak_connection = Rc::downgrade(connection);
    let timeout_callback = TickClosure::new({
        let weak_connection = weak_connection.clone();
        move || {
            handle_timeout(&weak_connection);
        }
    });
    let renderer_resume_callback = TickClosure::new({
        let weak_connection = weak_connection.clone();
        move || {
            handle_renderer_resume(&weak_connection);
        }
    });
    let release_callback = TickClosure::new({
        let weak_connection = weak_connection.clone();
        move || {
            handle_release(&weak_connection);
        }
    });

    *connection.timeout_callback.borrow_mut() = Some(timeout_callback);
    *connection.renderer_resume_callback.borrow_mut() = Some(renderer_resume_callback);
    *connection.release_callback.borrow_mut() = Some(release_callback);
}

fn subscribe_foreground(connection: &Rc<TerminalConnectionInner>) {
    let weak_connection = Rc::downgrade(connection);
    let subscription = connection.foreground.subscribe(move |event| {
        let Some(connection) = weak_connection.upgrade() else {
            return;
        };
        if connection.suspended.get() {
            return;
        }
        connection.browser_resume_pending.set(true);
        match event {
            ForegroundEvent::Hidden => {
                clear_timer(&connection);
                clear_renderer_resume_timer(&connection);
            }
            ForegroundEvent::Resumed => {
                resume_browser_connection_if_eligible(&connection);
                apply_pending_effects(&connection);
            }
        }
        reconcile_demand(&connection);
    });
    *connection.foreground_subscription.borrow_mut() = Some(subscription);
}

/// Feeds each session the shared connection opens to the core until shutdown, so a shown stream
/// waiting to reconnect opens at once.
fn follow_session_opens(connection: &Rc<TerminalConnectionInner>) {
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    *connection.session_open_follower.borrow_mut() = Some(abort);
    let following = futures_util::future::Abortable::new(
        feed_session_opens(Rc::downgrade(connection)),
        registration,
    );
    wasm_bindgen_futures::spawn_local(async move {
        let _ = following.await;
    });
}

async fn feed_session_opens(weak_connection: Weak<TerminalConnectionInner>) {
    loop {
        session_opened().await;
        let Some(connection) = weak_connection.upgrade() else {
            return;
        };
        if connection.suspended.get() {
            return;
        }
        if connection.foreground.is_visible_untracked() {
            connection
                .core
                .borrow_mut()
                .handle_input(ConnInput::SessionOpened(now_ms()));
            apply_pending_effects(&connection);
        }
    }
}

fn resume_browser_connection_if_eligible(connection: &Rc<TerminalConnectionInner>) {
    if connection.suspended.get()
        || !connection.foreground.is_visible_untracked()
        || !connection.browser_resume_pending.get()
        || !(connection.handlers.resume_eligibility)()
    {
        return;
    }
    connection.browser_resume_pending.set(false);
    let now = now_ms();
    {
        let mut core = connection.core.borrow_mut();
        if core.state() == ConnState::Connected
            && connection
                .stream
                .borrow()
                .as_ref()
                .is_none_or(|socket| !socket.is_open())
        {
            core.handle_input(ConnInput::SocketClosed(now));
        }
        core.handle_input(ConnInput::VisibilityResumed(now));
    }
    apply_pending_effects(connection);
}

/// Seeds backoff jitter from the platform random source, whose mantissa
/// bits carry the entropy.
fn jitter_seed() -> u64 {
    js_sys::Math::random().to_bits()
}

#[cfg(test)]
mod tests {
    use mimux_transport::client::ConnFailure;

    use super::*;

    #[test]
    fn input_beyond_one_frame_splits_into_ordered_payloads() {
        let bytes = (0..=2 * TERMINAL_DATA_BYTES_MAX)
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect::<Vec<_>>();

        let payloads = input_payloads(&bytes)
            .map(Result::unwrap)
            .collect::<Vec<_>>();

        assert_eq!(
            payloads.iter().map(TerminalData::len).collect::<Vec<_>>(),
            [TERMINAL_DATA_BYTES_MAX, TERMINAL_DATA_BYTES_MAX, 1]
        );
        assert_eq!(
            payloads
                .iter()
                .flat_map(|payload| payload.as_bytes().iter().copied())
                .collect::<Vec<_>>(),
            bytes
        );
    }

    #[test]
    fn connection_attempts_do_not_assume_reconnect_once_their_request_went_out() {
        for input in [ConnInput::Connect(0), ConnInput::Retry(0)] {
            let mut unsent = ConnCore::new(1, ResumeStrategy::Probe);
            start_connection_attempt(&mut unsent, input, TerminalReconnectPolicy::Explicit);
            unsent.handle_input(ConnInput::SocketClosed(1));
            assert!(
                matches!(unsent.state(), ConnState::Reconnecting { .. }),
                "the server never saw an open that failed before its request"
            );

            let mut sent = ConnCore::new(1, ResumeStrategy::Probe);
            start_connection_attempt(&mut sent, input, TerminalReconnectPolicy::Explicit);
            sent.handle_input(ConnInput::OpenRequestSent);
            sent.handle_input(ConnInput::SocketClosed(1));
            assert_eq!(sent.state(), ConnState::Failed(ConnFailure::Final));
        }
    }
}
