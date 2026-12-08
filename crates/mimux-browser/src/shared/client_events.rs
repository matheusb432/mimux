//! The page's own record of its stream sessions, visibility, failures, and panics. It stays in
//! browser storage until the box the app calls has received it, so trouble on a phone can be read
//! on the box afterwards; Connections sends it once the box recognizes this device.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::Duration,
};

use mimux_models::{
    GatewayMachine, MachineName,
    connections::client_event::{
        ClientEvent, ClientEventKey, ClientEventKind, ClientEventText, ClientEventTime,
        LoggedSeverity, PageVisibility, ServiceWorkerFallbackCause, SessionClose,
        SessionOpenInterruption, SessionOpenStage, SessionUnresponsiveCause,
    },
};
use mimux_transport::Millis;
use mimux_wire::pb;
use tonic::{Code, Status};
use wasm_bindgen::JsValue;

use self::{page_presence::PagePresence, pending_log::PendingLog};
use crate::shared::streaming::SessionGeneration;

mod page_presence;
pub(crate) mod panic_message;
pub(crate) mod pending_log;

const PENDING_LOG_STORAGE_KEY: &str = "mimux.clientEvents";
/// Spaces the writes of the log to browser storage, which a burst of events would repeat.
const PERSIST_SPACING_MS: u32 = 1_000;
/// Bounds the sessions whose opening the log remembers until they close.
const OPEN_SESSIONS_MAX: usize = 4;

/// A session the page is opening.
struct SessionOpening {
    generation: SessionGeneration,
    started_at: Millis,
    bootstrapped_at: Option<Millis>,
    gateway: Option<MachineName>,
}

impl SessionOpening {
    const fn stage(&self) -> SessionOpenStage {
        if self.bootstrapped_at.is_some() {
            SessionOpenStage::Handshake
        } else {
            SessionOpenStage::Bootstrap
        }
    }

    /// Records that the open stopped, or was left pending, at `now`.
    fn record_interrupted(&self, interruption: SessionOpenInterruption, now: Millis) {
        record_concerning(
            self.gateway.clone(),
            ClientEventKind::SessionOpenInterrupted {
                stage: self.stage(),
                after: Duration::from_millis(now.saturating_sub(self.started_at)),
                interruption,
            },
        );
    }
}

/// A session that opened, until it closes.
struct OpenSession {
    generation: SessionGeneration,
    opened_at: Millis,
    gateway: Option<MachineName>,
}

thread_local! {
    static LOG: RefCell<Option<PendingLog>> = const { RefCell::new(None) };
    static GATEWAY: RefCell<Option<MachineName>> = const { RefCell::new(None) };
    static OPENING: RefCell<Option<SessionOpening>> = const { RefCell::new(None) };
    static PRESENCE: Cell<PagePresence> = const { Cell::new(PagePresence::NeverHidden) };
    static OPEN: RefCell<VecDeque<OpenSession>> = const { RefCell::new(VecDeque::new()) };
    static WATCHERS: RefCell<Vec<futures_channel::mpsc::Sender<()>>> = const { RefCell::new(Vec::new()) };
    static FLUSH_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static PERSIST_PENDING: RefCell<Option<gloo_timers::callback::Timeout>> = const { RefCell::new(None) };
}

/// Runs `change` on the log, restoring it from browser storage first, and `None` when the log is
/// busy, as within a panic that struck while it changed.
fn with_log<T>(change: impl FnOnce(&mut PendingLog) -> T) -> Option<T> {
    LOG.with(|log| {
        let mut log = log.try_borrow_mut().ok()?;
        Some(change(log.get_or_insert_with(restore)))
    })
}

/// Records `kind` about the box the app calls.
pub(crate) fn record(kind: ClientEventKind) {
    let gateway = GATEWAY.with(|gateway| {
        gateway
            .try_borrow()
            .ok()
            .and_then(|gateway| gateway.clone())
    });
    record_concerning(gateway, kind);
}

