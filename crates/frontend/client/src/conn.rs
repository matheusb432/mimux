//! Browser adapter for the pure terminal connection state machine.
//!
//! It owns the current WebSocket, one reconnect timer, and browser lifecycle listeners. Browser
//! closures hold weak references so [`Conn::shutdown`] can release the entire driver.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use transport::{
    Millis,
    client::{ConnCore, ConnEffect, ConnInput, ConnState},
};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{BinaryType, Event, MessageEvent, WebSocket};
use wire::terminal::TerminalClientMessage;

type EventClosure = Closure<dyn FnMut(Event)>;
type MessageClosure = Closure<dyn FnMut(MessageEvent)>;
type TickClosure = Closure<dyn FnMut()>;

/// Sends bytes through the current socket, including after reconnection.
pub type BinarySink = Rc<dyn Fn(&[u8])>;
/// Builds the WebSocket URL for each connection attempt.
pub type UrlBuilder = Box<dyn Fn() -> String>;
/// Handles an inbound frame after liveness has been refreshed.
pub type FrameHook = Box<dyn Fn(&ConnHandle, &MessageEvent)>;
/// Runs after each socket opens.
pub type OpenHook = Box<dyn Fn(&ConnHandle)>;
/// Observes connection-state changes.
pub type StateHook = Box<dyn Fn(ConnState)>;

/// Terminal-specific behavior supplied to the connection driver.
struct Hooks {
    url: UrlBuilder,
    on_frame: FrameHook,
    on_open: OpenHook,
    on_state: StateHook,
}

struct ConnInner {
    core: RefCell<ConnCore>,
    ws: RefCell<Option<WebSocket>>,
    timer: Cell<Option<i32>>,
    /// Set during shutdown so late browser events cannot reconnect.
    suspended: Cell<bool>,
    hooks: Hooks,
    onopen: RefCell<Option<EventClosure>>,
    onclose: RefCell<Option<EventClosure>>,
    onmessage: RefCell<Option<MessageClosure>>,
    ontimeout: RefCell<Option<TickClosure>>,
    onvisible: RefCell<Option<EventClosure>>,
}

/// Lets hooks send control frames without owning the socket.
pub struct ConnHandle {
    inner: Rc<ConnInner>,
}

impl ConnHandle {
    /// Sends a client control frame on the current socket.
    pub fn send_msg(&self, msg: &TerminalClientMessage) {
        send_msg(&self.inner, msg);
    }
}

/// A cloneable handle to one connection lifecycle.
#[derive(Clone)]
pub struct Conn {
    inner: Rc<ConnInner>,
}

/// Configuration for [`Conn::start`].
pub struct ConnConfig {
    pub url: UrlBuilder,
    pub on_frame: FrameHook,
    pub on_open: OpenHook,
    pub on_state: StateHook,
}

impl Conn {
    /// Installs browser listeners and opens the first socket.
    #[must_use]
    pub fn start(config: ConnConfig) -> Self {
        let ConnConfig {
            url,
            on_frame,
            on_open,
            on_state,
        } = config;

        let inner = Rc::new(ConnInner {
            core: RefCell::new(ConnCore::new(now_ms(), jitter_seed())),
            ws: RefCell::new(None),
            timer: Cell::new(None),
            suspended: Cell::new(false),
            hooks: Hooks {
                url,
                on_frame,
                on_open,
                on_state,
            },
            onopen: RefCell::new(None),
            onclose: RefCell::new(None),
            onmessage: RefCell::new(None),
            ontimeout: RefCell::new(None),
            onvisible: RefCell::new(None),
        });

        install_closures(&inner);
        install_visibility_listeners(&inner);

        // The core produces the initial OpenSocket effect.
        inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::Connect(now_ms()));
        pump(&inner);

