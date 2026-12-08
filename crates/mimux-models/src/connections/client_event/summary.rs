//! Counts over a stretch of a device's events, which tell connection trouble at a glance.

use std::time::Duration;

use super::{
    ClientEvent, ClientEventKind, ClientEventTime, LoggedSeverity, PageVisibility,
    RETURN_LOSS_WINDOW, ReportingDevice, SessionClose, SessionOpenInterruption, SessionOpenStage,
    StoredClientEvent, TerminalFailureCause,
};

/// What a stretch of one device's events holds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClientEventTally {
    pub events: u32,
    pub page_starts: u32,
    pub sessions_opened: u32,
    pub open_failures_at_bootstrap: u32,
    pub open_failures_at_handshake: u32,
    /// The open failures that ran out of time rather than failing.
    pub open_timeouts: u32,
    /// Opens the page gave up before they opened or failed.
    pub opens_abandoned: u32,
    /// Sessions lost without a close while the page was in the foreground. As for those it gave up
    /// on, one recorded as visible within [`RETURN_LOSS_WINDOW`] of the page's return counts as
    /// hidden.
    pub sessions_lost_visible: u32,
    pub sessions_lost_hidden: u32,
    /// Sessions the page gave up on while in the foreground.
    pub sessions_unresponsive_visible: u32,
    pub sessions_unresponsive_hidden: u32,
    /// Terminal stream attempts that failed to open.
    pub terminal_open_failures: u32,
    /// Terminals that stopped connecting after losing their connection, rather than refused.
    pub terminals_failed: u32,
    pub gateway_moves: u32,
    pub service_worker_fallbacks: u32,
    pub panics: u32,
    /// Logged errors, each repeat counted.
    pub errors: u32,
    pub warnings: u32,
    /// How long the page was in the foreground, from its starts, hides, and returns. A page that
    /// ended in the foreground counts until its last event.
    pub visible: Duration,
}

impl ClientEventTally {
    /// Tallies `events`, which may come in any order.
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a ClientEvent>) -> Self {
        let mut events = events.into_iter().collect::<Vec<_>>();
        events.sort_by_key(|event| event.occurred_at);
        let mut tally = Self::default();
        let mut visible = VisibleSpans::default();
        for (index, event) in events.iter().enumerate() {
            let page = page_when_happened(&events, index);
            tally.events = tally.events.saturating_add(1);
            visible.follow(event, page);
            tally.count(&event.kind, page);
        }
        tally.visible = visible.total();
        tally
    }

    fn count(&mut self, kind: &ClientEventKind, page: PageVisibility) {
        let add = |count: &mut u32, by: u32| *count = count.saturating_add(by);
        match kind {
            ClientEventKind::PageStarted(_) => add(&mut self.page_starts, 1),
            ClientEventKind::SessionOpened { .. } => add(&mut self.sessions_opened, 1),
            ClientEventKind::SessionOpenFailed {
                stage, timed_out, ..
            } => {
                match stage {
                    SessionOpenStage::Bootstrap => add(&mut self.open_failures_at_bootstrap, 1),
                    SessionOpenStage::Handshake => add(&mut self.open_failures_at_handshake, 1),
                }
                if *timed_out {
                    add(&mut self.open_timeouts, 1);
                }
            }
            ClientEventKind::SessionOpenInterrupted {
                interruption: SessionOpenInterruption::Abandoned,
                ..
            } => add(&mut self.opens_abandoned, 1),
            ClientEventKind::TerminalOpenFailed { .. } => add(&mut self.terminal_open_failures, 1),
            ClientEventKind::TerminalFailed {
                cause: TerminalFailureCause::RetriesSpent | TerminalFailureCause::ConnectionLost,
            } => add(&mut self.terminals_failed, 1),
            ClientEventKind::SessionClosed {
                close: SessionClose::Lost { .. },
                ..
            } => match page {
                PageVisibility::Visible => add(&mut self.sessions_lost_visible, 1),
                PageVisibility::Hidden => add(&mut self.sessions_lost_hidden, 1),
            },
            ClientEventKind::SessionUnresponsive { .. } => match page {
                PageVisibility::Visible => add(&mut self.sessions_unresponsive_visible, 1),
                PageVisibility::Hidden => add(&mut self.sessions_unresponsive_hidden, 1),
            },
            ClientEventKind::GatewayMoved { .. } => add(&mut self.gateway_moves, 1),
            ClientEventKind::ServiceWorkerFallback { .. } => {
                add(&mut self.service_worker_fallbacks, 1);
            }
            ClientEventKind::Panic { .. } => add(&mut self.panics, 1),
            ClientEventKind::Logged {
                severity, repeats, ..
            } => {
                let occurrences = repeats.saturating_add(1);
                match severity {
                    LoggedSeverity::Error => add(&mut self.errors, occurrences),
                    LoggedSeverity::Warning => add(&mut self.warnings, occurrences),
                }
            }
            ClientEventKind::PageHidden
            | ClientEventKind::PageShown { .. }
            | ClientEventKind::SessionOpenInterrupted {
                interruption: SessionOpenInterruption::PageHidden,
                ..
            }
            | ClientEventKind::SessionClosed {
                close: SessionClose::Clean { .. },
                ..
            }
            | ClientEventKind::TerminalFailed {
                cause: TerminalFailureCause::Rejected,
            }
            | ClientEventKind::BoxGoingDown { .. } => {}
        }
    }
}

