//! Counts over a stretch of a device's events, which tell connection trouble at a glance.

use std::time::Duration;

use super::{
    ClientEvent, ClientEventKind, ClientEventTime, LoggedSeverity, PageVisibility, ReportingDevice,
    SessionClose, SessionOpenStage, StoredClientEvent,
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
    /// Sessions lost without a close while the page was in the foreground.
    pub sessions_lost_visible: u32,
    pub sessions_lost_hidden: u32,
    pub sessions_unresponsive: u32,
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
        for event in events {
            tally.events = tally.events.saturating_add(1);
            visible.follow(event);
            tally.count(&event.kind, event.page);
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
            ClientEventKind::SessionClosed {
                close: SessionClose::Lost { .. },
                ..
            } => match page {
                PageVisibility::Visible => add(&mut self.sessions_lost_visible, 1),
                PageVisibility::Hidden => add(&mut self.sessions_lost_hidden, 1),
            },
            ClientEventKind::SessionUnresponsive { .. } => add(&mut self.sessions_unresponsive, 1),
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
            | ClientEventKind::SessionClosed {
                close: SessionClose::Clean { .. },
                ..
            }
            | ClientEventKind::BoxGoingDown { .. } => {}
        }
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

    fn follow(&mut self, event: &ClientEvent) {
        match event.kind {
            ClientEventKind::PageHidden => self.close_at(Some(event.occurred_at)),
            // The page before ended at its last event, however long ago that was.
            ClientEventKind::PageStarted(_) => self.close_at(self.last),
            _ => {}
        }
        if self.since.is_none()
            && event.page == PageVisibility::Visible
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
        client_event::{ClientEventKey, ClientEventText},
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
}
