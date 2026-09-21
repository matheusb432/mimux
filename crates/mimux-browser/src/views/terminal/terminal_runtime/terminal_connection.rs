//! Browser adapter for the pure terminal connection state machine.
//!
//! It owns the current WebTransport stream, one reconnect timer, and browser lifecycle listeners.
//! Browser closures hold weak references so [`TerminalConnection::shutdown`] can release the entire
//! driver.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use mimux_client::MimuxClient;
use mimux_transport::{
    Millis,
    client::{ConnCore, ConnEffect, ConnInput, ConnState, ConnectionDeadline},
};
use mimux_wire::{
    pb,
    terminal::{
        TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData, TerminalReconnectPolicy,
        encode_terminal_client_frame,
    },
};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{Event, PageTransitionEvent};

use crate::shared::streaming::{BrowserStream, StreamSender};

type EventClosure = Closure<dyn FnMut(Event)>;
type PageTransitionClosure = Closure<dyn FnMut(PageTransitionEvent)>;
type TickClosure = Closure<dyn FnMut()>;
const RENDERER_RESUME_LAYOUT_SETTLE_MS: i32 = 120;

/// Sends bytes through the current stream, including after reconnection.
pub type TerminalBinarySink = Rc<dyn Fn(&[u8])>;
/// Handles an inbound frame after liveness has been refreshed.
pub type TerminalFrameHandler = Box<dyn Fn(&TerminalConnectionHandle, &[u8])>;
/// Runs after each stream opens.
pub type TerminalOpenHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reconciles browser renderer state after page resume layout settles.
pub type TerminalResumeHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reports whether this connection's terminal can resume in the current view.
pub type TerminalResumeEligibility = Box<dyn Fn() -> bool>;
/// Observes connection-state changes.
pub type ConnectionStateHandler = Box<dyn Fn(ConnState)>;

/// Terminal-specific behavior supplied to the connection driver.
struct TerminalConnectionHandlers {
    client: MimuxClient,
    request: pb::stream_open::Request,
    reconnect_policy_initial: TerminalReconnectPolicy,
    on_frame: TerminalFrameHandler,
    on_open: TerminalOpenHandler,
    on_resume: TerminalResumeHandler,
    resume_eligibility: TerminalResumeEligibility,
    on_state: ConnectionStateHandler,
}

struct TerminalConnectionInner {
    core: RefCell<ConnCore>,
    stream: RefCell<Option<StreamSender>>,
    stream_abort: RefCell<Option<futures_util::future::AbortHandle>>,
    generation: Cell<u64>,
    timer: Cell<Option<i32>>,
    renderer_resume_timer: Cell<Option<i32>>,
    browser_resume_pending: Cell<bool>,
    resume_input: RefCell<Option<ResumeInput>>,
    /// Set during shutdown so late browser events cannot reconnect.
    suspended: Cell<bool>,
    handlers: TerminalConnectionHandlers,
    timeout_callback: RefCell<Option<TickClosure>>,
    renderer_resume_callback: RefCell<Option<TickClosure>>,
    on_visibility_change: RefCell<Option<EventClosure>>,
    on_page_show: RefCell<Option<PageTransitionClosure>>,
}

/// Input remains unsent until the foreground probe or replacement handshake succeeds.
#[derive(Default)]
struct ResumeInput(Vec<u8>);

impl ResumeInput {
    fn append(&mut self, data: &TerminalData) -> bool {
        if self.0.len().saturating_add(data.len()) > TERMINAL_DATA_BYTES_MAX {
            return false;
        }
        self.0.extend_from_slice(data.as_bytes());
        true
    }

    fn into_data(self) -> Option<TerminalData> {
        TerminalData::try_new(self.0).ok()
    }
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

    /// Sends a validated client frame on the current stream.
    pub fn send_frame(&self, frame: &TerminalClientFrame) {
        send_frame(&self.connection, frame);
    }

