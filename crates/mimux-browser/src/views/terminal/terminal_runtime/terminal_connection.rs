//! Browser adapter for the pure terminal connection state machine.
//!
//! It owns the current WebSocket, one reconnect timer, and browser lifecycle listeners. Browser
//! closures hold weak references so [`TerminalConnection::shutdown`] can release the entire driver.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use mimux_transport::{
    Millis,
    client::{ConnCore, ConnEffect, ConnInput, ConnState, ConnectionDeadline},
};
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalData, TerminalReconnectPolicy, encode_terminal_client_frame,
};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{BinaryType, Event, EventTarget, MessageEvent, PageTransitionEvent, WebSocket};

use super::super::api::TerminalWebsocketUrl;

type EventClosure = Closure<dyn FnMut(Event)>;
type MessageClosure = Closure<dyn FnMut(MessageEvent)>;
type PageTransitionClosure = Closure<dyn FnMut(PageTransitionEvent)>;
type TickClosure = Closure<dyn FnMut()>;
const RENDERER_RESUME_LAYOUT_SETTLE_MS: i32 = 120;
const WEBSOCKET_BUFFER_BYTES_MAX: u32 = 1024 * 1024;

/// Sends bytes through the current socket, including after reconnection.
pub type TerminalBinarySink = Rc<dyn Fn(&[u8])>;
/// Handles an inbound frame after liveness has been refreshed.
pub type TerminalFrameHandler = Box<dyn Fn(&TerminalConnectionHandle, &MessageEvent)>;
/// Runs after each socket opens.
pub type TerminalOpenHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reconciles browser renderer state after page resume layout settles.
pub type TerminalResumeHandler = Box<dyn Fn(&TerminalConnectionHandle)>;
/// Reports whether this connection's terminal can resume in the current view.
pub type TerminalResumeEligibility = Box<dyn Fn() -> bool>;
/// Observes connection-state changes.
pub type ConnectionStateHandler = Box<dyn Fn(ConnState)>;

/// Terminal-specific behavior supplied to the connection driver.
struct TerminalConnectionHandlers {
    url: TerminalWebsocketUrl,
    reconnect_policy_initial: TerminalReconnectPolicy,
    on_frame: TerminalFrameHandler,
    on_open: TerminalOpenHandler,
    on_resume: TerminalResumeHandler,
    resume_eligibility: TerminalResumeEligibility,
    on_state: ConnectionStateHandler,
}

struct TerminalConnectionInner {
    core: RefCell<ConnCore>,
    web_socket: RefCell<Option<WebSocket>>,
    timer: Cell<Option<i32>>,
    renderer_resume_timer: Cell<Option<i32>>,
    browser_resume_pending: Cell<bool>,
    /// Set during shutdown so late browser events cannot reconnect.
    suspended: Cell<bool>,
    handlers: TerminalConnectionHandlers,
    open_callback: RefCell<Option<EventClosure>>,
    close_callback: RefCell<Option<EventClosure>>,
    message_callback: RefCell<Option<MessageClosure>>,
    timeout_callback: RefCell<Option<TickClosure>>,
    renderer_resume_callback: RefCell<Option<TickClosure>>,
    on_visibility_change: RefCell<Option<EventClosure>>,
    on_page_show: RefCell<Option<PageTransitionClosure>>,
}