/// Records `kind` about `gateway`, such as the box a session reached.
pub(crate) fn record_concerning(gateway: Option<MachineName>, kind: ClientEventKind) {
    let now = monotonic_now();
    let document = page_visibility();
    let presence = PRESENCE.get().after(&kind, document, now);
    PRESENCE.set(presence);
    let event = ClientEvent {
        key: random_key(),
        occurred_at: unix_now(),
        page: presence.when_happened(&kind, document, now),
        gateway,
        kind,
    };
    if with_log(|log| log.push(event)).is_some() {
        schedule_persist();
        notify_watchers();
    }
}

/// Records a fallback to the held shell the service worker took at `occurred_at`, as the page it
/// started began.
pub(crate) fn record_service_worker_fallback(
    occurred_at: ClientEventTime,
    cause: ServiceWorkerFallbackCause,
) {
    let event = ClientEvent {
        key: random_key(),
        occurred_at,
        page: PageVisibility::Visible,
        gateway: None,
        kind: ClientEventKind::ServiceWorkerFallback { cause },
    };
    if with_log(|log| log.push(event)).is_some() {
        schedule_persist();
        notify_watchers();
    }
}

/// Follows the box the app calls, which later events concern.
pub(crate) fn note_gateway(machine: Option<MachineName>) {
    GATEWAY.with(|gateway| {
        if let Ok(mut gateway) = gateway.try_borrow_mut() {
            *gateway = machine;
        }
    });
}

/// Records an error the app logged. Warnings stay in the console: a lost session makes every
/// feed warn at once, which the session's own events already tell.
pub(crate) fn record_error(message: &str) {
    record(ClientEventKind::Logged {
        severity: LoggedSeverity::Error,
        message: ClientEventText::cut(message),
        repeats: 0,
    });
}

/// Records a panic and writes the log to browser storage at once, since the page ends with it.
pub(crate) fn record_panic(message: ClientEventText) {
    record(ClientEventKind::Panic { message });
    persist_now();
}

/// Notes that the page started opening the session `generation` to `gateway`, giving up any
/// open it replaces.
pub(crate) fn note_session_opening(generation: SessionGeneration, gateway: &GatewayMachine) {
    let now = monotonic_now();
    let superseded = OPENING.with(|opening| {
        opening.borrow_mut().replace(SessionOpening {
            generation,
            started_at: now,
            bootstrapped_at: None,
            gateway: gateway.name().cloned(),
        })
    });
    if let Some(superseded) = superseded {
        superseded.record_interrupted(SessionOpenInterruption::Abandoned, now);
    }
}

/// Notes that the box answered the request for session `generation`.
pub(crate) fn note_session_bootstrapped(generation: SessionGeneration) {
    OPENING.with(|opening| {
        if let Some(opening) = opening.borrow_mut().as_mut()
            && opening.generation == generation
        {
            opening.bootstrapped_at = Some(monotonic_now());
        }
    });
}

/// Records how opening the session `generation` ended; `Err` outside is an open the page gave
/// up, as when it left or replaced the session.
pub(crate) fn record_session_open<T, E>(
    generation: SessionGeneration,
    outcome: &Result<Result<T, Status>, E>,
) {
    let Some(opening) = OPENING.with(|opening| {
        let mut opening = opening.borrow_mut();
        opening
            .as_ref()
            .is_some_and(|opening| opening.generation == generation)
            .then(|| opening.take())
            .flatten()
    }) else {
        return;
    };
    let now = monotonic_now();
    let since = |earlier: Millis| Duration::from_millis(now.saturating_sub(earlier));
    let kind = match outcome {
        Ok(Ok(_)) => {
            let bootstrapped_at = opening.bootstrapped_at.unwrap_or(now);
            OPEN.with(|open| {
                let mut open = open.borrow_mut();
                open.push_back(OpenSession {
                    generation,
                    opened_at: now,
                    gateway: opening.gateway.clone(),
                });
                while open.len() > OPEN_SESSIONS_MAX {
                    open.pop_front();
                }
            });
            request_flush();
            ClientEventKind::SessionOpened {
                bootstrap: Duration::from_millis(
                    bootstrapped_at.saturating_sub(opening.started_at),
                ),
                handshake: since(bootstrapped_at),
            }
        }
        Ok(Err(status)) => ClientEventKind::SessionOpenFailed {
            stage: opening.stage(),
            timed_out: status.code() == Code::DeadlineExceeded,
            after: since(opening.started_at),
            message: ClientEventText::cut(status.message()),
        },
        Err(_) => {
            opening.record_interrupted(SessionOpenInterruption::Abandoned, now);
            return;
        }
    };
    record_concerning(opening.gateway, kind);
}

