use std::collections::HashMap;

use leptos::prelude::*;
use mimux_models::{
    HostSession, SessionName,
    terminal_activity::{
        TerminalActivitySessionName, TerminalActivitySnapshot, TerminalActivitySubscriptions,
        TerminalTitle,
    },
};
use mimux_transport::client::{ConnState, ResumeStrategy};
use mimux_wire::{
    terminal::TerminalReconnectPolicy,
    terminal_activity::{self, TerminalActivityClientFrame},
};

use super::{
    terminal_model::terminal_activity_notices::TerminalActivityNotices,
    terminal_runtime::terminal_connection::{TerminalConnection, TerminalConnectionConfig},
    terminal_state::{TerminalSessions, TerminalSessionsContext, TerminalStatus},
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalActivityContext {
    snapshot: RwSignal<TerminalActivitySnapshot>,
    notices: RwSignal<TerminalActivityNotices>,
    /// The viewed session on this machine; other hosts report no activity.
    viewed: Memo<Option<SessionName>>,
    selected: Memo<Option<HostSession>>,
    subscriptions: Memo<Option<TerminalActivitySubscriptions>>,
    titles: Memo<HashMap<SessionName, TerminalTitle>>,
}

impl TerminalActivityContext {
    /// The title the program in a session set, when this machine's multiplexer reports one.
    pub(in crate::views::terminal) fn title(self, session: &HostSession) -> Option<TerminalTitle> {
        if session.host().is_some() {
            return None;
        }
        self.titles
            .with(|titles| titles.get(session.name()).cloned())
    }

    pub(in crate::views::terminal) fn selected(self) -> Option<HostSession> {
        self.selected.get()
    }

    pub(in crate::views::terminal) fn has_pending(self, sessions: &[HostSession]) -> bool {
        let names = local_names(sessions);
        self.snapshot
            .with(|snapshot| !matches!(snapshot, TerminalActivitySnapshot::Unsupported))
            && self.notices.with(|notices| notices.has_pending(&names))
    }

    fn receive(self, snapshot: TerminalActivitySnapshot) {
        if let TerminalActivitySnapshot::Known(activities) = &snapshot {
            let viewed = self.viewed.get_untracked();
            let subscriptions = self.subscriptions.get_untracked();
            self.notices.update(|notices| {
                notices.observe(activities, viewed.as_ref());
                notices.retain_sessions(
                    subscriptions
                        .as_ref()
                        .map_or(&[], |subscriptions| subscriptions.names()),
                );
            });
        } else if matches!(snapshot, TerminalActivitySnapshot::Unsupported) {
            self.notices.set(TerminalActivityNotices::default());
        }
        self.snapshot.set(snapshot);
    }
}

/// This machine's sessions, the only ones whose activity the server observes.
fn local_names(sessions: &[HostSession]) -> Vec<SessionName> {
    sessions
        .iter()
        .filter(|session| session.host().is_none())
        .map(|session| session.name().clone())
        .collect()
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
        selected
            .get()
            .filter(|name| {
                sessions.sessions.with(|sessions| {
                    sessions
                        .find(name)
                        .is_some_and(|session| session.status() == TerminalStatus::Connected)
                })
            })
            .filter(|session| session.host().is_none())
            .map(|session| session.name().clone())
    });
    let subscriptions = Memo::new(move |_| {
        let names = local_names(&sessions.sessions.with(TerminalSessions::names))
            .into_iter()
            .map(TerminalActivitySessionName::try_from)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let viewed = viewed
            .get()
            .map(TerminalActivitySessionName::try_from)
            .transpose()
            .ok()?;
        TerminalActivitySubscriptions::try_new(names, viewed).ok()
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
        if let Some(name) = viewed.get() {
            context
                .notices
                .maybe_update(|notices| notices.mark_viewed(&name));
        }
    });
    let connection = RwSignal::<Option<TerminalConnection>, LocalStorage>::new_local(None);
    Effect::new(move |_| {
        let subscriptions = subscriptions.get();
        context.notices.update(|notices| {
            notices.retain_sessions(
                subscriptions
                    .as_ref()
                    .map_or(&[], |subscriptions| subscriptions.names()),
            );
        });
        if let (Some(connection), Some(subscriptions)) = (connection.get(), subscriptions) {
            connection.send_encoded_frame(&terminal_activity::encode_client(
                TerminalActivityClientFrame::Subscribe(subscriptions),
            ));
        }
    });
    let _ = leptos_use::use_event_listener(document(), leptos::ev::visibilitychange, move |_| {
        page_visible.set(!document().hidden());
    });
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
    previous: Option<&HashMap<SessionName, TerminalTitle>>,
) -> HashMap<SessionName, TerminalTitle> {
    match snapshot {
        TerminalActivitySnapshot::Known(activities) => activities
            .iter()
            .filter_map(|(name, activity)| {
                let title = activity.title.clone()?;
                Some((name.as_session_name().clone(), title))
            })
            .collect(),
        TerminalActivitySnapshot::Unavailable => previous.cloned().unwrap_or_default(),
        TerminalActivitySnapshot::Unsupported => HashMap::new(),
    }
}

fn open_activity_connection(
    context: TerminalActivityContext,
    subscriptions: Memo<Option<TerminalActivitySubscriptions>>,
) -> TerminalConnection {
    let available_sessions =
        expect_context::<super::available_terminal_sessions::AvailableTerminalSessionsContext>();
    TerminalConnection::start(TerminalConnectionConfig {
        client: expect_context::<mimux_client::MimuxClient>(),
        foreground: expect_context(),
        open_request: Box::new(|| mimux_wire::pb::stream_open::Request::Activity(true)),
        resume_strategy: ResumeStrategy::Reopen,
        reconnect_policy_initial: TerminalReconnectPolicy::Automatic,
        on_open: Box::new(move |connection| {
            if let Some(subscriptions) = subscriptions.get_untracked() {
                connection.send_encoded_frame(&terminal_activity::encode_client(
                    TerminalActivityClientFrame::Subscribe(subscriptions),
                ));
            }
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
            let Ok(snapshot) = terminal_activity::decode(&event) else {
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
    use mimux_models::terminal_activity::{TerminalSessionActivities, TerminalSessionActivity};

    use super::*;

    #[test]
    fn titles_follow_known_snapshots_and_survive_brief_unavailability() {
        let work = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
        let idle = TerminalActivitySessionName::try_new("idle".to_owned()).unwrap();
        let title = TerminalTitle::from_text("\u{2733} Fix bug").unwrap();
        let known = TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([
                (
                    work.clone(),
                    TerminalSessionActivity {
                        attention: None,
                        title: Some(title.clone()),
                    },
                ),
                (idle, TerminalSessionActivity::default()),
            ])
            .unwrap(),
        );
        let titles = session_titles(&known, None);
        assert_eq!(titles, HashMap::from([(work.into_session_name(), title)]));
        assert_eq!(
            session_titles(&TerminalActivitySnapshot::Unavailable, Some(&titles)),
            titles
        );
        assert!(session_titles(&TerminalActivitySnapshot::Unsupported, Some(&titles)).is_empty());
    }
}
