//! The feed store: a reducer over decoded `Envelope`s, unit-tested on the
//! host (Leptos 0.8 signals need no runtime, so per-item signals stay
//! host-testable). The component layer wraps it in an `RwSignal<Store>` and
//! re-renders via `<For>` keyed by `FeedItem::key` (the seq of the FIRST
//! event for that item). A step's mutable fields live in their own signals,
//! so a same-id lifecycle update (running→done/warn) flips one DOM node in
//! place — no list re-diff. `InputRequest` arrives in R6 and is ignored here.

use std::collections::HashSet;

use leptos::prelude::*;
use wire::{Envelope, Event, Hunk, Mode, StepState};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub session: Option<SessionMeta>,
    pub items: Vec<FeedItem>,
    pub status: Option<StatusMeta>,
    /// Seqs already appended to `items`, kept for O(1) dedupe on ingest — a
    /// rich session can reach 1.5k+ events, where an O(n) scan per append
    /// makes a full resume O(n^2).
    seen: HashSet<u64>,
}

/// The transient agent status line ("thinking…"), rendered after the feed
/// with a blinking caret while busy. Replaced by each `status` event and
/// cleared by `turn_end` — never part of `items`.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusMeta {
    pub text: String,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionMeta {
    pub name: String,
    pub cwd: String,
    pub agent: Option<String>,
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeedItem {
    pub key: u64,
    pub kind: FeedKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FeedKind {
    Prompt {
        text: String,
    },
    Output {
        text: String,
    },
    /// A step carries its own signals for the mutable fields so a
    /// running→done flip re-renders only that one bullet; the `<For>` key
    /// never changes.
    Step {
        id: String,
        text: String,
        state: RwSignal<StepState>,
        detail: RwSignal<Option<String>>,
    },
    /// `file` is unused by the R3 renderer (the adapter emits an "Edit <file>"
    /// step right before each diff) but kept for R5+ headers.
    Diff {
        file: String,
        hunks: Vec<Hunk>,
    },
    Warning {
        text: String,
    },
    Error {
        text: String,
    },
}

impl Store {
    /// Apply a server `reset` control frame: the seq space restarted (the resume
    /// cursor fell off the ring, or the session was cleared), so drop the feed
    /// and the transient status line and let the following stream rebuild from
    /// scratch. `session` metadata is left in place until the next `Session`
    /// event refreshes it. Unlike the retired wipe-on-`Session`, this is the
    /// ONLY thing that clears the feed — a plain resume merges by seq.
    pub fn on_reset(&mut self) {
        self.items.clear();
        self.seen.clear();
        self.status = None;
    }
}

/// Append a feed item keyed by `seq`, unless that seq is already present — a
/// resume can replay a seq the store already holds, and re-appending it would
/// duplicate the line. Seqs are unique per envelope, so key equality is exact
/// dedupe. Membership is tracked in `Store::seen` rather than scanning
/// `items`, keeping ingest O(1) instead of O(n) per event.
fn push_unique(store: &mut Store, seq: u64, kind: FeedKind) {
    if !store.seen.insert(seq) {
        return;
    }
    store.items.push(FeedItem { key: seq, kind });
}

/// Apply one decoded envelope to the store.
pub fn ingest(store: &mut Store, env: &Envelope) {
    match &env.event {
        Event::Session {
            name,
            cwd,
            agent,
            mode,
        } => {
            // Metadata only: a `session` event no longer wipes the feed. On a
            // resume the server replays later seqs onto the existing feed, so a
            // wipe here would drop everything the client already has. The feed
            // is cleared solely by a `reset` control frame (`Store::on_reset`).
            store.session = Some(SessionMeta {
                name: name.clone(),
                cwd: cwd.clone(),
                agent: agent.clone(),
                mode: mode.clone(),
            });
        }
        Event::Prompt { text, .. } => {
            push_unique(store, env.seq, FeedKind::Prompt { text: text.clone() });
        }
        Event::Output { text } => {
            push_unique(store, env.seq, FeedKind::Output { text: text.clone() });
        }
        Event::Step {
            id,
            text,
            state,
            detail,
        } => {
            // Same-id step = lifecycle update (running→done/warn): flip the
            // existing item's signals in place; the <For> key must not change.
            let existing = store.items.iter().find_map(|i| match &i.kind {
                FeedKind::Step {
                    id: sid,
                    state: s,
                    detail: d,
                    ..
                } if sid == id => Some((*s, *d)),
                _ => None,
            });
            match existing {
                Some((s, d)) => {
                    s.set(state.clone());
                    d.set(detail.clone());
                }
                None => push_unique(
                    store,
                    env.seq,
                    FeedKind::Step {
                        id: id.clone(),
                        text: text.clone(),
                        state: RwSignal::new(state.clone()),
                        detail: RwSignal::new(detail.clone()),
                    },
                ),
            }
        }
        Event::Diff { file, hunks, .. } => push_unique(
            store,
            env.seq,
            FeedKind::Diff {
                file: file.clone(),
                hunks: hunks.clone(),
            },
        ),
        Event::Status { text, busy } => {
            store.status = Some(StatusMeta {
                text: text.clone(),
                busy: *busy,
            });
        }
        Event::Warning { text } => {
            push_unique(store, env.seq, FeedKind::Warning { text: text.clone() });
        }
        Event::Error { text } => {
            push_unique(store, env.seq, FeedKind::Error { text: text.clone() });
        }
        Event::TurnEnd { .. } => store.status = None,
        // InputRequest: structured prompts land in R6.
        Event::InputRequest { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use wire::{Envelope, Event, Hunk, HunkOp, Mode, StepState};

    use super::*;

    fn env(seq: u64, event: Event) -> Envelope {
        Envelope { v: 1, seq, event }
    }

    fn session_ev(seq: u64) -> Envelope {
        env(
            seq,
            Event::Session {
                name: "self".into(),
                cwd: "~/projects".into(),
                agent: Some("claude".into()),
                mode: Mode::Rich,
            },
        )
    }

    #[test]
    fn session_event_sets_meta_without_wiping_the_feed() {
        let mut s = Store::default();
        ingest(
            &mut s,
            &env(
                1,
                Event::Output {
                    text: "keep me".into(),
                },
            ),
        );
        assert_eq!(s.items.len(), 1);

        // A `session` event now updates metadata only — the feed survives so a
        // resume can merge later seqs onto it instead of wiping (SSH-0083).
        ingest(&mut s, &session_ev(2));
        let meta = s.session.as_ref().expect("session meta set");
        assert_eq!(meta.name, "self");
        assert_eq!(meta.mode, Mode::Rich);
        assert_eq!(s.items.len(), 1, "session event does not wipe the feed");
    }

    #[test]
    fn reconnect_merges_by_seq_without_wiping() {
        let mut s = Store::default();
        ingest(&mut s, &env(1, Event::Output { text: "a".into() }));
        ingest(&mut s, &env(2, Event::Output { text: "b".into() }));
        // A resumed connection replays seq 3+ WITHOUT a fresh session wipe.
        ingest(&mut s, &env(3, Event::Output { text: "c".into() }));
        assert_eq!(s.items.len(), 3, "no clear on resume");
    }

    #[test]
    fn duplicate_seq_is_ignored() {
        let mut s = Store::default();
        ingest(&mut s, &env(2, Event::Output { text: "a".into() }));
        // The same seq arriving twice (e.g. an overlapping replay) is a no-op.
        ingest(&mut s, &env(2, Event::Output { text: "a".into() }));
        assert_eq!(s.items.len(), 1, "a seq already present is deduped");
    }

    #[test]
    fn duplicate_non_last_seq_is_still_ignored() {
        // The dedupe set must catch a replayed seq that isn't the most
        // recently appended one, not just a last-item fast path.
        let mut s = Store::default();
        ingest(&mut s, &env(1, Event::Output { text: "a".into() }));
        ingest(&mut s, &env(2, Event::Output { text: "b".into() }));
        ingest(&mut s, &env(1, Event::Output { text: "a".into() }));
        assert_eq!(s.items.len(), 2, "an earlier seq is still deduped");
    }

    #[test]
    fn on_reset_clears_items_and_status() {
        let mut s = Store::default();
        ingest(&mut s, &env(1, Event::Output { text: "a".into() }));
        ingest(
            &mut s,
            &env(
                2,
                Event::Status {
                    text: "thinking…".into(),
                    busy: true,
                },
            ),
        );
        assert!(!s.items.is_empty());
        assert!(s.status.is_some());

        s.on_reset();
        assert!(s.items.is_empty(), "reset clears the feed");
        assert!(s.status.is_none(), "reset clears the status line");
    }

    #[test]
    fn on_reset_clears_the_dedupe_set_too() {
        // The seq space restarts on reset, so a seq seen before the reset
        // must not be treated as a stale duplicate afterward.
        let mut s = Store::default();
        ingest(&mut s, &env(1, Event::Output { text: "a".into() }));
        s.on_reset();
        ingest(
            &mut s,
            &env(
                1,
                Event::Output {
                    text: "a again".into(),
                },
            ),
        );
        assert_eq!(s.items.len(), 1, "seq 1 is accepted again after reset");
    }

    #[test]
    fn prompt_and_output_append_keyed_by_seq() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::Prompt {
                    id: "p1".into(),
                    text: "run the suite".into(),
                },
            ),
        );
        ingest(&mut s, &env(3, Event::Output { text: "ok".into() }));

        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].key, 2);
        assert_eq!(
            s.items[0].kind,
            FeedKind::Prompt {
                text: "run the suite".into()
            }
        );
        assert_eq!(s.items[1].key, 3);
        assert_eq!(s.items[1].kind, FeedKind::Output { text: "ok".into() });
    }

    #[test]
    fn r6_events_are_still_ignored() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::InputRequest {
                    id: "q1".into(),
                    header: "h".into(),
                    question: "?".into(),
                    options: vec![],
                    multi: false,
                },
            ),
        );
        assert!(s.items.is_empty(), "InputRequest renders in R6, not R3");
    }

    #[test]
    fn step_pushes_then_updates_in_place_by_id() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::Step {
                    id: "t1".into(),
                    text: "Run x".into(),
                    state: StepState::Running,
                    detail: None,
                },
            ),
        );
        assert_eq!(s.items.len(), 1);
        let (state, detail) = match &s.items[0].kind {
            FeedKind::Step {
                id,
                text,
                state,
                detail,
            } => {
                assert_eq!(id, "t1");
                assert_eq!(text, "Run x");
                (*state, *detail)
            }
            other => panic!("expected Step, got {other:?}"),
        };
        assert_eq!(state.get_untracked(), StepState::Running);

        // Same id arrives again: in-place update — no new item, key stays.
        ingest(
            &mut s,
            &env(
                3,
                Event::Step {
                    id: "t1".into(),
                    text: "Run x".into(),
                    state: StepState::Warn,
                    detail: Some("3 failing".into()),
                },
            ),
        );
        assert_eq!(s.items.len(), 1, "same-id step must not append");
        assert_eq!(s.items[0].key, 2, "key (and DOM node) stays");
        assert_eq!(state.get_untracked(), StepState::Warn);
        assert_eq!(detail.get_untracked().as_deref(), Some("3 failing"));
    }

    #[test]
    fn diff_warning_error_append() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::Diff {
                    id: "t1:diff".into(),
                    file: "calc.js".into(),
                    hunks: vec![
                        Hunk {
                            op: HunkOp::Del,
                            text: "a - b".into(),
                        },
                        Hunk {
                            op: HunkOp::Add,
                            text: "a + b".into(),
                        },
                    ],
                },
            ),
        );
        ingest(
            &mut s,
            &env(
                3,
                Event::Warning {
                    text: "heads up".into(),
                },
            ),
        );
        ingest(
            &mut s,
            &env(
                4,
                Event::Error {
                    text: "boom".into(),
                },
            ),
        );
        assert_eq!(s.items.len(), 3);
        assert!(
            matches!(&s.items[0].kind, FeedKind::Diff { file, hunks } if file == "calc.js" && hunks.len() == 2)
        );
        assert!(matches!(&s.items[1].kind, FeedKind::Warning { text } if text == "heads up"));
        assert!(matches!(&s.items[2].kind, FeedKind::Error { text } if text == "boom"));
    }

    #[test]
    fn status_is_a_singleton_cleared_by_turn_end() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::Status {
                    text: "thinking…".into(),
                    busy: true,
                },
            ),
        );
        assert_eq!(
            s.status,
            Some(StatusMeta {
                text: "thinking…".into(),
                busy: true
            })
        );
        assert!(s.items.is_empty(), "status is not a feed item");

        ingest(
            &mut s,
            &env(
                3,
                Event::Status {
                    text: "working…".into(),
                    busy: true,
                },
            ),
        );
        assert_eq!(
            s.status.as_ref().unwrap().text,
            "working…",
            "status replaces, not appends"
        );

        ingest(&mut s, &env(4, Event::TurnEnd { id: "u8".into() }));
        assert_eq!(s.status, None, "turn_end clears the status line");
    }

    #[test]
    fn session_event_leaves_status_intact() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(
            &mut s,
            &env(
                2,
                Event::Status {
                    text: "x".into(),
                    busy: true,
                },
            ),
        );
        // Metadata-only: a `session` event no longer clears the status line —
        // only a `reset` control frame (`Store::on_reset`) does.
        ingest(&mut s, &session_ev(3));
        assert_eq!(s.status.as_ref().map(|st| st.text.as_str()), Some("x"));
    }
}
