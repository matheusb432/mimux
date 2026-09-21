use leptos::prelude::*;
use mimux_models::{
    SessionName,
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions},
};
use mimux_transport::client::ConnState;
use mimux_wire::{
    terminal::TerminalReconnectPolicy,
    terminal_activity::{self, TerminalActivityClientFrame, TerminalActivityServerFrame},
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
    viewed: Memo<Option<SessionName>>,
    selected: Memo<Option<SessionName>>,
    subscriptions: Memo<Option<TerminalActivitySubscriptions>>,
}

impl TerminalActivityContext {
    pub(in crate::views::terminal) fn selected(self) -> Option<SessionName> {
        self.selected.get()
    }

    pub(in crate::views::terminal) fn has_pending(self, names: &[SessionName]) -> bool {
        self.snapshot
            .with(|snapshot| !matches!(snapshot, TerminalActivitySnapshot::Unsupported))
            && self.notices.with(|notices| notices.has_pending(names))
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
        TerminalActivitySubscriptions::try_new(
            sessions.sessions.with(TerminalSessions::names),
            viewed.get(),
        )
        .ok()
    });
    let context = TerminalActivityContext {
        snapshot: RwSignal::new(TerminalActivitySnapshot::Unsupported),
        notices: RwSignal::new(TerminalActivityNotices::default()),
        viewed,
        selected,
        subscriptions,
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

fn open_activity_connection(
    context: TerminalActivityContext,
    subscriptions: Memo<Option<TerminalActivitySubscriptions>>,
) -> TerminalConnection {
    let available_sessions =
        expect_context::<super::available_terminal_sessions::AvailableTerminalSessionsContext>();
    TerminalConnection::start(TerminalConnectionConfig {
        client: expect_context::<mimux_client::MimuxClient>(),
        request: mimux_wire::pb::stream_open::Request::Activity(true),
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
            let Ok(frame) = terminal_activity::decode(event) else {
                context.snapshot.set(TerminalActivitySnapshot::Unavailable);
                connection.close_protocol();
                return;
            };
            let recovering = connection.state() == ConnState::Degraded;
            connection.record_valid_frame();
            match frame {
                TerminalActivityServerFrame::Snapshot(snapshot) => {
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
                }
                TerminalActivityServerFrame::Heartbeat => {
                    connection.send_encoded_frame(&terminal_activity::encode_client(
                        TerminalActivityClientFrame::HeartbeatAck,
                    ));
                    if recovering {
                        connection.send_encoded_frame(&terminal_activity::encode_client(
                            TerminalActivityClientFrame::Refresh,
                        ));
                    }
                }
            }
        }),
    })
}
