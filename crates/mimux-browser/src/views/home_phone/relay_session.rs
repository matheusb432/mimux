//! The home phone screen's own WebTransport session to the wake relay, apart from the session to
//! the box the app calls: it opens while the screen shows and the page is visible, asks for the
//! computers' state more often while checks are pending, and counts the session lost when a read
//! goes unanswered for [`PHONE_RELAY_READ_ANSWER_WAIT_MAX`]. A session that ran a while and
//! answered reopens at once and unseen, as the relay ends each one after a time; otherwise the
//! screen forgets the computers' last state, reopens after a growing delay, and tries the relay's
//! next URL when this one never answered. It waits while the app keeps no relay or certificate it
//! can pin for one a computer's answer brings, and closes once the page is hidden.

use std::{
    cell::RefCell,
    future::Future,
    pin::{Pin, pin},
    rc::Rc,
    time::Duration,
};

use futures_util::future::{AbortHandle, Abortable, Either, select};
use jiff::Timestamp;
use leptos::{prelude::*, task::spawn_local};
use mimux_models::{
    connections::wake_relay::{CertificateSha256, WakeRelay},
    phone_computer_list::PhoneComputerName,
    phone_relay::{
        PHONE_RELAY_CHECKING_READ_INTERVAL, PHONE_RELAY_PROTOCOL, PHONE_RELAY_READ_ANSWER_WAIT_MAX,
        PHONE_RELAY_READ_INTERVAL, PhoneComputerState, PhoneRelayClientFrame,
        PhoneRelayServerFrame, PhoneRelayState, PhoneWakeOutcome,
    },
};
use mimux_transport::Millis;
use mimux_wire::phone_relay::{
    PHONE_RELAY_FRAME_BYTES_MAX, phone_relay_client_frame_to_json,
    phone_relay_server_frame_from_json,
};
use num_traits::ToPrimitive as _;
use send_wrapper::SendWrapper;
use wasm_bindgen_futures::JsFuture;

use super::{
    computer_card::WakeNotice,
    kept_relay::{learned_from_relay, load_wake_relay, pinned_hashes, save_wake_relay},
};
use crate::shared::{
    deadline,
    foreground::now_ms,
    streaming::reconnect_backoff::ReconnectBackoff,
    wall_clock,
    web_transport::{
        self, FrameLimits, FrameSender, FramedStream, WebTransport, WebTransportError,
    },
};

/// How long a session or a stream has to open, as the main session's.
const OPEN_TIMEOUT_MS: u64 = mimux_transport::limits::STREAM_CONNECTION_OPEN_TIMEOUT_MS;
const RETRY_DELAY_INITIAL_MS: u32 = 2_000;
const RETRY_DELAY_MAX_MS: u32 = 16_000;
/// How often the screen reads the kept relay again while it waits for one it can reach, which a
/// computer's answer may bring at any time.
const RELAY_REPLAN_INTERVAL_MS: u32 = 5_000;
const RELAY_FRAME_LIMITS: FrameLimits = FrameLimits {
    frame_bytes_max: PHONE_RELAY_FRAME_BYTES_MAX,
    queue_bytes_max: PHONE_RELAY_FRAME_BYTES_MAX * 4,
};

/// How the screen's session to the relay stands.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum RelayConnection {
    /// No computer has named a wake relay to this app yet.
    NoRelay,
    /// This page cannot open WebTransport sessions.
    Unsupported,
    /// None of the certificates the app keeps is valid now, so a session cannot pin one.
    CertificatesStale,
    #[default]
    Connecting,
    Connected,
    /// The session did not open, or went silent.
    Unreachable,
    /// The relay speaks another protocol version.
    OtherVersion,
}

impl RelayConnection {
    /// Names the state for styles and browser checks, independent of the displayed words.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NoRelay => "no-relay",
            Self::Unsupported => "unsupported",
            Self::CertificatesStale => "certificates-stale",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Unreachable => "unreachable",
            Self::OtherVersion => "other-version",
        }
    }

    /// Whether the screen also links to the relay's own page, which the browser opens without
    /// WebTransport or this protocol.
    pub(crate) const fn offers_relay_page(self) -> bool {
        matches!(
            self,
            Self::Unsupported | Self::CertificatesStale | Self::Unreachable | Self::OtherVersion
        )
    }

    /// Whether the screen offers to open a session again at once.
    pub(crate) const fn offers_retry(self) -> bool {
        matches!(self, Self::Unreachable | Self::OtherVersion)
    }
}