    /// Marks a valid server frame as application-level liveness.
    pub fn record_valid_frame(&self) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::FrameReceived(now_ms()));
    }

    /// Marks the terminal handshake as accepted by the server.
    pub fn accept_handshake(&self) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::HandshakeAccepted(now_ms()));
        flush_resume_input(&self.connection);
    }

    pub fn set_resume_probe_supported(&self, supported: bool) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::ResumeProbeSupported(supported));
    }

    pub fn acknowledge_resume_probe(&self, nonce: u64) {
        self.connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::ResumeProbeAcknowledged {
                now: now_ms(),
                nonce,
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
    pub request: pb::stream_open::Request,
    pub reconnect_policy_initial: TerminalReconnectPolicy,
    pub on_frame: TerminalFrameHandler,
    pub on_open: TerminalOpenHandler,
    pub on_resume: TerminalResumeHandler,
    pub resume_eligibility: TerminalResumeEligibility,
    pub on_state: ConnectionStateHandler,
}

fn start_connection_attempt(
    core: &mut ConnCore,
    input: ConnInput,
    policy: TerminalReconnectPolicy,
) {
    debug_assert!(matches!(input, ConnInput::Connect(_) | ConnInput::Retry(_)));
    core.handle_input(input);
    // A terminal's server hello owns reconnect policy. Until it arrives, reconnecting could
    // silently replace a connection-owned direct shell whose handshake was lost in transit.
    core.handle_input(ConnInput::AutomaticReconnectChanged(
        policy == TerminalReconnectPolicy::Automatic,
    ));
}

impl TerminalConnection {
    /// Installs browser listeners and opens the first stream.
    #[must_use]
    pub fn start(config: TerminalConnectionConfig) -> Self {
        let TerminalConnectionConfig {
            client,
            request,
            reconnect_policy_initial,
            on_frame,
            on_open,
            on_resume,
            resume_eligibility,
            on_state,
        } = config;

        let mut core = ConnCore::new(now_ms(), jitter_seed());
        start_connection_attempt(
            &mut core,
            ConnInput::Connect(now_ms()),
            reconnect_policy_initial,
        );
        let connection = Rc::new(TerminalConnectionInner {
            core: RefCell::new(core),
            stream: RefCell::new(None),
            stream_abort: RefCell::new(None),
            generation: Cell::new(0),
            timer: Cell::new(None),
            renderer_resume_timer: Cell::new(None),
            browser_resume_pending: Cell::new(false),
            resume_input: RefCell::new(None),
            suspended: Cell::new(false),
            handlers: TerminalConnectionHandlers {
                client,
                request,
                reconnect_policy_initial,
                on_frame,
                on_open,
                on_resume,
                resume_eligibility,
                on_state,
            },
            timeout_callback: RefCell::new(None),
            renderer_resume_callback: RefCell::new(None),
            on_visibility_change: RefCell::new(None),
            on_page_show: RefCell::new(None),
        });

        install_callbacks(&connection);
        install_visibility_listeners(&connection);

        // The core produced the initial OpenSocket effect before browser callbacks were installed.
        apply_pending_effects(&connection);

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

    /// Starts a fresh bounded reconnect cycle.
    pub fn retry(&self) {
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

    /// Removes listeners and timers, closes the stream, and releases callbacks.
    ///
    /// Listener removal precedes callback drops because browsers retain raw callback references.
    pub fn shutdown(&self) {
        self.connection.suspended.set(true);
        clear_timer(&self.connection);
        clear_renderer_resume_timer(&self.connection);
        remove_visibility_listeners(&self.connection);
        detach_and_close(&self.connection);
        // All browser references are detached before callback storage is dropped.
        self.connection.timeout_callback.borrow_mut().take();
        self.connection.renderer_resume_callback.borrow_mut().take();
        self.connection.on_visibility_change.borrow_mut().take();
        self.connection.on_page_show.borrow_mut().take();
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
            // The server initiates heartbeats; the client only acknowledges inbound probes.
            ConnEffect::SendHeartbeat => {}
            ConnEffect::SendResumeProbe(nonce) => {
                *connection.resume_input.borrow_mut() = Some(ResumeInput::default());
                send_frame(connection, &TerminalClientFrame::ResumeProbe(nonce));
            }
            ConnEffect::ResumeVerified => flush_resume_input(connection),
            ConnEffect::ReconcileRendererAfterResume => {
                schedule_renderer_resume(connection);
            }
            ConnEffect::StateChanged(state) => {
                if state == ConnState::Failed {
                    connection.resume_input.borrow_mut().take();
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

/// Cancels the previous reader before opening its replacement.
fn open_stream(connection: &Rc<TerminalConnectionInner>) {
    detach_and_close(connection);
    let generation = connection.generation.get();
    let weak = Rc::downgrade(connection);
    let client = connection.handlers.client.clone();
    let request = connection.handlers.request.clone();
    let (abort, registration) = futures_util::future::AbortHandle::new_pair();
    *connection.stream_abort.borrow_mut() = Some(abort);
    wasm_bindgen_futures::spawn_local(async move {
        let _ = futures_util::future::Abortable::new(
            run_stream(weak, generation, client, request),
            registration,
        )
        .await;
    });
}

async fn run_stream(
    weak: Weak<TerminalConnectionInner>,
    generation: u64,
    client: MimuxClient,
    request: pb::stream_open::Request,
) {
    if let Ok(mut stream) = BrowserStream::open(client, request).await {
        consume_stream(&weak, generation, &mut stream).await;
    }
    if let Some(connection) = current_connection(&weak, generation) {
        connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::SocketClosed(now_ms()));
        apply_pending_effects(&connection);
    }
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
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::SocketOpen(now_ms()));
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
            &bytes,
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
    let ConnectionDeadline::At(deadline) = deadline else {
        return;
    };
    let Some(window) = web_sys::window() else {
        return;
    };
    let delay_ms =
        i32::try_from(deadline.saturating_sub(now_ms()).min(i32::MAX as u64)).unwrap_or(i32::MAX);
    if let Some(callback) = connection.timeout_callback.borrow().as_ref()
        && let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            delay_ms,
        )
    {
        connection.timer.set(Some(handle));
    }
}

fn clear_timer(connection: &TerminalConnectionInner) {
    if let Some(handle) = connection.timer.take()
        && let Some(window) = web_sys::window()
    {
        window.clear_timeout_with_handle(handle);
    }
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
    if let Some(handle) = connection.renderer_resume_timer.take()
        && let Some(window) = web_sys::window()
    {
        window.clear_timeout_with_handle(handle);
    }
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
    if let Some(abort) = connection.stream_abort.borrow_mut().take() {
        abort.abort();
    }
}

fn send_input(connection: &Rc<TerminalConnectionInner>, bytes: &[u8]) {
    let Ok(data) = TerminalData::try_new(bytes.to_vec()) else {
        close_stream(connection);
        return;
    };
    let buffered = connection
        .resume_input
        .borrow_mut()
        .as_mut()
        .map(|input| input.append(&data));
    if let Some(accepted) = buffered {
        if !accepted {
            connection
                .core
                .borrow_mut()
                .handle_input(ConnInput::Rejected);
            close_stream(connection);
            apply_pending_effects(connection);
        }
        return;
    }
    send_frame(connection, &TerminalClientFrame::Input(data));
}

fn flush_resume_input(connection: &Rc<TerminalConnectionInner>) {
    let input = connection.resume_input.borrow_mut().take();
    if let Some(data) = input.and_then(ResumeInput::into_data) {
        send_frame(connection, &TerminalClientFrame::Input(data));
    }
}

fn send_frame(connection: &Rc<TerminalConnectionInner>, frame: &TerminalClientFrame) {
    let encoded = encode_terminal_client_frame(frame);
    send_encoded_frame(connection, &encoded);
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
    if connection.suspended.get() {
        return;
    }
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::Timeout(now_ms()));
    apply_pending_effects(&connection);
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

    *connection.timeout_callback.borrow_mut() = Some(timeout_callback);
    *connection.renderer_resume_callback.borrow_mut() = Some(renderer_resume_callback);
}

/// Feeds browser-resume events to the core for renderer repair and unresponsive stream recovery.
fn install_visibility_listeners(connection: &Rc<TerminalConnectionInner>) {
    let weak_connection: Weak<TerminalConnectionInner> = Rc::downgrade(connection);
    let on_visibility_change = EventClosure::new(move |_event: Event| {
        let Some(connection) = weak_connection.upgrade() else {
            return;
        };
        let visible = web_sys::window()
            .and_then(|window| window.document())
            .is_some_and(|document| !document.hidden());
        if !visible {
            connection.browser_resume_pending.set(true);
            return;
        }
        resume_browser_connection_if_eligible(&connection);
    });
    let weak_connection: Weak<TerminalConnectionInner> = Rc::downgrade(connection);
    let on_page_show = PageTransitionClosure::new(move |event: PageTransitionEvent| {
        if !event.persisted() {
            return;
        }
        let Some(connection) = weak_connection.upgrade() else {
            return;
        };
        connection.browser_resume_pending.set(true);
        resume_browser_connection_if_eligible(&connection);
    });
    if let Some(document) = web_sys::window().and_then(|window| window.document()) {
        let _ = document.add_event_listener_with_callback(
            "visibilitychange",
            on_visibility_change.as_ref().unchecked_ref(),
        );
    }
    if let Some(window) = web_sys::window() {
        let _ = window
            .add_event_listener_with_callback("pageshow", on_page_show.as_ref().unchecked_ref());
    }
    *connection.on_visibility_change.borrow_mut() = Some(on_visibility_change);
    *connection.on_page_show.borrow_mut() = Some(on_page_show);
}

fn resume_browser_connection_if_eligible(connection: &Rc<TerminalConnectionInner>) {
    if connection.suspended.get()
        || !connection.browser_resume_pending.get()
        || !(connection.handlers.resume_eligibility)()
    {
        return;
    }
    connection.browser_resume_pending.set(false);
    let now = now_ms();
    {
        let mut core = connection.core.borrow_mut();
        if matches!(core.state(), ConnState::Connected | ConnState::Degraded)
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

fn remove_visibility_listeners(connection: &TerminalConnectionInner) {
    if let Some(callback) = connection.on_visibility_change.borrow().as_ref()
        && let Some(document) = web_sys::window().and_then(|window| window.document())
    {
        let _ = document.remove_event_listener_with_callback(
            "visibilitychange",
            callback.as_ref().unchecked_ref(),
        );
    }
    if let Some(callback) = connection.on_page_show.borrow().as_ref()
        && let Some(window) = web_sys::window()
    {
        let _ = window
            .remove_event_listener_with_callback("pageshow", callback.as_ref().unchecked_ref());
    }
}

/// Returns the browser's monotonic clock in whole milliseconds.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "performance.now() is a non-negative ms count far inside u64"
)]
fn now_ms() -> Millis {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0, |performance| performance.now() as u64)
}

/// Seeds backoff jitter from the platform random source.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "seed only needs entropy, not exactness; any u64 bit pattern is fine"
)]
fn jitter_seed() -> u64 {
    (js_sys::Math::random() * u64::MAX as f64) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_input_preserves_order_and_rejects_overflow_without_truncating() {
        let mut input = ResumeInput::default();
        assert!(input.append(&TerminalData::try_new(b"first".as_slice()).unwrap()));
        assert!(input.append(&TerminalData::try_new(b"second".as_slice()).unwrap()));
        assert!(
            !input.append(&TerminalData::try_new(vec![b'x'; TERMINAL_DATA_BYTES_MAX]).unwrap())
        );
        assert_eq!(input.into_data().unwrap().as_bytes(), b"firstsecond");
        assert!(ResumeInput::default().into_data().is_none());
    }

    #[test]
    fn connection_attempts_do_not_assume_reconnect_before_the_server_hello() {
        for input in [ConnInput::Connect(0), ConnInput::Retry(0)] {
            let mut core = ConnCore::new(0, 1);
            start_connection_attempt(&mut core, input, TerminalReconnectPolicy::Explicit);

            core.handle_input(ConnInput::SocketClosed(1));

            assert_eq!(core.state(), ConnState::Failed);
        }
    }
}
