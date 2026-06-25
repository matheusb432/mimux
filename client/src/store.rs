//! The feed store: a reducer over decoded `Envelope`s, unit-tested on the
//! host (Leptos 0.8 signals need no runtime, so per-item signals stay
//! host-testable). The component layer wraps it in an `RwSignal<Store>` and
//! re-renders via `<For>` keyed by `FeedItem::key` (the seq of the FIRST
//! event for that item). A step's mutable fields live in their own signals,
//! so a same-id lifecycle update (running→done/warn) flips one DOM node in
//! place — no list re-diff. `InputRequest` arrives in R6 and is ignored here.

use leptos::prelude::*;
use wire::{Envelope, Event, Hunk, Mode, StepState};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub session: Option<SessionMeta>,
    pub items: Vec<FeedItem>,
    pub status: Option<StatusMeta>,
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

/// Apply one decoded envelope to the store.
pub fn ingest(store: &mut Store, env: &Envelope) {
    match &env.event {
        Event::Session {
            name,
            cwd,
            agent,
            mode,
        } => {
            // A fresh `session` event means a fresh connection/session: reset the
            // feed and (re)set the meta. (Server mints seq from 1 per connection.)
            store.items.clear();
            store.status = None;
            store.session = Some(SessionMeta {
                name: name.clone(),
                cwd: cwd.clone(),
                agent: agent.clone(),
                mode: mode.clone(),
            });
        }
        Event::Prompt { text, .. } => store.items.push(FeedItem {
            key: env.seq,
            kind: FeedKind::Prompt { text: text.clone() },
        }),
        Event::Output { text } => store.items.push(FeedItem {
            key: env.seq,
            kind: FeedKind::Output { text: text.clone() },
        }),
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
                None => store.items.push(FeedItem {
                    key: env.seq,
                    kind: FeedKind::Step {
                        id: id.clone(),
                        text: text.clone(),
                        state: RwSignal::new(state.clone()),
                        detail: RwSignal::new(detail.clone()),
                    },
                }),
            }
        }
        Event::Diff { file, hunks, .. } => store.items.push(FeedItem {
            key: env.seq,
            kind: FeedKind::Diff {
                file: file.clone(),
                hunks: hunks.clone(),
            },
        }),
        Event::Status { text, busy } => {
            store.status = Some(StatusMeta {
                text: text.clone(),
                busy: *busy,
            });
        }
        Event::Warning { text } => store.items.push(FeedItem {
            key: env.seq,
            kind: FeedKind::Warning { text: text.clone() },
        }),
        Event::Error { text } => store.items.push(FeedItem {
            key: env.seq,
            kind: FeedKind::Error { text: text.clone() },
        }),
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
    fn session_event_sets_meta_and_resets_items() {
        let mut s = Store::default();
        ingest(
            &mut s,
            &env(
                1,
                Event::Output {
                    text: "stale".into(),
                },
            ),
        );
        assert_eq!(s.items.len(), 1);

        ingest(&mut s, &session_ev(2));
        let meta = s.session.as_ref().expect("session meta set");
        assert_eq!(meta.name, "self");
        assert_eq!(meta.mode, Mode::Rich);
        assert!(s.items.is_empty(), "session event resets the feed");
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
    fn session_event_resets_status_too() {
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
        ingest(&mut s, &session_ev(3));
        assert_eq!(s.status, None);
    }
}
