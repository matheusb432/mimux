//! The feed store: a pure reducer over decoded `Envelope`s. Kept free of Leptos
//! signals so it unit-tests on the host. The component layer wraps it in an
//! `RwSignal<Store>` and re-renders via `<For>` keyed by `FeedItem::key` (the
//! envelope `seq`). R2 renders only `prompt`/`output`; richer events arrive in
//! R3+ and are ignored here (nothing is lost — the server still sends them, we
//! just don't render them yet).

use wire::{Envelope, Event, Mode};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub session: Option<SessionMeta>,
    pub items: Vec<FeedItem>,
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
    Prompt { text: String },
    Output { text: String },
}

/// Apply one decoded envelope to the store.
pub fn ingest(store: &mut Store, env: &Envelope) {
    match &env.event {
        Event::Session { name, cwd, agent, mode } => {
            // A fresh `session` event means a fresh connection/session: reset the
            // feed and (re)set the meta. (Server mints seq from 1 per connection.)
            store.items.clear();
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
        // Step / Diff / Status / Warning / Error / InputRequest / TurnEnd: R3+.
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wire::{Envelope, Event, Mode};

    fn env(seq: u64, event: Event) -> Envelope {
        Envelope { v: 1, seq, event }
    }

    fn session_ev(seq: u64) -> Envelope {
        env(seq, Event::Session {
            name: "self".into(),
            cwd: "~/projects".into(),
            agent: Some("claude".into()),
            mode: Mode::Rich,
        })
    }

    #[test]
    fn session_event_sets_meta_and_resets_items() {
        let mut s = Store::default();
        ingest(&mut s, &env(1, Event::Output { text: "stale".into() }));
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
        ingest(&mut s, &env(2, Event::Prompt { id: "p1".into(), text: "run the suite".into() }));
        ingest(&mut s, &env(3, Event::Output { text: "ok".into() }));

        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].key, 2);
        assert_eq!(s.items[0].kind, FeedKind::Prompt { text: "run the suite".into() });
        assert_eq!(s.items[1].key, 3);
        assert_eq!(s.items[1].kind, FeedKind::Output { text: "ok".into() });
    }

    #[test]
    fn r3_plus_events_are_ignored_in_r2() {
        let mut s = Store::default();
        ingest(&mut s, &session_ev(1));
        ingest(&mut s, &env(2, Event::Status { text: "working".into(), busy: true }));
        ingest(&mut s, &env(3, Event::Warning { text: "heads up".into() }));
        assert!(s.items.is_empty(), "Status/Warning render in R3, not R2");
    }
}
