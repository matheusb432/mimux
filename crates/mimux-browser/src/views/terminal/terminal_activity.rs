use std::collections::HashMap;

use leptos::prelude::*;
use mimux_models::{
    HostSession,
    terminal_activity::{
        TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalTitle,
        notices::TerminalActivityNotices,
    },
};
use mimux_transport::client::{ConnState, ResumeStrategy};
use mimux_wire::{
    terminal::TerminalReconnectPolicy,
    terminal_activity::{self, TerminalActivityClientFrame},
};

use super::{
    terminal_runtime::terminal_connection::{TerminalConnection, TerminalConnectionConfig},
    terminal_state::{TerminalSessions, TerminalSessionsContext, TerminalStatus},
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalActivityContext {
    snapshot: RwSignal<TerminalActivitySnapshot>,
    notices: RwSignal<TerminalActivityNotices>,
    viewed: Memo<Option<HostSession>>,
    selected: Memo<Option<HostSession>>,
    subscriptions: Memo<TerminalActivitySubscriptions>,
    titles: Memo<HashMap<HostSession, TerminalTitle>>,
}

impl TerminalActivityContext {
    /// The title the program in a session set, when its host's multiplexer reports one.
    pub(in crate::views::terminal) fn title(self, session: &HostSession) -> Option<TerminalTitle> {
        self.titles.with(|titles| titles.get(session).cloned())
    }

    pub(in crate::views::terminal) fn selected(self) -> Option<HostSession> {
        self.selected.get()
    }

    pub(in crate::views::terminal) fn has_pending(self, sessions: &[HostSession]) -> bool {
        self.snapshot
            .with(|snapshot| !matches!(snapshot, TerminalActivitySnapshot::Unsupported))
            && self.notices.with(|notices| notices.has_pending(sessions))
    }

    fn receive(self, snapshot: TerminalActivitySnapshot) {
        if let TerminalActivitySnapshot::Known(activities) = &snapshot {
            let viewed = self.viewed.get_untracked();
            let subscriptions = self.subscriptions.get_untracked();
            self.notices.update(|notices| {
                notices.observe(activities, viewed.as_ref());
                notices.retain_sessions(subscriptions.sessions());
            });
        } else if matches!(snapshot, TerminalActivitySnapshot::Unsupported) {
            self.notices.set(TerminalActivityNotices::default());
        }
        self.snapshot.set(snapshot);
    }
}

pub(crate) fn provide_terminal_activity(enabled: Memo<bool>, terminal_route: Memo<bool>) {
    let page_visible = RwSignal::new(!document().hidden());
    let sessions = expect_context::<TerminalSessionsContext>();
    let selected = Memo::new(move |_| {
        if !terminal_route.get() || !page_visible.get() {
            return None;
        }
        sessions.active_terminal.get()
    });
    let viewed = Memo::new(move |_| {
        selected.get().filter(|name| {
            sessions.sessions.with(|sessions| {
                sessions
                    .find(name)
                    .is_some_and(|session| session.status() == TerminalStatus::Connected)
            })
        })
    });
    let subscriptions = Memo::new(move |_| {
        TerminalActivitySubscriptions::from_sessions(
            &sessions.sessions.with(TerminalSessions::names),
            viewed.get().as_ref(),
        )
    });
    let snapshot = RwSignal::new(TerminalActivitySnapshot::Unsupported);
    let context = TerminalActivityContext {
        snapshot,
        notices: RwSignal::new(TerminalActivityNotices::default()),
        viewed,
        selected,
        subscriptions,
        titles: Memo::new(move |previous| {
            snapshot.with(|snapshot| session_titles(snapshot, previous))
        }),
    };
    provide_context(context);
    Effect::new(move |_| {
        if let Some(session) = viewed.get() {
            context
                .notices
                .maybe_update(|notices| notices.mark_viewed(&session));
        }
    });
    let connection = RwSignal::<Option<TerminalConnection>, LocalStorage>::new_local(None);
    let client = expect_context::<mimux_client::MimuxClient>();
    Effect::new(move |_| {
        let subscriptions = subscriptions.get();
        context.notices.update(|notices| {
            notices.retain_sessions(subscriptions.sessions());
        });
        if let Some(connection) = connection.get() {
            connection.send_encoded_frame(&terminal_activity::encode_client(
                TerminalActivityClientFrame::Subscribe(
                    subscriptions.relative_to(&client.gateway_machine()),
                ),
            ));
        }
    });
    let _ = leptos_use_event_listener::use_event_listener(
        document(),
        leptos::ev::visibilitychange,
        move |_| {
            page_visible.set(!document().hidden());
        },
    );
    Effect::new(move |_| {
        let enabled = enabled.get();
        if let Some(previous) = connection.get_untracked() {
            previous.shutdown();
        }
        connection.set(None);
        context.snapshot.set(if enabled {
            TerminalActivitySnapshot::Unavailable
        } else {
            TerminalActivitySnapshot::Unsupported
        });
        if enabled {
            connection.set(Some(open_activity_connection(context, subscriptions)));
        }
    });
    on_cleanup(move || {
        if let Some(connection) = connection.get_untracked() {
            connection.shutdown();
        }
    });
}

/// Keeps the previous titles while activity is briefly unavailable, so tab labels hold steady
/// through a reconnect.
fn session_titles(
    snapshot: &TerminalActivitySnapshot,
    previous: Option<&HashMap<HostSession, TerminalTitle>>,
) -> HashMap<HostSession, TerminalTitle> {
    match snapshot {
        TerminalActivitySnapshot::Known(activities) => activities
            .iter()
            .filter_map(|(session, activity)| {
                let title = activity.title.clone()?;
                Some((session.as_host_session().clone(), title))
            })
            .collect(),
        TerminalActivitySnapshot::Unavailable => previous.cloned().unwrap_or_default(),
        TerminalActivitySnapshot::Unsupported => HashMap::new(),
    }
}

fn open_activity_connection(
    context: TerminalActivityContext,
    subscriptions: Memo<TerminalActivitySubscriptions>,
) -> TerminalConnection {
    let available_sessions =
        expect_context::<super::available_terminal_sessions::AvailableTerminalSessionsContext>();
    let request_wire_contract_check = crate::shared::wire_contract::use_wire_contract_check();
    let client = expect_context::<mimux_client::MimuxClient>();
    let frame_client = client.clone();
    let subscribe_client = client.clone();
    TerminalConnection::start(TerminalConnectionConfig {
        client,
        foreground: expect_context(),
        open_request: Box::new(|| mimux_wire::pb::stream_open::Request::Activity(true)),
        resume_strategy: ResumeStrategy::Reopen,
        reconnect_policy_initial: TerminalReconnectPolicy::Automatic,
        on_open: Box::new(move |connection| {
            connection.send_encoded_frame(&terminal_activity::encode_client(
                TerminalActivityClientFrame::Subscribe(
                    subscriptions
                        .get_untracked()
                        .relative_to(&subscribe_client.gateway_machine()),
                ),
            ));
        }),
        on_resume: Box::new(|connection| {
            connection.send_encoded_frame(&terminal_activity::encode_client(
                TerminalActivityClientFrame::Refresh,
            ));
        }),
        resume_eligibility: Box::new(|| true),
        on_state: Box::new(move |state| {
            if state != ConnState::Connected
                && !matches!(
                    context.snapshot.get_untracked(),
                    TerminalActivitySnapshot::Unsupported
                )
            {
                context.snapshot.set(TerminalActivitySnapshot::Unavailable);
            }
        }),
        on_frame: Box::new(move |connection, event| {
            // The box names its own sessions with no host, in its changes as in its snapshots.
            let gateway = frame_client.gateway_machine();
            let decoded = context.snapshot.with_untracked(|previous| {
                terminal_activity::decode_following(&previous.relative_to(&gateway), &event)
                    .map(|snapshot| snapshot.named_from(&gateway))
            });
            let Ok(snapshot) = decoded else {
                request_wire_contract_check();
                context.snapshot.set(TerminalActivitySnapshot::Unavailable);
                connection.close_protocol();
                return;
            };
            connection.accept_handshake();
            if matches!(snapshot, TerminalActivitySnapshot::Unsupported) {
                connection.set_automatic_reconnect(false);
            }
            let sessions_changed =
                context
                    .snapshot
                    .with_untracked(|previous| match (previous, &snapshot) {
                        (
                            TerminalActivitySnapshot::Known(previous),
                            TerminalActivitySnapshot::Known(next),
                        ) => !previous.same_sessions(next),
                        (_, TerminalActivitySnapshot::Known(_)) => true,
                        _ => false,
                    });
            context.receive(snapshot);
            if sessions_changed {
                available_sessions.refetch();
            }
        }),
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_activity::{
        TerminalActivitySession, TerminalSessionActivities, TerminalSessionActivity,
    };

    use super::*;

    fn session(key: &str) -> HostSession {
        HostSession::from_key(key).unwrap()
    }

    #[test]
    fn titles_follow_known_snapshots_and_survive_brief_unavailability() {
        let title = TerminalTitle::from_text("\u{2733} Fix bug").unwrap();
        let remote_title = TerminalTitle::from_text("vim notes.md").unwrap();
        let entry = |key: &str, title: Option<&TerminalTitle>| {
            (
                TerminalActivitySession::try_from(session(key)).unwrap(),
                TerminalSessionActivity {
                    attention: None,
                    title: title.cloned(),
                },
            )
        };
        let known = TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([
                entry("work", Some(&title)),
                entry("idle", None),
                entry("notebook:work", Some(&remote_title)),
            ])
            .unwrap(),
        );
        let titles = session_titles(&known, None);
        assert_eq!(
            titles,
            HashMap::from([
                (session("work"), title),
                (session("notebook:work"), remote_title)
            ])
        );
        assert_eq!(
            session_titles(&TerminalActivitySnapshot::Unavailable, Some(&titles)),
            titles
        );
        assert!(session_titles(&TerminalActivitySnapshot::Unsupported, Some(&titles)).is_empty());
    }
}