/// What a session attempt at a moment does.
#[derive(Clone, Debug, Eq, PartialEq)]
enum SessionPlan {
    /// No session can open on this page.
    Stop(RelayConnection),
    /// No session can open until the app learns a relay or certificates.
    Await(RelayConnection),
    Connect {
        url: String,
        hashes: Vec<CertificateSha256>,
    },
}

/// Decides whether a session to `relay` can open on a page that `supports` WebTransport, whose
/// clock reads `now`, and at which of the relay's URLs, which `route` counts through.
fn session_plan(
    relay: Option<&WakeRelay>,
    supports: bool,
    now: Timestamp,
    route: usize,
) -> SessionPlan {
    let Some(relay) = relay else {
        return SessionPlan::Await(RelayConnection::NoRelay);
    };
    if !supports {
        return SessionPlan::Stop(RelayConnection::Unsupported);
    }
    let hashes = pinned_hashes(relay, now);
    if hashes.is_empty() {
        return SessionPlan::Await(RelayConnection::CertificatesStale);
    }
    let urls = relay.session_urls();
    let Some(url) = route
        .checked_rem(urls.len())
        .and_then(|index| urls.into_iter().nth(index))
    else {
        return SessionPlan::Await(RelayConnection::NoRelay);
    };
    SessionPlan::Connect { url, hashes }
}

/// How long a session runs before its end reopens it unseen, which bounds how often a relay that
/// keeps ending sessions has them reopened that way.
const QUIET_REOPEN_SESSION_AGE_MS_MIN: Millis = 10_000;

/// What the screen does once a session ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AfterLost {
    /// Reopen at once, keeping the last state and the Connected label, as after the relay ended a
    /// session that ran its course or made room for another.
    ReopenQuietly,
    /// Show the relay unreachable and reopen after the backoff, at the relay's next URL when this
    /// one never answered.
    Retry { next_url: bool },
}

/// What follows the end of a session open for `open_ms` that `answered` a read or not.
const fn after_lost(answered: bool, open_ms: Millis) -> AfterLost {
    if answered && open_ms >= QUIET_REOPEN_SESSION_AGE_MS_MIN {
        AfterLost::ReopenQuietly
    } else {
        AfterLost::Retry {
            next_url: !answered,
        }
    }
}

/// When the watch stream asks for the state next, and when it gives up on an answer. The hello
/// counts as the first read, since the relay answers it with the state.
#[derive(Clone, Copy, Debug)]
struct ReadClock {
    /// When the unanswered read went out, while one waits.
    waiting_since: Option<Millis>,
    read_due: Millis,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadStep {
    Send,
    Wait { ms: Millis },
    Lost,
}

impl ReadClock {
    const fn hello_sent(now: Millis) -> Self {
        Self {
            waiting_since: Some(now),
            read_due: now,
        }
    }

    const fn read_sent(&mut self, now: Millis) {
        self.waiting_since = Some(now);
    }

    fn answered(&mut self, now: Millis, checking: bool) {
        // The relay starts the probes as it takes the first snapshot.
        let interval = if checking {
            PHONE_RELAY_CHECKING_READ_INTERVAL
        } else {
            PHONE_RELAY_READ_INTERVAL
        };
        self.waiting_since = None;
        self.read_due = now.saturating_add(duration_ms(interval));
    }

    fn next(&self, now: Millis) -> ReadStep {
        let wait_max = duration_ms(PHONE_RELAY_READ_ANSWER_WAIT_MAX);
        match self.waiting_since {
            Some(sent) if now.saturating_sub(sent) >= wait_max => ReadStep::Lost,
            Some(sent) => ReadStep::Wait {
                ms: sent.saturating_add(wait_max).saturating_sub(now),
            },
            None if now >= self.read_due => ReadStep::Send,
            None => ReadStep::Wait {
                ms: self.read_due.saturating_sub(now),
            },
        }
    }
}

fn duration_ms(duration: Duration) -> Millis {
    duration.as_millis().to_u64().unwrap_or(Millis::MAX)
}

/// The relay's last state and when it arrived.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReceivedState {
    pub(crate) state: PhoneRelayState,
    pub(crate) received_at: Millis,
}

/// A wake this page asked the relay for: in flight, sent at a moment, or answered at a moment with
/// something other than sending it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PageWake {
    Asking,
    Sent { at: Millis },
    Answered { notice: WakeNotice, at: Millis },
}