/// Where the page was as `events[index]`, of events earliest first, happened: as recorded, save for
/// a session recorded as dropped in the foreground that the page's return found.
fn page_when_happened(events: &[&ClientEvent], index: usize) -> PageVisibility {
    let event = events[index];
    let Some(lifetime) = event.kind.dropped_session_lifetime() else {
        return event.page;
    };
    let moves_page = |other: &&&ClientEvent| {
        matches!(
            other.kind,
            ClientEventKind::PageStarted(_)
                | ClientEventKind::PageHidden
                | ClientEventKind::PageShown { .. }
        )
    };
    let returned = |other: &&ClientEvent| matches!(other.kind, ClientEventKind::PageShown { .. });
    let since = |later: &ClientEvent, earlier: &ClientEvent| {
        later
            .occurred_at
            .saturating_duration_since(earlier.occurred_at)
    };
    let returned_before = events[..index]
        .iter()
        .rev()
        .take_while(|other| since(event, other) < RETURN_LOSS_WINDOW)
        .find(moves_page)
        // A session that opened after the return was dropped in use.
        .is_some_and(|other| returned(other) && since(event, other) <= lifetime);
    let returned_after = events[index + 1..]
        .iter()
        .take_while(|other| since(other, event) < RETURN_LOSS_WINDOW)
        .find(moves_page)
        .is_some_and(returned);
    if returned_before || returned_after {
        PageVisibility::Hidden
    } else {
        event.page
    }
}

/// The stretches a page spent in the foreground, from its starts, hides, and returns.
#[derive(Default)]
struct VisibleSpans {
    since: Option<ClientEventTime>,
    last: Option<ClientEventTime>,
    total: Duration,
}

impl VisibleSpans {
    fn close_at(&mut self, at: Option<ClientEventTime>) {
        if let (Some(since), Some(at)) = (self.since.take(), at) {
            self.total += at.saturating_duration_since(since);
        }
    }

    fn follow(&mut self, event: &ClientEvent, page: PageVisibility) {
        match event.kind {
            ClientEventKind::PageHidden => self.close_at(Some(event.occurred_at)),
            // The page before ended at its last event, however long ago that was.
            ClientEventKind::PageStarted(_) => self.close_at(self.last),
            _ => {}
        }
        if self.since.is_none()
            && page == PageVisibility::Visible
            && !matches!(event.kind, ClientEventKind::PageHidden)
        {
            self.since = Some(event.occurred_at);
        }
        self.last = Some(event.occurred_at);
    }

    fn total(mut self) -> Duration {
        self.close_at(self.last);
        self.total
    }
}

/// One device's events and their tally.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceEvents<'a> {
    pub device: Option<&'a ReportingDevice>,
    /// The device's events, earliest first.
    pub events: Vec<&'a StoredClientEvent>,
    pub tally: ClientEventTally,
}