/// Lets hooks send control frames without owning the socket.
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

    /// Sends a validated client frame on the current socket.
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
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.connection.core.borrow().state()
    }

    /// Closes the current socket with a protocol error.
    pub fn close_protocol(&self) {
        close_socket(&self.connection, 1002, "terminal protocol violation");
    }

    /// Enables or disables reconnect after the current socket closes.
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
    pub url: TerminalWebsocketUrl,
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
    /// Installs browser listeners and opens the first socket.
    #[must_use]
    pub fn start(config: TerminalConnectionConfig) -> Self {
        let TerminalConnectionConfig {
            url,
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
            web_socket: RefCell::new(None),
            timer: Cell::new(None),
            renderer_resume_timer: Cell::new(None),
            browser_resume_pending: Cell::new(false),
            suspended: Cell::new(false),
            handlers: TerminalConnectionHandlers {
                url,
                reconnect_policy_initial,
                on_frame,
                on_open,
                on_resume,
                resume_eligibility,
                on_state,
            },
            open_callback: RefCell::new(None),
            close_callback: RefCell::new(None),
            message_callback: RefCell::new(None),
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

    /// Returns a byte sink that follows the current socket across reconnections.
    #[must_use]
    pub fn binary_sink(&self) -> TerminalBinarySink {
        let connection = Rc::clone(&self.connection);
        Rc::new(move |bytes: &[u8]| send_binary(&connection, bytes))
    }

    /// Sends a validated client frame on the current socket.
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

    /// Removes listeners and timers, closes the socket, and releases callbacks.
    ///
    /// Listener removal precedes callback drops because browsers retain raw callback references.
    pub fn shutdown(&self) {
        self.connection.suspended.set(true);
        clear_timer(&self.connection);
        clear_renderer_resume_timer(&self.connection);
        remove_visibility_listeners(&self.connection);
        detach_and_close(self.connection.web_socket.borrow_mut().take());
        // All browser references are detached before callback storage is dropped.
        self.connection.open_callback.borrow_mut().take();
        self.connection.close_callback.borrow_mut().take();
        self.connection.message_callback.borrow_mut().take();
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
            ConnEffect::OpenSocket => open_socket(connection),
            ConnEffect::CloseSocket => {
                detach_and_close(connection.web_socket.borrow_mut().take());
            }
            // The server initiates heartbeats; the client only acknowledges inbound probes.
            ConnEffect::SendHeartbeat => {}
            ConnEffect::ReconcileRendererAfterResume => {
                schedule_renderer_resume(connection);
            }
            ConnEffect::StateChanged(state) => (connection.handlers.on_state)(state),
            ConnEffect::Deadline(deadline) => {
                set_connection_timer(connection, deadline);
                return;
            }
        }
    }
}

/// Replaces the current socket after detaching its callbacks.
fn open_socket(connection: &Rc<TerminalConnectionInner>) {
    let Ok(web_socket) = WebSocket::new(connection.handlers.url.as_ref()) else {
        // Construction failures emit no close event, so synthesize one to schedule retry.
        connection
            .core
            .borrow_mut()
            .handle_input(ConnInput::SocketClosed(now_ms()));
        return;
    };
    web_socket.set_binary_type(BinaryType::Arraybuffer);
    if let Some(callback) = connection.open_callback.borrow().as_ref() {
        web_socket.set_onopen(Some(callback.as_ref().unchecked_ref()));
    }
    if let Some(callback) = connection.close_callback.borrow().as_ref() {
        web_socket.set_onclose(Some(callback.as_ref().unchecked_ref()));
    }
    if let Some(callback) = connection.message_callback.borrow().as_ref() {
        web_socket.set_onmessage(Some(callback.as_ref().unchecked_ref()));
    }
    detach_and_close(connection.web_socket.borrow_mut().replace(web_socket));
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

/// Detaches a superseded socket before closing it so late events are inert.
fn detach_and_close(web_socket: Option<WebSocket>) {
    if let Some(web_socket) = web_socket {
        web_socket.set_onopen(None);
        web_socket.set_onclose(None);
        web_socket.set_onmessage(None);
        web_socket.close().ok();
    }
}

fn send_binary(connection: &Rc<TerminalConnectionInner>, bytes: &[u8]) {
    let Ok(data) = TerminalData::try_new(bytes.to_vec()) else {
        close_socket(connection, 1009, "terminal input exceeds its message limit");
        return;
    };
    send_frame(connection, &TerminalClientFrame::Input(data));
}

fn send_frame(connection: &Rc<TerminalConnectionInner>, frame: &TerminalClientFrame) {
    let encoded = encode_terminal_client_frame(frame);
    send_encoded_frame(connection, &encoded);
}

fn send_encoded_frame(connection: &Rc<TerminalConnectionInner>, encoded: &[u8]) {
    let close = {
        let web_socket = connection.web_socket.borrow();
        let Some(web_socket) = web_socket.as_ref() else {
            return;
        };
        if web_socket.ready_state() != WebSocket::OPEN {
            return;
        }
        if !frame_fits_send_buffer(web_socket.buffered_amount(), encoded.len()) {
            Some((1013, "terminal send buffer is saturated"))
        } else if web_socket.send_with_u8_array(encoded).is_err() {
            Some((1011, "terminal frame send failed"))
        } else {
            None
        }
    };
    if let Some((code, reason)) = close {
        close_socket(connection, code, reason);
    }
}

fn close_socket(connection: &TerminalConnectionInner, code: u16, reason: &str) {
    if let Some(web_socket) = connection.web_socket.borrow().as_ref()
        && web_socket.ready_state() == WebSocket::OPEN
    {
        let _ = web_socket.close_with_code_and_reason(code, reason);
    }
}

fn frame_fits_send_buffer(buffered_bytes: u32, frame_bytes: usize) -> bool {
    u32::try_from(frame_bytes)
        .ok()
        .and_then(|frame_bytes| buffered_bytes.checked_add(frame_bytes))
        .is_some_and(|total_bytes| total_bytes <= WEBSOCKET_BUFFER_BYTES_MAX)
}

fn handle_socket_open(weak_connection: &Weak<TerminalConnectionInner>, event: &Event) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    if !is_current_socket(&connection, event.target()) {
        return;
    }
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::SocketOpen(now_ms()));
    (connection.handlers.on_open)(&TerminalConnectionHandle {
        connection: Rc::clone(&connection),
    });
    apply_pending_effects(&connection);
}