/// The screen's session to the relay and what it learned, for as long as its owner lives.
#[derive(Clone, Copy)]
pub(crate) struct RelaySession {
    pub(crate) connection: RwSignal<RelayConnection>,
    pub(crate) relay: RwSignal<Option<WakeRelay>>,
    pub(crate) state: RwSignal<Option<ReceivedState>>,
    pub(crate) wakes: RwSignal<Vec<(PhoneComputerName, PageWake)>>,
    attempt: RwSignal<u32>,
    task: StoredValue<Option<AbortHandle>>,
    transport: StoredValue<SendWrapper<Rc<RefCell<Option<WebTransport>>>>>,
}

impl RelaySession {
    /// Follows the relay while the page is visible, from now until the calling owner goes.
    pub(crate) fn follow() -> Self {
        let session = Self {
            connection: RwSignal::new(RelayConnection::Connecting),
            relay: RwSignal::new(load_wake_relay()),
            state: RwSignal::new(None),
            wakes: RwSignal::new(Vec::new()),
            attempt: RwSignal::new(0),
            task: StoredValue::new(None),
            transport: StoredValue::new(SendWrapper::new(Rc::new(RefCell::new(None)))),
        };
        let visible = RwSignal::new(!document().hidden());
        let _ = leptos_use_event_listener::use_event_listener(
            document(),
            leptos::ev::visibilitychange,
            move |_| visible.set(!document().hidden()),
        );
        let _ = leptos_use_event_listener::use_event_listener(
            window(),
            leptos::ev::pagehide,
            move |_| visible.set(false),
        );
        let _ = leptos_use_event_listener::use_event_listener(
            window(),
            leptos::ev::pageshow,
            move |_| visible.set(!document().hidden()),
        );
        Effect::new(move || {
            let visible = visible.get();
            session.attempt.track();
            session.stop();
            if visible {
                session.start();
            }
        });
        on_cleanup(move || session.stop());
        session
    }

    /// Opens a new session at once, as after the user asked to try again.
    pub(crate) fn retry(self) {
        self.attempt
            .update(|attempt| *attempt = attempt.wrapping_add(1));
    }

    /// Asks the relay to wake `computer` on its own stream, and keeps what it answered.
    pub(crate) fn wake(self, computer: PhoneComputerName) {
        let transport = self
            .transport
            .with_value(|transport| transport.borrow().clone());
        self.record_wake(&computer, PageWake::Asking);
        spawn_local(async move {
            let outcome = match transport {
                Some(transport) => ask_to_wake(&transport, &computer).await.ok(),
                None => None,
            };
            let at = now_ms();
            let wake = match outcome.map(WakeNotice::after) {
                Some(None) => PageWake::Sent { at },
                Some(Some(notice)) => PageWake::Answered { notice, at },
                None => PageWake::Answered {
                    notice: WakeNotice::Unanswered,
                    at,
                },
            };
            self.record_wake(&computer, wake);
        });
    }

    fn record_wake(self, computer: &PhoneComputerName, wake: PageWake) {
        self.wakes.try_update(|wakes| {
            wakes.retain(|(name, _)| name != computer);
            wakes.push((computer.clone(), wake));
        });
    }

    fn start(self) {
        let (abort, registration) = AbortHandle::new_pair();
        self.task.set_value(Some(abort));
        spawn_local(async move {
            let _ = Abortable::new(self.run(), registration).await;
        });
    }

    fn stop(self) {
        if let Some(abort) = self.task.try_update_value(Option::take).flatten() {
            abort.abort();
        }
        self.close_transport();
    }

    fn close_transport(self) {
        let transport = self
            .transport
            .try_with_value(|transport| transport.borrow_mut().take())
            .flatten();
        if let Some(transport) = transport {
            transport.close();
        }
    }