/// Records the session open still pending as the page goes to the background, whose stage tells
/// where a page frozen there stopped.
pub(crate) fn record_session_open_pending_at_hide() {
    OPENING.with(|opening| {
        if let Ok(opening) = opening.try_borrow()
            && let Some(opening) = opening.as_ref()
        {
            opening.record_interrupted(SessionOpenInterruption::PageHidden, monotonic_now());
        }
    });
}

/// Records how the session `generation` ended, from what its transport's `closed` promise
/// settled with: close info for a close either side sent, an error for a lost connection.
pub(crate) fn record_session_end(generation: SessionGeneration, closed: Result<JsValue, JsValue>) {
    let Some(session) = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let index = open
            .iter()
            .position(|session| session.generation == generation)?;
        open.remove(index)
    }) else {
        return;
    };
    let text = |value: &JsValue, name: &str| {
        js_sys::Reflect::get(value, &JsValue::from_str(name))
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default()
    };
    let close = match closed {
        Ok(info) => SessionClose::Clean {
            code: js_sys::Reflect::get(&info, &JsValue::from_str("closeCode"))
                .ok()
                .and_then(|code| code.as_f64())
                .and_then(|code| num_traits::ToPrimitive::to_u32(&code))
                .unwrap_or_default(),
            reason: ClientEventText::cut(&text(&info, "reason")),
        },
        Err(error) => SessionClose::Lost {
            message: ClientEventText::cut(
                &error.as_string().unwrap_or_else(|| text(&error, "message")),
            ),
        },
    };
    record_concerning(
        session.gateway,
        ClientEventKind::SessionClosed {
            lifetime: Duration::from_millis(monotonic_now().saturating_sub(session.opened_at)),
            close,
        },
    );
}

/// Records that the page gave up on the session `generation`, for `cause`.
pub(crate) fn record_session_unresponsive(
    generation: SessionGeneration,
    cause: SessionUnresponsiveCause,
) {
    let Some((opened_at, gateway)) = OPEN.with(|open| {
        open.borrow()
            .iter()
            .find(|session| session.generation == generation)
            .map(|session| (session.opened_at, session.gateway.clone()))
    }) else {
        return;
    };
    record_concerning(
        gateway,
        ClientEventKind::SessionUnresponsive {
            lifetime: Duration::from_millis(monotonic_now().saturating_sub(opened_at)),
            cause: Some(cause),
        },
    );
}

/// Each change of the log from now on, folded together while nobody reads them.
pub(crate) fn changes() -> futures_channel::mpsc::Receiver<()> {
    let (sender, receiver) = futures_channel::mpsc::channel(0);
    WATCHERS.with(|watchers| watchers.borrow_mut().push(sender));
    receiver
}

fn notify_watchers() {
    WATCHERS.with(|watchers| {
        if let Ok(mut watchers) = watchers.try_borrow_mut() {
            watchers.retain_mut(|watcher| match watcher.try_send(()) {
                Ok(()) => true,
                Err(error) => error.is_full(),
            });
        }
    });
}

/// Asks for the log to go to the box now rather than after its usual gathering delay, as when the
/// page leaves the foreground or a session to the box just opened.
pub(crate) fn request_flush() {
    FLUSH_REQUESTED.set(true);
    notify_watchers();
}