/// Groups `events` by the device that reported them, in the order the devices first appear.
#[must_use]
pub fn events_by_device(events: &[StoredClientEvent]) -> Vec<DeviceEvents<'_>> {
    let mut groups: Vec<DeviceEvents<'_>> = Vec::new();
    for stored in events {
        let device_id = stored.device.as_ref().map(|device| &device.id);
        match groups
            .iter_mut()
            .find(|group| group.device.map(|device| &device.id) == device_id)
        {
            Some(group) => group.events.push(stored),
            None => groups.push(DeviceEvents {
                device: stored.device.as_ref(),
                events: vec![stored],
                tally: ClientEventTally::default(),
            }),
        }
    }
    for group in &mut groups {
        group
            .events
            .sort_by_key(|stored| (stored.event.occurred_at, stored.id));
        group.tally =
            ClientEventTally::from_events(group.events.iter().map(|stored| &stored.event));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::{
        client_event::{ClientEventKey, ClientEventText, TerminalOpenStage},
        client_start::{ClientStart, PageNavigation, PreviousPageEnd},
    };

    fn at(seconds: i64, page: PageVisibility, kind: ClientEventKind) -> ClientEvent {
        ClientEvent {
            key: ClientEventKey::new(seconds.unsigned_abs()),
            occurred_at: ClientEventTime::from_unix_millis(seconds * 1_000),
            page,
            gateway: None,
            kind,
        }
    }

    fn started() -> ClientEventKind {
        ClientEventKind::PageStarted(ClientStart {
            navigation: PageNavigation::Navigate,
            previous_page_end: PreviousPageEnd::None,
            restart_reason: None,
        })
    }

    fn lost() -> ClientEventKind {
        ClientEventKind::SessionClosed {
            lifetime: Duration::from_secs(60),
            close: SessionClose::Lost {
                message: ClientEventText::cut("Connection lost."),
            },
        }
    }

    #[test]
    fn visible_time_runs_from_each_start_or_return_to_the_next_hide() {
        use PageVisibility::{Hidden, Visible};
        let events = [
            at(0, Visible, started()),
            at(100, Hidden, ClientEventKind::PageHidden),
            at(
                400,
                Visible,
                ClientEventKind::PageShown {
                    hidden_for: Duration::from_secs(300),
                },
            ),
            at(450, Visible, lost()),
            // A page that ended in the foreground counts until its last event, not until the next
            // page started.
            at(2_000, Visible, started()),
            at(2_010, Hidden, ClientEventKind::PageHidden),
        ];

        let tally = ClientEventTally::from_events(events.iter().rev());

        assert_eq!(tally.visible, Duration::from_secs(100 + 50 + 10));
        assert_eq!(tally.events, 6);
        assert_eq!(tally.page_starts, 2);
        assert_eq!(tally.sessions_lost_visible, 1);
    }

    fn at_millis(millis: i64, kind: ClientEventKind) -> ClientEvent {
        ClientEvent {
            occurred_at: ClientEventTime::from_unix_millis(millis),
            ..at(millis, PageVisibility::Visible, kind)
        }
    }

    fn hidden(millis: i64) -> ClientEvent {
        ClientEvent {
            page: PageVisibility::Hidden,
            ..at_millis(millis, ClientEventKind::PageHidden)
        }
    }

    fn shown() -> ClientEventKind {
        ClientEventKind::PageShown {
            hidden_for: Duration::from_secs(20),
        }
    }

    fn lost_after(lifetime: Duration) -> ClientEventKind {
        ClientEventKind::SessionClosed {
            lifetime,
            close: SessionClose::Lost {
                message: ClientEventText::default(),
            },
        }
    }

    /// How many sessions `events` count as dropped in use and hidden, with each drop a loss and
    /// then a session given up on, which count alike.
    fn drops(events: &[ClientEvent]) -> (u32, u32) {
        let lost = ClientEventTally::from_events(events.iter().rev());
        let given_up = events
            .iter()
            .map(|event| match event.kind.dropped_session_lifetime() {
                Some(lifetime) => ClientEvent {
                    kind: ClientEventKind::SessionUnresponsive {
                        lifetime,
                        cause: None,
                    },
                    ..event.clone()
                },
                None => event.clone(),
            })
            .collect::<Vec<_>>();
        let given_up = ClientEventTally::from_events(&given_up);
        assert_eq!(
            (
                given_up.sessions_unresponsive_visible,
                given_up.sessions_unresponsive_hidden
            ),
            (lost.sessions_lost_visible, lost.sessions_lost_hidden),
            "sessions given up on count as lost ones do"
        );
        (lost.sessions_lost_visible, lost.sessions_lost_hidden)
    }

    #[test]
    fn a_session_recorded_as_dropped_in_use_around_a_return_counts_as_hidden() {
        let long = || lost_after(Duration::from_secs(60));
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, long()),
                at_millis(20_300, shown()),
            ]),
            (0, 1),
            "found before the page told its return"
        );
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, shown()),
                at_millis(20_500, long()),
            ]),
            (0, 1),
            "found just after"
        );
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, shown()),
                at_millis(20_000, long()),
            ]),
            (0, 1),
            "found in the same millisecond"
        );
    }

    #[test]
    fn a_session_dropped_in_use_counts_as_visible_near_hides_and_returns() {
        let long = || lost_after(Duration::from_secs(60));
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, shown()),
                at_millis(22_000, long()),
            ]),
            (1, 0),
            "long after the return"
        );
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, shown()),
                at_millis(20_800, lost_after(Duration::from_millis(400))),
            ]),
            (1, 0),
            "of a session that opened after the return"
        );
        assert_eq!(
            drops(&[
                at_millis(20_000, long()),
                hidden(20_100),
                at_millis(20_400, shown()),
            ]),
            (1, 0),
            "before the page left"
        );
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(50_000, long()),
                hidden(70_000),
                at_millis(120_000, shown()),
            ]),
            (1, 0),
            "when the box kept the page's hides but another box its returns"
        );
        assert_eq!(
            drops(&[
                hidden(0),
                at_millis(20_000, shown()),
                at_millis(20_400, started()),
                at_millis(20_500, long()),
            ]),
            (1, 0),
            "in a page that started after the return"
        );
    }

    #[test]
    fn time_in_the_foreground_starts_at_the_return_rather_than_at_the_loss_it_found() {
        let events = [
            hidden(0),
            at_millis(20_000, lost_after(Duration::from_secs(60))),
            at_millis(20_300, shown()),
            hidden(21_300),
        ];
        assert_eq!(
            ClientEventTally::from_events(&events).visible,
            Duration::from_secs(1)
        );
    }

    #[test]
    fn failures_count_by_stage_and_losses_by_visibility() {
        use PageVisibility::{Hidden, Visible};
        let failed = |stage, timed_out| ClientEventKind::SessionOpenFailed {
            stage,
            timed_out,
            after: Duration::from_secs(5),
            message: ClientEventText::default(),
        };
        let events = [
            at(1, Visible, failed(SessionOpenStage::Bootstrap, false)),
            at(2, Visible, failed(SessionOpenStage::Handshake, true)),
            at(3, Hidden, lost()),
            at(
                4,
                Visible,
                ClientEventKind::Logged {
                    severity: LoggedSeverity::Error,
                    message: ClientEventText::default(),
                    repeats: 2,
                },
            ),
        ];

        let tally = ClientEventTally::from_events(&events);

        assert_eq!(tally.open_failures_at_bootstrap, 1);
        assert_eq!(tally.open_failures_at_handshake, 1);
        assert_eq!(tally.open_timeouts, 1);
        assert_eq!(tally.sessions_lost_hidden, 1);
        assert_eq!(tally.sessions_lost_visible, 0);
        assert_eq!(tally.errors, 3);
    }

    #[test]
    fn terminals_count_their_failed_opens_and_only_failures_the_connection_caused() {
        use PageVisibility::Visible;
        let failed = |cause| ClientEventKind::TerminalFailed { cause };
        let interrupted = |interruption| ClientEventKind::SessionOpenInterrupted {
            stage: SessionOpenStage::Handshake,
            after: Duration::from_secs(2),
            interruption,
        };
        let events = [
            at(
                1,
                Visible,
                ClientEventKind::TerminalOpenFailed {
                    stage: TerminalOpenStage::Session,
                    after: Duration::from_millis(5),
                },
            ),
            at(2, Visible, failed(TerminalFailureCause::RetriesSpent)),
            at(3, Visible, failed(TerminalFailureCause::ConnectionLost)),
            at(4, Visible, failed(TerminalFailureCause::Rejected)),
            at(5, Visible, interrupted(SessionOpenInterruption::Abandoned)),
            at(6, Visible, interrupted(SessionOpenInterruption::PageHidden)),
        ];

        let tally = ClientEventTally::from_events(&events);

        assert_eq!(tally.terminal_open_failures, 1);
        assert_eq!(tally.terminals_failed, 2);
        assert_eq!(tally.opens_abandoned, 1);
    }
}