        Self { inner }
    }

    /// Returns a byte sink that follows the current socket across reconnections.
    #[must_use]
    pub fn binary_sink(&self) -> BinarySink {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |bytes: &[u8]| send_binary(&inner, bytes))
    }

    /// Sends a client control frame on the current socket.
    pub fn send_msg(&self, msg: &TerminalClientMessage) {
        send_msg(&self.inner, msg);
    }

    /// Removes listeners and timers, closes the socket, and releases callbacks.
    ///
    /// Listener removal precedes callback drops because browsers retain raw callback references.
    pub fn shutdown(&self) {
        self.inner.suspended.set(true);
        clear_timer(&self.inner);
        remove_visibility_listeners(&self.inner);
        detach_and_close(self.inner.ws.borrow_mut().take());
        // All browser references are detached before callback storage is dropped.
        self.inner.onopen.borrow_mut().take();
        self.inner.onclose.borrow_mut().take();
        self.inner.onmessage.borrow_mut().take();
        self.inner.ontimeout.borrow_mut().take();
        self.inner.onvisible.borrow_mut().take();
    }
}

/// Executes core effects until only a future deadline remains.
fn pump(inner: &Rc<ConnInner>) {
    loop {
        let effect = inner.core.borrow_mut().poll_effect();
        match effect {
            ConnEffect::OpenSocket => open_socket(inner),
            // The server initiates heartbeats; the client only acknowledges inbound probes.
            ConnEffect::SendHeartbeat => {}
            ConnEffect::StateChanged(state) => (inner.hooks.on_state)(state),
            ConnEffect::Timeout(deadline) => {
                schedule_timer(inner, deadline);
                return;
            }
        }
    }
}

/// Replaces the current socket after detaching its callbacks.
fn open_socket(inner: &Rc<ConnInner>) {
    let url = (inner.hooks.url)();
    let Ok(ws) = WebSocket::new(&url) else {
        // Construction failures emit no close event, so synthesize one to schedule retry.
        inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::SocketClosed(now_ms()));
        return;
    };
    ws.set_binary_type(BinaryType::Arraybuffer);
    if let Some(c) = inner.onopen.borrow().as_ref() {
        ws.set_onopen(Some(c.as_ref().unchecked_ref()));
    }
    if let Some(c) = inner.onclose.borrow().as_ref() {
        ws.set_onclose(Some(c.as_ref().unchecked_ref()));
    }
    if let Some(c) = inner.onmessage.borrow().as_ref() {
        ws.set_onmessage(Some(c.as_ref().unchecked_ref()));
    }
    detach_and_close(inner.ws.borrow_mut().replace(ws));
}

/// Replaces the reconnect timer with the core's next deadline.
///
/// [`Millis::MAX`] means no timer is needed.
fn schedule_timer(inner: &Rc<ConnInner>, deadline: Millis) {
    clear_timer(inner);
    if deadline == Millis::MAX {
        return;
    }
    let Some(win) = web_sys::window() else { return };
    let delay =
        i32::try_from(deadline.saturating_sub(now_ms()).min(i32::MAX as u64)).unwrap_or(i32::MAX);
    if let Some(c) = inner.ontimeout.borrow().as_ref()
        && let Ok(handle) = win.set_timeout_with_callback_and_timeout_and_arguments_0(
            c.as_ref().unchecked_ref(),
            delay,
        )
    {
        inner.timer.set(Some(handle));
    }
}

fn clear_timer(inner: &ConnInner) {
    if let Some(handle) = inner.timer.take()
        && let Some(win) = web_sys::window()
    {
        win.clear_timeout_with_handle(handle);
    }
}

/// Detaches a superseded socket before closing it so late events are inert.
fn detach_and_close(ws: Option<WebSocket>) {
    if let Some(ws) = ws {
        ws.set_onopen(None);
        ws.set_onclose(None);
        ws.set_onmessage(None);
        ws.close().ok();
    }
}

