//! The events a page recorded and its box has not yet received: bounded, folding repeated logged
//! errors, and kept as text in browser storage so they outlive the page.

use std::{collections::VecDeque, time::Duration};

use base64::Engine as _;
use mimux_models::connections::client_event::{ClientEvent, ClientEventKey, ClientEventKind};
use mimux_wire::{client_events::client_events_report_len, pb};
use prost::Message as _;

/// Bounds the events a page keeps for its box; the earliest go first when more arrive.
pub(crate) const PENDING_EVENTS_MAX: usize = 256;
/// A logged message the page logged before within this stretch counts as a repeat of it.
const FOLD_WINDOW: Duration = Duration::from_mins(1);

#[derive(Debug, Default)]
pub(crate) struct PendingLog {
    events: VecDeque<ClientEvent>,
    /// The events of the report on its way to the box.
    sent: Vec<ClientEventKey>,
}

impl PendingLog {
    /// Adds `event`, or counts it as a repeat of the latest event when both logged the same
    /// message within a minute and the latest is not on its way to the box.
    pub(crate) fn push(&mut self, event: ClientEvent) {
        if let ClientEventKind::Logged {
            severity, message, ..
        } = &event.kind
            && let Some(latest) = self.events.back_mut()
            && !self.sent.contains(&latest.key)
            && event
                .occurred_at
                .saturating_duration_since(latest.occurred_at)
                < FOLD_WINDOW
            && let ClientEventKind::Logged {
                severity: latest_severity,
                message: latest_message,
                repeats,
            } = &mut latest.kind
            && latest_severity == severity
            && latest_message == message
        {
            *repeats = repeats.saturating_add(1);
            return;
        }
        self.events.push_back(event);
        while self.events.len() > PENDING_EVENTS_MAX {
            if let Some(dropped) = self.events.pop_front() {
                self.sent.retain(|key| *key != dropped.key);
            }
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether an event waits that no report on its way carries.
    pub(crate) fn has_unsent(&self) -> bool {
        self.events.len() > self.sent.len()
    }

    /// The earliest unsent events, as many as one report carries, now on their way.
    pub(crate) fn take_report(&mut self) -> Vec<pb::ClientEvent> {
        let unsent = self
            .events
            .iter()
            .filter(|event| !self.sent.contains(&event.key))
            .collect::<Vec<_>>();
        let encoded = unsent
            .iter()
            .map(|event| pb::ClientEvent::from(*event))
            .collect::<Vec<_>>();
        let count = client_events_report_len(&encoded);
        self.sent
            .extend(unsent[..count].iter().map(|event| event.key));
        encoded.into_iter().take(count).collect()
    }

    /// Forgets the events the box received, or refused for good.
    pub(crate) fn forget_sent(&mut self) {
        let sent = std::mem::take(&mut self.sent);
        self.events.retain(|event| !sent.contains(&event.key));
    }

    /// Keeps the sent events for another report, after one that did not arrive.
    pub(crate) fn keep_sent(&mut self) {
        self.sent.clear();
    }

    /// The events as browser storage keeps them: Base64 of a report's encoding.
    pub(crate) fn encode(&self) -> String {
        let report = pb::ReportClientEventsRequest {
            events: self.events.iter().map(pb::ClientEvent::from).collect(),
        };
        base64::engine::general_purpose::STANDARD.encode(report.encode_to_vec())
    }

    /// Restores what [`Self::encode`] kept, leaving out events it cannot read.
    pub(crate) fn decode(text: &str) -> Self {
        let events = base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()
            .and_then(|bytes| pb::ReportClientEventsRequest::decode(bytes.as_slice()).ok())
            .map_or_default(|report| {
                report
                    .events
                    .into_iter()
                    .filter_map(|event| ClientEvent::try_from(event).ok())
                    .collect::<Vec<_>>()
            });
        let mut log = Self::default();
        for event in events {
            log.events.push_back(event);
        }
        while log.events.len() > PENDING_EVENTS_MAX {
            log.events.pop_front();
        }
        log
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::client_event::{
        ClientEventText, ClientEventTime, LoggedSeverity, PageVisibility,
    };

    use super::*;

    fn event(key: u64, at_ms: i64, kind: ClientEventKind) -> ClientEvent {
        ClientEvent {
            key: ClientEventKey::new(key),
            occurred_at: ClientEventTime::from_unix_millis(at_ms),
            page: PageVisibility::Visible,
            gateway: None,
            kind,
        }
    }

    fn logged(message: &str) -> ClientEventKind {
        ClientEventKind::Logged {
            severity: LoggedSeverity::Error,
            message: ClientEventText::cut(message),
            repeats: 0,
        }
    }

    fn repeats(log: &PendingLog) -> Vec<u32> {
        log.events
            .iter()
            .map(|event| match event.kind {
                ClientEventKind::Logged { repeats, .. } => repeats,
                _ => u32::MAX,
            })
            .collect()
    }

    #[test]
    fn the_same_message_within_a_minute_counts_as_a_repeat() {
        let mut log = PendingLog::default();
        log.push(event(1, 0, logged("failed")));
        log.push(event(2, 30_000, logged("failed")));
        log.push(event(3, 59_000, logged("failed")));
        log.push(event(4, 59_500, logged("other")));
        log.push(event(5, 70_000, logged("other")));
        log.push(event(6, 130_000, logged("other")));

        assert_eq!(repeats(&log), [2, 1, 0]);
    }

    #[test]
    fn a_repeat_of_an_event_on_its_way_is_an_event_of_its_own() {
        let mut log = PendingLog::default();
        log.push(event(1, 0, logged("failed")));
        assert_eq!(log.take_report().len(), 1);
        log.push(event(2, 1_000, logged("failed")));

        assert_eq!(repeats(&log), [0, 0]);
        log.forget_sent();
        assert_eq!(log.len(), 1);
        assert!(log.has_unsent());
    }

    #[test]
    fn the_earliest_events_go_first_beyond_the_bound() {
        let mut log = PendingLog::default();
        for key in 0..PENDING_EVENTS_MAX as u64 + 3 {
            log.push(event(key, 0, ClientEventKind::PageHidden));
        }

        assert_eq!(log.len(), PENDING_EVENTS_MAX);
        assert_eq!(log.events.front().map(|event| event.key.get()), Some(3));
    }

    #[test]
    fn a_report_that_did_not_arrive_is_sent_again_and_one_that_did_is_forgotten() {
        let mut log = PendingLog::default();
        for key in 0..3 {
            log.push(event(key, 0, ClientEventKind::PageHidden));
        }
        assert_eq!(log.take_report().len(), 3);
        assert!(!log.has_unsent());
        assert_eq!(log.take_report().len(), 0);
        log.keep_sent();
        assert_eq!(log.take_report().len(), 3);
        log.push(event(9, 0, ClientEventKind::PageHidden));
        log.forget_sent();

        assert_eq!(
            log.events
                .iter()
                .map(|event| event.key.get())
                .collect::<Vec<_>>(),
            [9]
        );
    }

    #[test]
    fn storage_keeps_the_events_and_unreadable_text_restores_none() {
        let mut log = PendingLog::default();
        log.push(event(1, 5, logged("failed")));
        log.push(event(2, 6, ClientEventKind::PageHidden));

        let restored = PendingLog::decode(&log.encode());

        assert_eq!(restored.events, log.events);
        assert_eq!(PendingLog::decode("not base64!").len(), 0);
    }
}