/// Whether a flush was asked for since the last call.
pub(crate) fn take_flush_request() -> bool {
    FLUSH_REQUESTED.replace(false)
}

pub(crate) fn has_unsent() -> bool {
    with_log(|log| log.has_unsent()).unwrap_or_default()
}

pub(crate) fn pending_count() -> usize {
    with_log(|log| log.len()).unwrap_or_default()
}

/// The earliest unsent events, as many as one report carries, now on their way.
pub(crate) fn take_report() -> Option<pb::ReportClientEventsRequest> {
    let events = with_log(PendingLog::take_report)?;
    (!events.is_empty()).then_some(pb::ReportClientEventsRequest { events })
}

/// Forgets the events of the report the box received, or refused for good.
pub(crate) fn forget_sent() {
    if with_log(PendingLog::forget_sent).is_some() {
        schedule_persist();
    }
}

/// Keeps the events of a report that did not arrive for the next one.
pub(crate) fn keep_sent() {
    with_log(PendingLog::keep_sent);
}

fn schedule_persist() {
    PERSIST_PENDING.with(|pending| {
        let Ok(mut pending) = pending.try_borrow_mut() else {
            return;
        };
        if pending.is_none() && cfg!(target_arch = "wasm32") {
            *pending = Some(gloo_timers::callback::Timeout::new(
                PERSIST_SPACING_MS,
                persist_when_due,
            ));
        }
    });
}

fn persist_when_due() {
    PERSIST_PENDING.with(|pending| {
        if let Ok(mut pending) = pending.try_borrow_mut() {
            pending.take();
        }
    });
    persist_now();
}

/// Writes the log to browser storage now, as before the page may end.
pub(crate) fn persist_now() {
    let Some(text) = with_log(|log| log.encode()) else {
        return;
    };
    if let Some(storage) = storage() {
        let _ = storage.set_item(PENDING_LOG_STORAGE_KEY, &text);
    }
}

fn restore() -> PendingLog {
    storage()
        .and_then(|storage| storage.get_item(PENDING_LOG_STORAGE_KEY).ok().flatten())
        .map_or_default(|text| PendingLog::decode(&text))
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    crate::shared::browser_storage::local_storage()
}

#[cfg(not(target_arch = "wasm32"))]
fn storage() -> Option<web_sys::Storage> {
    None
}

#[cfg(target_arch = "wasm32")]
fn unix_now() -> ClientEventTime {
    ClientEventTime::from_unix_millis(
        num_traits::ToPrimitive::to_i64(&js_sys::Date::now()).unwrap_or_default(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn unix_now() -> ClientEventTime {
    ClientEventTime::from_unix_millis(0)
}

#[cfg(target_arch = "wasm32")]
fn monotonic_now() -> Millis {
    crate::shared::foreground::now_ms()
}

#[cfg(not(target_arch = "wasm32"))]
fn monotonic_now() -> Millis {
    0
}

#[cfg(target_arch = "wasm32")]
fn page_visibility() -> PageVisibility {
    let hidden = web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden());
    if hidden {
        PageVisibility::Hidden
    } else {
        PageVisibility::Visible
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn page_visibility() -> PageVisibility {
    PageVisibility::Visible
}

/// Two draws of 32 random bits, which keep the keys of one device's events apart.
#[cfg(target_arch = "wasm32")]
fn random_key() -> ClientEventKey {
    let draw = || {
        num_traits::ToPrimitive::to_u64(&(js_sys::Math::random() * 4_294_967_296.0))
            .unwrap_or_default()
    };
    ClientEventKey::new(draw() << 32 | draw())
}

#[cfg(not(target_arch = "wasm32"))]
fn random_key() -> ClientEventKey {
    thread_local! {
        static NEXT: Cell<u64> = const { Cell::new(0) };
    }
    ClientEventKey::new(NEXT.with(|next| next.replace(next.get().wrapping_add(1))))
}