fn handle_socket_close(weak_connection: &Weak<TerminalConnectionInner>, event: &Event) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    if connection.suspended.get() || !is_current_socket(&connection, event.target()) {
        return;
    }
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::SocketClosed(now_ms()));
    apply_pending_effects(&connection);
}

fn handle_socket_message(weak_connection: &Weak<TerminalConnectionInner>, event: &MessageEvent) {
    let Some(connection) = weak_connection.upgrade() else {
        return;
    };
    if !is_current_socket(&connection, event.target()) {
        return;
    }
    (connection.handlers.on_frame)(
        &TerminalConnectionHandle {
            connection: Rc::clone(&connection),
        },
        event,
    );
    apply_pending_effects(&connection);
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

/// Installs reusable socket and timer callbacks with weak driver references.
fn install_callbacks(connection: &Rc<TerminalConnectionInner>) {
    let weak_connection = Rc::downgrade(connection);
    let open_callback = EventClosure::new({
        let weak_connection = weak_connection.clone();
        move |event: Event| {
            handle_socket_open(&weak_connection, &event);
        }
    });
    let close_callback = EventClosure::new({
        let weak_connection = weak_connection.clone();
        move |event: Event| {
            handle_socket_close(&weak_connection, &event);
        }
    });
    let message_callback = MessageClosure::new({
        let weak_connection = weak_connection.clone();
        move |event: MessageEvent| {
            handle_socket_message(&weak_connection, &event);
        }
    });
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

    *connection.open_callback.borrow_mut() = Some(open_callback);
    *connection.close_callback.borrow_mut() = Some(close_callback);
    *connection.message_callback.borrow_mut() = Some(message_callback);
    *connection.timeout_callback.borrow_mut() = Some(timeout_callback);
    *connection.renderer_resume_callback.borrow_mut() = Some(renderer_resume_callback);
}

fn is_current_socket(
    connection: &TerminalConnectionInner,
    event_target: Option<EventTarget>,
) -> bool {
    let Some(event_target) = event_target else {
        return false;
    };
    let event_target: &JsValue = event_target.as_ref();
    connection
        .web_socket
        .borrow()
        .as_ref()
        .is_some_and(|socket| {
            let socket: &JsValue = socket.as_ref();
            event_target == socket
        })
}

/// Feeds browser-resume events to the core for renderer repair and half-open socket recovery.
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
    connection
        .core
        .borrow_mut()
        .handle_input(ConnInput::VisibilityResumed(now_ms()));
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
    fn send_buffer_accepts_only_frames_inside_the_total_cap() {
        assert!(frame_fits_send_buffer(0, 1));
        assert!(frame_fits_send_buffer(WEBSOCKET_BUFFER_BYTES_MAX - 1, 1));
        assert!(!frame_fits_send_buffer(WEBSOCKET_BUFFER_BYTES_MAX, 1));
        assert!(!frame_fits_send_buffer(0, usize::MAX));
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
