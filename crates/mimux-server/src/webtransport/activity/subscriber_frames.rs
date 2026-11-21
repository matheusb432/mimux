//! What one activity subscriber hears of each snapshot: the sessions that changed, with title-only
//! changes of sessions it does not show held back for a while, since animated titles change often.

use std::time::{Duration, Instant};

use mimux_models::terminal_activity::{
    TerminalActivitySession, TerminalActivitySnapshot, TerminalSessionActivitiesChanges,
};
use mimux_wire::terminal_activity;

/// Title-only changes of sessions a subscriber does not show reach it at most this often, unless
/// another change carries them sooner.
const TITLE_ONLY_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
pub(super) enum ActivityFrame {
    Snapshot(TerminalActivitySnapshot),
    Changes(TerminalSessionActivitiesChanges),
}

impl ActivityFrame {
    pub(super) fn encode(&self) -> Vec<u8> {
        match self {
            Self::Snapshot(snapshot) => terminal_activity::encode(snapshot),
            Self::Changes(changes) => terminal_activity::encode_changes(changes),
        }
    }
}

/// The frame to send now, if any, and when to ask again for held-back titles.
#[derive(Debug, Default, PartialEq)]
pub(super) struct NextFrame {
    pub(super) frame: Option<ActivityFrame>,
    pub(super) retry_at: Option<Instant>,
}

#[derive(Debug, Default)]
pub(super) struct SubscriberFrames {
    accepts_changes: bool,
    /// What the subscriber holds after the frames sent so far.
    sent: Option<TerminalActivitySnapshot>,
    titles_sent_at: Option<Instant>,
}

impl SubscriberFrames {
    pub(super) const fn accept_changes(&mut self, accepts_changes: bool) {
        self.accepts_changes = accepts_changes;
    }

    /// Sends the next frame whole, as a subscriber asking to refresh expects.
    pub(super) fn forget_sent(&mut self) {
        self.sent = None;
    }

    pub(super) fn next(
        &mut self,
        current: &TerminalActivitySnapshot,
        viewed: Option<&TerminalActivitySession>,
        now: Instant,
    ) -> NextFrame {
        let (
            true,
            Some(TerminalActivitySnapshot::Known(sent)),
            TerminalActivitySnapshot::Known(sessions),
        ) = (self.accepts_changes, &self.sent, current)
        else {
            if self.sent.as_ref() == Some(current) {
                return NextFrame::default();
            }
            self.sent = Some(current.clone());
            return NextFrame {
                frame: Some(ActivityFrame::Snapshot(current.clone())),
                retry_at: None,
            };
        };
        let changes = TerminalSessionActivitiesChanges::between(sent, sessions);
        if changes.is_empty() {
            return NextFrame::default();
        }
        let titles_only_hidden = changes.upserted.iter().filter(|(session, activity)| {
            Some(session) != viewed
                && TerminalSessionActivitiesChanges::title_only(sent, session, activity)
        });
        let held_titles = titles_only_hidden.count();
        let urgent = changes.removed.len() + changes.upserted.len() - held_titles > 0;
        if !urgent
            && let Some(retry_at) = self
                .titles_sent_at
                .map(|sent_at| sent_at + TITLE_ONLY_INTERVAL)
                .filter(|retry_at| now < *retry_at)
        {
            return NextFrame {
                frame: None,
                retry_at: Some(retry_at),
            };
        }
        if held_titles > 0 {
            self.titles_sent_at = Some(now);
        }
        self.sent = Some(current.clone());
        NextFrame {
            frame: Some(ActivityFrame::Changes(changes)),
            retry_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_activity::{
        TerminalActivitySessionName, TerminalAttentionVersion, TerminalSessionActivities,
        TerminalSessionActivity, TerminalTitle,
    };

    use super::*;

    fn session(name: &str) -> TerminalActivitySession {
        TerminalActivitySession::local(
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn snapshot(entries: &[(&str, u64, &str)]) -> TerminalActivitySnapshot {
        TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new(entries.iter().map(|(name, revision, title)| {
                (
                    session(name),
                    TerminalSessionActivity {
                        attention: Some(TerminalAttentionVersion::new(1, *revision)),
                        title: TerminalTitle::from_text(title),
                        tool: None,
                    },
                )
            }))
            .unwrap(),
        )
    }

    fn changes_frame(next: &NextFrame) -> bool {
        matches!(next.frame, Some(ActivityFrame::Changes(_)))
    }

    #[test]
    fn subscribers_that_predate_changes_hear_every_snapshot_whole() {
        let mut frames = SubscriberFrames::default();
        let now = Instant::now();
        let first = snapshot(&[("atlas", 1, "⠋ claude")]);
        assert!(matches!(
            frames.next(&first, None, now).frame,
            Some(ActivityFrame::Snapshot(_))
        ));
        assert_eq!(frames.next(&first, None, now), NextFrame::default());
        let spinner = snapshot(&[("atlas", 1, "⠙ claude")]);
        assert!(matches!(
            frames.next(&spinner, None, now).frame,
            Some(ActivityFrame::Snapshot(_))
        ));
    }

    #[test]
    fn hidden_title_changes_wait_while_attention_and_shown_titles_go_at_once() {
        let mut frames = SubscriberFrames::default();
        frames.accept_changes(true);
        let start = Instant::now();
        let shown = session("lumen");
        assert!(matches!(
            frames
                .next(
                    &snapshot(&[("atlas", 1, "⠋"), ("lumen", 1, "vim")]),
                    Some(&shown),
                    start
                )
                .frame,
            Some(ActivityFrame::Snapshot(_))
        ));
        let first_spin = frames.next(
            &snapshot(&[("atlas", 1, "⠙"), ("lumen", 1, "vim")]),
            Some(&shown),
            start,
        );
        assert!(changes_frame(&first_spin), "no title went out recently");
        let held = frames.next(
            &snapshot(&[("atlas", 1, "⠹"), ("lumen", 1, "vim")]),
            Some(&shown),
            start + Duration::from_secs(1),
        );
        assert_eq!(held.frame, None);
        assert_eq!(held.retry_at, Some(start + TITLE_ONLY_INTERVAL));
        let shown_title = frames.next(
            &snapshot(&[("atlas", 1, "⠹"), ("lumen", 1, "vim notes")]),
            Some(&shown),
            start + Duration::from_secs(2),
        );
        assert!(
            matches!(
                &shown_title.frame,
                Some(ActivityFrame::Changes(changes)) if changes.upserted.len() == 2
            ),
            "the shown session's title goes at once, carrying the held title along"
        );
        let attention = frames.next(
            &snapshot(&[("atlas", 2, "⠹"), ("lumen", 1, "vim notes")]),
            Some(&shown),
            start + Duration::from_secs(3),
        );
        assert!(changes_frame(&attention));
        let due = frames.next(
            &snapshot(&[("atlas", 2, "⠸"), ("lumen", 1, "vim notes")]),
            Some(&shown),
            start + Duration::from_secs(2) + TITLE_ONLY_INTERVAL,
        );
        assert!(changes_frame(&due));
    }

    #[test]
    fn a_refresh_resends_the_whole_snapshot() {
        let mut frames = SubscriberFrames::default();
        frames.accept_changes(true);
        let now = Instant::now();
        let current = snapshot(&[("atlas", 1, "vim")]);
        frames.next(&current, None, now);
        frames.forget_sent();
        assert_eq!(
            frames.next(&current, None, now).frame,
            Some(ActivityFrame::Snapshot(current))
        );
    }
}
