//! The single web-sys driver for both client sockets (terminal + summary).
//!
//! It holds one [`transport::client::ConnCore`] — the pure lifecycle state
//! machine (states, backoff+jitter reconnect, heartbeat/liveness, resume
//! cursor) — and executes the effects the core reports against real browser
//! APIs: it opens/swaps the `WebSocket`, arms a single `setTimeout` at the
//! deadline the core asks for, and feeds web-sys events (`open`/`close`/
//! `message`/`visibilitychange`/`pageshow`) back in as `ConnInput`s.
//!
//! The hand-rolled `Weak`-cycle reconnect the two sockets used before is gone:
//! reconnection is just the core emitting `OpenSocket` on a `Timeout` tick, so
//! no closure references another closure. Every browser closure holds a
//! `Weak<ConnInner>` and upgrades on fire, so the driver forms no reference
//! cycle and tears down cleanly ([`Conn::shutdown`]).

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
use wire::ClientMsg;

type EventClosure = Closure<dyn FnMut(Event)>;
type MessageClosure = Closure<dyn FnMut(MessageEvent)>;
type TickClosure = Closure<dyn FnMut()>;

/// A byte-sink onto the current socket, handed to the terminal's input wiring.
pub type BinarySink = Rc<dyn Fn(&[u8])>;
/// Builds the ws URL for each (re)connect.
pub type UrlBuilder = Box<dyn Fn() -> String>;
/// Decode + dispatch one inbound message (liveness already refreshed).
pub type FrameHook = Box<dyn Fn(&ConnHandle, &MessageEvent)>;
/// Extra work to run on each socket open.
pub type OpenHook = Box<dyn Fn(&ConnHandle)>;
/// Reflect a `ConnState` change into the UI.
pub type StateHook = Box<dyn Fn(ConnState)>;

/// Per-driver behavior the two call sites supply. Immutable after construction.
struct Hooks {
    /// Builds the ws URL for each (re)connect (location can change while dead).
    url: UrlBuilder,
    /// Decode + dispatch one inbound message (already counted for liveness).
    on_frame: FrameHook,
    /// Extra work on each socket open (terminal: re-fit + send resize).
    on_open: OpenHook,
    /// Reflect a state change into the UI (conn pill).
    on_state: StateHook,
    /// Whether `SendResume` emits a `ClientMsg::Resume` — true for the rich
    /// summary socket (seq cursor), false for the raw terminal (no seq).
    resume_enabled: bool,
}

struct ConnInner {
    core: RefCell<ConnCore>,
    ws: RefCell<Option<WebSocket>>,
    timer: Cell<Option<i32>>,
    /// Idle-locked: the socket was intentionally closed and must not reconnect
    /// until [`Conn::resume`]. Guards every event closure against re-opening.
    suspended: Cell<bool>,
    hooks: Hooks,
    onopen: RefCell<Option<EventClosure>>,
    onclose: RefCell<Option<EventClosure>>,
    onmessage: RefCell<Option<MessageClosure>>,
    ontimeout: RefCell<Option<TickClosure>>,
    onvisible: RefCell<Option<EventClosure>>,
}

/// Passed to the per-driver hooks so they can send on the current socket and
/// advance the resume cursor without owning the socket themselves.
pub struct ConnHandle {
    inner: Rc<ConnInner>,
}

impl ConnHandle {
    /// Reply to a server heartbeat / send any client control frame.
    pub fn send_msg(&self, msg: &ClientMsg) {
        send_msg(&self.inner, msg);
    }

    /// Advance the core's resume cursor after decoding an `Envelope`.
    pub fn observe_seq(&self, seq: u64) {
        self.inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::SeqObserved(seq));
    }
}

/// A live ConnCore-driven socket. Cheap to clone; all clones share one core.
#[derive(Clone)]
pub struct Conn {
    inner: Rc<ConnInner>,
}

/// The per-driver configuration handed to [`Conn::start`].
pub struct ConnConfig {
    pub url: UrlBuilder,
    pub on_frame: FrameHook,
    pub on_open: OpenHook,
    pub on_state: StateHook,
    pub resume_enabled: bool,
}

