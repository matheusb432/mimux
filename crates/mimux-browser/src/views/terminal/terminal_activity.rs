use std::collections::HashMap;

use leptos::prelude::*;
use mimux_models::{
    HostSession,
    terminal_activity::{
        TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalSessionActivities,
        TerminalTitle, TerminalTool, notices::TerminalActivityNotices,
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
    tools: Memo<HashMap<HostSession, TerminalTool>>,
}

impl TerminalActivityContext {
    /// The title the program in a session set, when its host's multiplexer reports one.
    pub(in crate::views::terminal) fn title(self, session: &HostSession) -> Option<TerminalTitle> {
        self.titles.with(|titles| titles.get(session).cloned())
    }

    /// The tool in front of a session, when its host's multiplexer reports one.
    pub(in crate::views::terminal) fn tool(self, session: &HostSession) -> Option<TerminalTool> {
        self.tools.with(|tools| tools.get(session).copied())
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
    let available_sessions =
        expect_context::<super::available_terminal_sessions::AvailableTerminalSessionsContext>();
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
        tools: Memo::new(move |previous| {
            snapshot.with(|snapshot| session_tools(snapshot, previous))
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
        if !enabled {
            available_sessions.follow_sessions_from_activity(false);
        }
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

/// Keeps the previous tools while activity is briefly unavailable, so the controls a tool shows
/// hold steady through a reconnect.
fn session_tools(
    snapshot: &TerminalActivitySnapshot,
    previous: Option<&HashMap<HostSession, TerminalTool>>,
) -> HashMap<HostSession, TerminalTool> {
    match snapshot {
        TerminalActivitySnapshot::Known(activities) => activities
            .iter()
            .filter_map(|(session, activity)| {
                Some((session.as_host_session().clone(), activity.tool?))
            })
            .collect(),
        TerminalActivitySnapshot::Unavailable => previous.cloned().unwrap_or_default(),
        TerminalActivitySnapshot::Unsupported => HashMap::new(),
    }
}

/// Whether `next` names other sessions than the last snapshot the stream heard.
fn sessions_moved(
    heard: Option<&TerminalSessionActivities>,
    next: &TerminalActivitySnapshot,
) -> bool {
    match next {
        TerminalActivitySnapshot::Known(next) => {
            heard.is_none_or(|heard| !heard.same_sessions(next))
        }
        TerminalActivitySnapshot::Unavailable | TerminalActivitySnapshot::Unsupported => false,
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
    // Kept through reconnects, so a stream that comes back after a return to the page reloads
    // the session listing only when the sessions it hears moved meanwhile.
    let sessions_heard = StoredValue::new(None::<TerminalSessionActivities>);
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
        // The activity stream sends no terminal input to hold.
        on_held_input_notice: Box::new(|_| {}),
        // The activity stream's failures show in the sessions it stops listing.
        on_open_failed: Box::new(|_| {}),
        on_state: Box::new(move |state| {
            if state != ConnState::Connected {
                available_sessions.follow_sessions_from_activity(false);
            }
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
                available_sessions.follow_sessions_from_activity(false);
                context.snapshot.set(TerminalActivitySnapshot::Unavailable);
                connection.close_protocol();
                return;
            };
            connection.accept_handshake();
            if matches!(snapshot, TerminalActivitySnapshot::Unsupported) {
                connection.set_automatic_reconnect(false);
            }
            let sessions_changed =
                sessions_heard.with_value(|heard| sessions_moved(heard.as_ref(), &snapshot));
            if let TerminalActivitySnapshot::Known(activities) = &snapshot {
                sessions_heard.set_value(Some(activities.clone()));
            }
            available_sessions.follow_sessions_from_activity(matches!(
                snapshot,
                TerminalActivitySnapshot::Known(_)
            ));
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
                    tool: None,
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

    #[test]
    fn tools_follow_known_snapshots_and_survive_brief_unavailability() {
        let known = |entries: &[(&str, Option<TerminalTool>)]| {
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new(entries.iter().map(|(key, tool)| {
                    (
                        TerminalActivitySession::try_from(session(key)).unwrap(),
                        TerminalSessionActivity {
                            tool: *tool,
                            ..TerminalSessionActivity::default()
                        },
                    )
                }))
                .unwrap(),
            )
        };
        let tools = session_tools(
            &known(&[
                ("work-pwf", Some(TerminalTool::Pwf)),
                ("work", None),
                ("notebook:work-gtl", Some(TerminalTool::Gtl)),
            ]),
            None,
        );
        assert_eq!(
            tools,
            HashMap::from([
                (session("work-pwf"), TerminalTool::Pwf),
                (session("notebook:work-gtl"), TerminalTool::Gtl)
            ])
        );
        assert_eq!(
            session_tools(&TerminalActivitySnapshot::Unavailable, Some(&tools)),
            tools
        );
        assert_eq!(
            session_tools(&known(&[("work-pwf", None)]), Some(&tools)),
            HashMap::new(),
            "a tool that exits leaves its session"
        );
        assert!(session_tools(&TerminalActivitySnapshot::Unsupported, Some(&tools)).is_empty());
    }

    #[test]
    fn a_returning_stream_reloads_the_listing_only_when_its_sessions_moved() {
        let activities = |keys: &[&str]| {
            TerminalSessionActivities::try_new(keys.iter().map(|key| {
                (
                    TerminalActivitySession::try_from(session(key)).unwrap(),
                    TerminalSessionActivity {
                        attention: None,
                        title: None,
                        tool: None,
                    },
                )
            }))
            .unwrap()
        };
        let heard = activities(&["work", "idle"]);
        let known = |keys: &[&str]| TerminalActivitySnapshot::Known(activities(keys));
        assert!(sessions_moved(None, &known(&["work"])));
        assert!(!sessions_moved(Some(&heard), &known(&["idle", "work"])));
        assert!(sessions_moved(Some(&heard), &known(&["work"])));
        assert!(!sessions_moved(
            Some(&heard),
            &TerminalActivitySnapshot::Unavailable
        ));
    }
}