    async fn run(self) {
        let mut backoff = ReconnectBackoff::new(RETRY_DELAY_INITIAL_MS, RETRY_DELAY_MAX_MS);
        let mut route = 0_usize;
        loop {
            let relay = load_wake_relay();
            if self
                .relay
                .try_with_untracked(|shown| *shown != relay)
                .unwrap_or_default()
            {
                self.relay.try_set(relay.clone());
            }
            let (url, hashes) = match session_plan(
                relay.as_ref(),
                web_transport::available(),
                wall_clock::now(),
                route,
            ) {
                SessionPlan::Stop(connection) => {
                    self.lost(connection);
                    return;
                }
                SessionPlan::Await(connection) => {
                    self.lost(connection);
                    gloo_timers::future::TimeoutFuture::new(RELAY_REPLAN_INTERVAL_MS).await;
                    continue;
                }
                SessionPlan::Connect { url, hashes } => (url, hashes),
            };
            if self.connection.get_untracked() != RelayConnection::Connected {
                self.connection.try_set(RelayConnection::Connecting);
            }
            let opened_at = now_ms();
            let end = self.watch(&url, &hashes).await;
            self.close_transport();
            let answered = match end {
                WatchEnd::OtherVersion => {
                    self.lost(RelayConnection::OtherVersion);
                    return;
                }
                WatchEnd::Lost { answered } => answered,
            };
            let open_ms = now_ms().saturating_sub(opened_at);
            let AfterLost::Retry { next_url } = after_lost(answered, open_ms) else {
                continue;
            };
            route = route.wrapping_add(usize::from(next_url));
            self.lost(RelayConnection::Unreachable);
            let delay = backoff.delay_after(answered.then_some(open_ms));
            gloo_timers::future::TimeoutFuture::new(delay).await;
        }
    }

    /// Shows `connection` without the relay's last state, which no longer tells what the
    /// computers do, nor the answers to earlier wakes.
    fn lost(self, connection: RelayConnection) {
        self.connection.try_set(connection);
        self.state.try_set(None);
        let answered = |wake: &PageWake| matches!(wake, PageWake::Answered { .. });
        if self
            .wakes
            .try_with_untracked(|wakes| wakes.iter().any(|(_, wake)| answered(wake)))
            .unwrap_or_default()
        {
            self.wakes
                .try_update(|wakes| wakes.retain(|(_, wake)| !answered(wake)));
        }
    }

    /// Opens a session to `url` and follows its watch stream until it ends.
    async fn watch(self, url: &str, hashes: &[CertificateSha256]) -> WatchEnd {
        let lost = WatchEnd::Lost { answered: false };
        let Ok(transport) =
            web_transport::connect(url, hashes.iter().map(|hash| hash.as_bytes().as_slice()))
        else {
            return lost;
        };
        self.transport
            .with_value(|slot| *slot.borrow_mut() = Some(transport.clone()));
        let ready = deadline::bounded(
            async {
                JsFuture::from(transport.ready())
                    .await
                    .map_err(|_| WebTransportError::Network)
            },
            OPEN_TIMEOUT_MS,
            || WebTransportError::TimedOut,
        )
        .await;
        if ready.is_err() {
            return lost;
        }
        let Ok(stream) = web_transport::create_stream(&transport, OPEN_TIMEOUT_MS).await else {
            return lost;
        };
        let Ok(mut watch) = FramedStream::start(&stream, RELAY_FRAME_LIMITS) else {
            return lost;
        };
        let sender = watch.sender.clone();
        let Some(hello) = client_frame(&PhoneRelayClientFrame::Hello {
            protocol: PHONE_RELAY_PROTOCOL,
        }) else {
            return lost;
        };
        let Some(read) = client_frame(&PhoneRelayClientFrame::Read) else {
            return lost;
        };
        if sender.send(&hello).is_err() {
            return lost;
        }
        let mut clock = ReadClock::hello_sent(now_ms());
        let mut answered = false;
        loop {
            let next_frame = pin!(watch.next());
            let Some(Ok(Some(payload))) =
                read_until_answered(next_frame, &mut clock, &sender, &read).await
            else {
                return WatchEnd::Lost { answered };
            };
            match phone_relay_server_frame_from_json(&payload) {
                Ok(PhoneRelayServerFrame::Certificates(reported)) => {
                    self.learn_certificates(&reported);
                }
                Ok(PhoneRelayServerFrame::State(state)) => {
                    let now = now_ms();
                    let checking = state
                        .computers()
                        .iter()
                        .any(|computer| computer.state == PhoneComputerState::Checking);
                    clock.answered(now, checking);
                    answered = true;
                    self.state.try_set(Some(ReceivedState {
                        state,
                        received_at: now,
                    }));
                    self.connection.try_set(RelayConnection::Connected);
                }
                Ok(PhoneRelayServerFrame::Unsupported { .. }) => return WatchEnd::OtherVersion,
                Ok(PhoneRelayServerFrame::WakeOutcome(_)) => {}
                Err(_) => return WatchEnd::Lost { answered },
            }
        }
    }