fn send_binary(inner: &Rc<ConnInner>, bytes: &[u8]) {
    if let Some(ws) = inner.ws.borrow().as_ref()
        && ws.ready_state() == WebSocket::OPEN
    {
        let _ = ws.send_with_u8_array(bytes);
    }
}

fn send_msg(inner: &Rc<ConnInner>, msg: &TerminalClientMessage) {
    if let Some(ws) = inner.ws.borrow().as_ref()
        && ws.ready_state() == WebSocket::OPEN
        && let Ok(text) = serde_json::to_string(msg)
    {
        let _ = ws.send_with_str(&text);
    }
}

/// Installs reusable socket and timer callbacks with weak driver references.
fn install_closures(inner: &Rc<ConnInner>) {
    let weak = Rc::downgrade(inner);
    let onopen = EventClosure::new({
        let weak = weak.clone();
        move |_e: Event| {
            let Some(inner) = weak.upgrade() else { return };
            inner
                .core
                .borrow_mut()
                .handle_input(ConnInput::SocketOpen(now_ms()));
            (inner.hooks.on_open)(&ConnHandle {
                inner: Rc::clone(&inner),
            });
            pump(&inner);
        }
    });
    let onclose = EventClosure::new({
        let weak = weak.clone();
        move |_e: Event| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.suspended.get() {
                return;
            }
            inner
                .core
                .borrow_mut()
                .handle_input(ConnInput::SocketClosed(now_ms()));
            pump(&inner);
        }
    });
    let onmessage = MessageClosure::new({
        let weak = weak.clone();
        move |e: MessageEvent| {
            let Some(inner) = weak.upgrade() else { return };
            // Even malformed application frames prove that the transport is alive.
            inner
                .core
                .borrow_mut()
                .handle_input(ConnInput::FrameReceived(now_ms()));
            (inner.hooks.on_frame)(
                &ConnHandle {
                    inner: Rc::clone(&inner),
                },
                &e,
            );
            pump(&inner);
        }
    });
    let ontimeout = TickClosure::new({
        let weak = weak.clone();
        move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.timer.set(None); // this handle just fired
            if inner.suspended.get() {
                return;
            }
            inner
                .core
                .borrow_mut()
                .handle_input(ConnInput::Timeout(now_ms()));
            pump(&inner);
        }
    });

    *inner.onopen.borrow_mut() = Some(onopen);
    *inner.onclose.borrow_mut() = Some(onclose);
    *inner.onmessage.borrow_mut() = Some(onmessage);
    *inner.ontimeout.borrow_mut() = Some(ontimeout);
}

/// Feeds page-resume events to the core so it can detect half-open iOS sockets.
fn install_visibility_listeners(inner: &Rc<ConnInner>) {
    let weak: Weak<ConnInner> = Rc::downgrade(inner);
    let onvisible = EventClosure::new(move |_e: Event| {
        let Some(inner) = weak.upgrade() else { return };
        if inner.suspended.get() {
            return;
        }
        let visible = web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| !d.hidden());
        if !visible {
            return;
        }
        inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::VisibilityResumed(now_ms()));
        pump(&inner);
    });
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        let _ = doc.add_event_listener_with_callback(
            "visibilitychange",
            onvisible.as_ref().unchecked_ref(),
        );
    }
    if let Some(win) = web_sys::window() {
        let _ =
            win.add_event_listener_with_callback("pageshow", onvisible.as_ref().unchecked_ref());
    }
    *inner.onvisible.borrow_mut() = Some(onvisible);
}

fn remove_visibility_listeners(inner: &ConnInner) {
    if let Some(c) = inner.onvisible.borrow().as_ref() {
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            let _ = doc.remove_event_listener_with_callback(
                "visibilitychange",
                c.as_ref().unchecked_ref(),
            );
        }
        if let Some(win) = web_sys::window() {
            let _ = win.remove_event_listener_with_callback("pageshow", c.as_ref().unchecked_ref());
        }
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
        .and_then(|w| w.performance())
        .map_or(0, |p| p.now() as u64)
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