impl Conn {
    /// Build the driver, wire browser events, and open the first socket.
    #[must_use]
    pub fn start(config: ConnConfig) -> Self {
        let ConnConfig {
            url,
            on_frame,
            on_open,
            on_state,
            resume_enabled,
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
                resume_enabled,
            },
            onopen: RefCell::new(None),
            onclose: RefCell::new(None),
            onmessage: RefCell::new(None),
            ontimeout: RefCell::new(None),
            onvisible: RefCell::new(None),
        });

        install_closures(&inner);
        install_visibility_listeners(&inner);

        // Kick the lifecycle: Connect -> OpenSocket (drained by pump).
        inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::Connect(now_ms()));
        pump(&inner);

        Self { inner }
    }

    /// A byte-sink that always targets the *current* socket — handed to the
    /// terminal's input/keybar/wheel wiring so a reconnect swaps transparently.
    #[must_use]
    pub fn binary_sink(&self) -> BinarySink {
        let inner = Rc::clone(&self.inner);
        Rc::new(move |bytes: &[u8]| send_binary(&inner, bytes))
    }

    /// Send a client control frame (resize, etc.) on the current socket.
    pub fn send_msg(&self, msg: &ClientMsg) {
        send_msg(&self.inner, msg);
    }

    /// Idle lock: close the socket and stop reconnecting until [`resume`].
    ///
    /// [`resume`]: Conn::resume
    pub fn suspend(&self) {
        self.inner.suspended.set(true);
        clear_timer(&self.inner);
        detach_and_close(self.inner.ws.borrow_mut().take());
    }

    /// Leave the idle lock and reconnect (replays via the preserved seq cursor).
    pub fn resume(&self) {
        if !self.inner.suspended.get() {
            return;
        }
        self.inner.suspended.set(false);
        self.inner
            .core
            .borrow_mut()
            .handle_input(ConnInput::Connect(now_ms()));
        pump(&self.inner);
    }

    /// Tear everything down: remove listeners, clear the timer, close the
    /// socket, and drop the reused closures. Ordered so no browser callback can
    /// fire into a dropped closure.
    pub fn shutdown(&self) {
        self.inner.suspended.set(true);
        clear_timer(&self.inner);
        remove_visibility_listeners(&self.inner);
        detach_and_close(self.inner.ws.borrow_mut().take());
        // Closures are unreferenced now (listeners removed, socket detached,
        // timer cleared) — safe to drop.
        self.inner.onopen.borrow_mut().take();
        self.inner.onclose.borrow_mut().take();
        self.inner.onmessage.borrow_mut().take();
        self.inner.ontimeout.borrow_mut().take();
        self.inner.onvisible.borrow_mut().take();
    }
}

/// Drain and execute queued effects until the core reports its next deadline.
fn pump(inner: &Rc<ConnInner>) {
    loop {
        let effect = inner.core.borrow_mut().poll_effect();
        match effect {
            ConnEffect::OpenSocket => open_socket(inner),
            ConnEffect::SendResume { after } => {
                if inner.hooks.resume_enabled {
                    send_msg(inner, &ClientMsg::Resume { after });
                }
            }
            // The server drives heartbeats; the client only *replies*
            // (HeartbeatAck) when it decodes an inbound Heartbeat control frame,
            // so the core's own client-initiated probe has nothing to send.
            ConnEffect::SendHeartbeat => {}
            ConnEffect::StateChanged(state) => (inner.hooks.on_state)(state),
            ConnEffect::Timeout(deadline) => {
                schedule_timer(inner, deadline);
                return;
            }
        }
    }
}

/// Open a fresh socket, attach the reused closures, and swap it in — detaching
/// and closing the old one so its late `close` is a no-op (no reconnect storm).
fn open_socket(inner: &Rc<ConnInner>) {
    let url = (inner.hooks.url)();
    let Ok(ws) = WebSocket::new(&url) else {
        // Construction failed (e.g. a bad URL): the `close` event will never
        // fire, so synthesize one to schedule a backoff retry instead of
        // hanging in Connecting. The enclosing pump drains the reschedule.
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

/// Arm a single `setTimeout` at `deadline`, replacing any pending one. The
/// core's `Millis::MAX` sentinel means "no timer — wait for an event".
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

/// Detach handlers from a superseded socket and close it, so any late `close`
/// event it fires is a no-op rather than a spurious `SocketClosed`.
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

fn send_msg(inner: &Rc<ConnInner>, msg: &ClientMsg) {
    if let Some(ws) = inner.ws.borrow().as_ref()
        && ws.ready_state() == WebSocket::OPEN
        && let Ok(text) = serde_json::to_string(msg)
    {
        let _ = ws.send_with_str(&text);
    }
}

/// Build the reused open/close/message/timeout closures. Each holds a
/// `Weak<ConnInner>` and upgrades on fire, so nothing keeps the driver alive
/// past teardown and there is no reference cycle.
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
            // Any inbound frame refreshes liveness before it is decoded.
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

/// iOS can suspend the page so the socket dies half-open without ever firing
/// `close` (`readyState` still reads OPEN). `visibilitychange`/`pageshow` feed
/// `VisibilityResumed`; the core proves the socket is stale and reconnects.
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

/// Monotonic clock for the core: `performance.now()` in whole milliseconds.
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

/// Real entropy for the core's backoff jitter — `crates/transport` forbids
/// randomness, so the driver seeds it once from the platform RNG.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "seed only needs entropy, not exactness; any u64 bit pattern is fine"
)]
fn jitter_seed() -> u64 {
    (js_sys::Math::random() * u64::MAX as f64) as u64
}