    /// Keeps the listener and certificates the relay reported, for the relay the app still keeps.
    fn learn_certificates(self, reported: &mimux_models::phone_relay::PhoneRelayCertificates) {
        let Some(kept) = load_wake_relay() else {
            return;
        };
        let session_relay = self.relay.get_untracked();
        if session_relay.as_ref().map(|relay| &relay.address) != Some(&kept.address) {
            return;
        }
        let learned = learned_from_relay(&kept, reported);
        if learned != kept {
            save_wake_relay(Some(&learned));
            self.relay.try_set(Some(learned));
        }
    }
}

enum WatchEnd {
    /// The session failed or went silent; `answered` once it carried a state first.
    Lost {
        answered: bool,
    },
    OtherVersion,
}

/// Opens a wake stream on `transport`, asks for `computer` and reads the one outcome.
async fn ask_to_wake(
    transport: &WebTransport,
    computer: &PhoneComputerName,
) -> Result<PhoneWakeOutcome, WebTransportError> {
    let wake = client_frame(&PhoneRelayClientFrame::Wake {
        computer: computer.clone(),
    })
    .ok_or(WebTransportError::Network)?;
    deadline::bounded(
        async {
            let stream = web_transport::create_stream(transport, OPEN_TIMEOUT_MS).await?;
            let mut framed = FramedStream::start(&stream, RELAY_FRAME_LIMITS)?;
            framed.sender.send(&wake)?;
            let payload = framed.next().await?.ok_or(WebTransportError::Truncated)?;
            match phone_relay_server_frame_from_json(&payload) {
                Ok(PhoneRelayServerFrame::WakeOutcome(outcome)) => Ok(outcome),
                _ => Err(WebTransportError::Network),
            }
        },
        duration_ms(PHONE_RELAY_READ_ANSWER_WAIT_MAX),
        || WebTransportError::TimedOut,
    )
    .await
}

fn client_frame(frame: &PhoneRelayClientFrame) -> Option<Vec<u8>> {
    phone_relay_client_frame_to_json(frame).ok()
}

/// Waits for `next_frame`, asking for the state whenever `clock` says to; none once a read went
/// unanswered or could not be sent. Keeping the one frame future across waits keeps a frame from
/// being lost to a timer.
async fn read_until_answered<F>(
    mut next_frame: Pin<&mut F>,
    clock: &mut ReadClock,
    sender: &FrameSender,
    read: &[u8],
) -> Option<F::Output>
where
    F: Future,
{
    loop {
        let wait_ms = match clock.next(now_ms()) {
            ReadStep::Lost => return None,
            ReadStep::Send => {
                sender.send(read).ok()?;
                clock.read_sent(now_ms());
                continue;
            }
            ReadStep::Wait { ms } => ms,
        };
        let timer =
            gloo_timers::future::TimeoutFuture::new(u32::try_from(wait_ms).unwrap_or(u32::MAX));
        if let Either::Left((frame, _)) = select(next_frame.as_mut(), timer).await {
            return Some(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::wake_relay::{
        WakeRelayAddress, WakeRelayCertificate, WakeRelayCertificates,
    };

    use super::*;

    fn relay(certificates: Vec<WakeRelayCertificate>, listen: Option<&str>) -> WakeRelay {
        WakeRelay {
            address: WakeRelayAddress::parse("http://home-phone:7979/").unwrap(),
            listen: listen.map(|listen| listen.parse().unwrap()),
            certificates: WakeRelayCertificates::try_new(certificates).unwrap(),
        }
    }

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + second).unwrap()
    }

    #[test]
    fn a_session_waits_for_a_relay_and_opens_only_on_a_capable_page_with_a_valid_certificate() {
        let certificate =
            WakeRelayCertificate::try_new(CertificateSha256::new([9; 32]), at(0), at(100)).unwrap();
        let kept = relay(vec![certificate], Some("100.64.0.7:7979"));
        for supports in [true, false] {
            assert_eq!(
                session_plan(None, supports, at(10), 0),
                SessionPlan::Await(RelayConnection::NoRelay)
            );
        }
        assert_eq!(
            session_plan(Some(&kept), false, at(10), 0),
            SessionPlan::Stop(RelayConnection::Unsupported)
        );
        assert_eq!(
            session_plan(Some(&kept), true, at(101), 0),
            SessionPlan::Await(RelayConnection::CertificatesStale)
        );
        assert_eq!(
            session_plan(Some(&kept), true, at(10), 0),
            SessionPlan::Connect {
                url: "https://100.64.0.7:7979/relay".to_owned(),
                hashes: vec![CertificateSha256::new([9; 32])],
            }
        );
    }

    #[test]
    fn each_route_takes_the_relays_next_url_and_comes_back_round() {
        let certificate =
            WakeRelayCertificate::try_new(CertificateSha256::new([9; 32]), at(0), at(100)).unwrap();
        let url_on = |listen: Option<&str>, route| match session_plan(
            Some(&relay(vec![certificate], listen)),
            true,
            at(10),
            route,
        ) {
            SessionPlan::Connect { url, .. } => Some(url),
            SessionPlan::Stop(_) | SessionPlan::Await(_) => None,
        };
        let listen = Some("100.64.0.7:7979");
        assert_eq!(
            url_on(listen, 0).as_deref(),
            Some("https://100.64.0.7:7979/relay")
        );
        assert_eq!(
            url_on(listen, 1).as_deref(),
            Some("https://home-phone:7979/relay")
        );
        assert_eq!(
            url_on(listen, 2).as_deref(),
            Some("https://100.64.0.7:7979/relay")
        );
        assert_eq!(
            url_on(None, 1).as_deref(),
            Some("https://home-phone:7979/relay")
        );
    }

    #[test]
    fn a_session_that_ran_and_answered_reopens_unseen_and_one_that_never_answered_moves_on() {
        let ran = QUIET_REOPEN_SESSION_AGE_MS_MIN;
        assert_eq!(after_lost(true, ran), AfterLost::ReopenQuietly);
        assert_eq!(
            after_lost(true, ran - 1),
            AfterLost::Retry { next_url: false },
            "a relay that ends each session at once is shown unreachable"
        );
        for open_ms in [0, ran] {
            assert_eq!(
                after_lost(false, open_ms),
                AfterLost::Retry { next_url: true }
            );
        }
    }

    #[test]
    fn the_relay_page_is_offered_only_when_this_screen_cannot_reach_the_relay_itself() {
        for (connection, offered) in [
            (RelayConnection::NoRelay, false),
            (RelayConnection::Unsupported, true),
            (RelayConnection::CertificatesStale, true),
            (RelayConnection::Connecting, false),
            (RelayConnection::Connected, false),
            (RelayConnection::Unreachable, true),
            (RelayConnection::OtherVersion, true),
        ] {
            assert_eq!(connection.offers_relay_page(), offered, "{connection:?}");
        }
    }

    #[test]
    fn another_try_is_offered_once_a_session_failed_or_met_another_version() {
        for (connection, offered) in [
            (RelayConnection::NoRelay, false),
            (RelayConnection::Unsupported, false),
            (RelayConnection::CertificatesStale, false),
            (RelayConnection::Connecting, false),
            (RelayConnection::Connected, false),
            (RelayConnection::Unreachable, true),
            (RelayConnection::OtherVersion, true),
        ] {
            assert_eq!(connection.offers_retry(), offered, "{connection:?}");
        }
    }

    #[test]
    fn a_pending_check_gets_a_quick_follow_up_then_normal_reads_resume() {
        let mut clock = ReadClock::hello_sent(0);
        clock.answered(100, true);
        assert_eq!(clock.next(300), ReadStep::Send);
        clock.read_sent(300);
        clock.answered(400, false);
        assert_eq!(clock.next(600), ReadStep::Wait { ms: 1_800 });
    }

    #[test]
    fn reads_follow_each_answer_after_the_interval_and_a_silent_read_loses_the_session() {
        let mut clock = ReadClock::hello_sent(1_000);
        assert_eq!(clock.next(1_000), ReadStep::Wait { ms: 6_000 });
        assert_eq!(clock.next(7_000), ReadStep::Lost);
        clock.answered(1_500, false);
        assert_eq!(clock.next(2_000), ReadStep::Wait { ms: 1_500 });
        assert_eq!(clock.next(3_500), ReadStep::Send);
        clock.read_sent(3_500);
        assert_eq!(clock.next(9_000), ReadStep::Wait { ms: 500 });
        assert_eq!(clock.next(9_500), ReadStep::Lost);
    }
}
