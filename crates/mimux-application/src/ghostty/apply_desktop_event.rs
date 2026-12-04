use std::collections::HashMap;

use mimux_models::{
    HostSession, ProfileTerminalTabs, RemoteHostSessions, TerminalTabTitleMode,
    terminal_activity::{TerminalActivitySnapshot, TerminalTitle},
};

use super::{
    Desktop, DesktopSubscription, SYNCED_MESSAGE, close_desktop_session,
    focus_desktop::{self, FocusDesktop},
    is_picker_key,
    ports::{DesktopClient, DesktopRenderer, DesktopSettings, NativeTabCloseReason},
    reconcile_desktop_tabs, retitle_desktop_tabs,
};

pub enum DesktopEvent {
    Snapshot {
        generation: u64,
        tabs: ProfileTerminalTabs,
    },
    Disconnected {
        generation: u64,
        message: String,
    },
    Closed {
        key: String,
        reason: NativeTabCloseReason,
    },
    NewTab,
    SessionTitles(HashMap<HostSession, TerminalTitle>),
    TabTitleMode(TerminalTabTitleMode),
    /// The server's configured hosts and their latest observations.
    RemoteHosts(Vec<RemoteHostSessions>),
}

impl DesktopEvent {
    /// Sessions keep no title while activity is unavailable.
    #[must_use]
    pub fn session_titles(snapshot: &TerminalActivitySnapshot) -> Self {
        let titles = match snapshot {
            TerminalActivitySnapshot::Known(sessions) => sessions
                .iter()
                .filter_map(|(session, activity)| {
                    let title = activity.title.clone()?;
                    Some((session.as_host_session().clone(), title))
                })
                .collect(),
            TerminalActivitySnapshot::Unavailable | TerminalActivitySnapshot::Unsupported => {
                HashMap::new()
            }
        };
        Self::SessionTitles(titles)
    }

    /// Rejects misrouted stream data before it enters the desktop's event queue.
    pub fn snapshot(
        subscription: DesktopSubscription,
        tabs: ProfileTerminalTabs,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            tabs.profile_id() == subscription.profile_id,
            "subscription returned another profile"
        );
        Ok(Self::Snapshot {
            generation: subscription.generation,
            tabs,
        })
    }
}

#[cqrsy::command]
pub async fn execute(
    event: DesktopEvent,
    desktop: &mut Desktop,
    client: &mut impl DesktopClient,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    match event {
        DesktopEvent::Snapshot { generation, tabs } if generation == desktop.generation => {
            anyhow::ensure!(
                tabs.profile_id() == desktop.profile_id,
                "subscription returned another profile"
            );
            if !desktop.connected {
                client.reconnect().await?;
            }
            desktop.connected = true;
            SYNCED_MESSAGE.clone_into(&mut desktop.message);
            match client.catalog(desktop.profile_id).await {
                Ok(catalog) => desktop.catalog = catalog,
                Err(error) => desktop.report_error(&error),
            }
            desktop.replace_tabs(&tabs);
            reconcile_desktop_tabs::execute((), desktop, renderer).await?;
            if std::mem::take(&mut desktop.restoring_tabs) {
                restore_first_tab(desktop, renderer).await?;
            }
        }
        DesktopEvent::Disconnected {
            generation,
            message,
        } if generation == desktop.generation => {
            desktop.connected = false;
            desktop.message = message;
        }
        DesktopEvent::Closed { key, reason } => {
            closed(&key, reason, desktop, client, renderer).await?;
        }
        DesktopEvent::NewTab => {
            if let Err(error) = client.refresh_remote_hosts().await {
                desktop.report_error(&error);
            }
            match client.catalog(desktop.profile_id).await {
                Ok(catalog) => desktop.catalog = catalog,
                Err(error) => desktop.report_error(&error),
            }
            focus_desktop::execute(FocusDesktop::Picker, desktop, renderer).await?;
        }
        DesktopEvent::SessionTitles(titles) if titles != desktop.session_titles => {
            desktop.session_titles = titles;
            retitle_desktop_tabs::execute((), desktop, renderer).await?;
        }
        DesktopEvent::TabTitleMode(mode) if mode != desktop.tab_title_mode => {
            desktop.tab_title_mode = mode;
            retitle_desktop_tabs::execute((), desktop, renderer).await?;
        }
        DesktopEvent::RemoteHosts(hosts) => {
            desktop.catalog.remote_hosts = hosts;
            match client.catalog(desktop.profile_id).await {
                Ok(catalog) => desktop.catalog = catalog,
                Err(error) => desktop.report_error(&error),
            }
            let configured = &desktop.catalog.remote_hosts;
            let tab_count = desktop.tabs.entries.len();
            desktop.tabs.entries.retain(|tab| {
                tab.session
                    .host()
                    .is_none_or(|host| configured.iter().any(|state| &state.host == host))
            });
            if desktop.tabs.entries.len() != tab_count {
                reconcile_desktop_tabs::execute((), desktop, renderer).await?;
            }
            retitle_desktop_tabs::execute((), desktop, renderer).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Lands on the first restored tab, then removes the startup picker it replaces.
async fn restore_first_tab(
    desktop: &Desktop,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    let first = desktop.tabs.entries.iter().find(|tab| !tab.stopped);
    if let Some(tab) = first {
        focus_desktop::execute(
            FocusDesktop::Session(tab.session.clone()),
            desktop,
            renderer,
        )
        .await?;
    }
    reconcile_desktop_tabs::dismiss_picker(renderer).await
}

async fn closed(
    key: &str,
    reason: NativeTabCloseReason,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    if is_picker_key(key) {
        return Ok(());
    }
    let Some(session) = desktop.session_for_key(key) else {
        return Ok(());
    };
    if !desktop.current_tabs().any(|tab| tab.session == session) {
        return Ok(());
    }
    match reason {
        NativeTabCloseReason::User if !desktop.connected => {
            "Saved tab retained while offline; reconnect will restore it."
                .clone_into(&mut desktop.message);
        }
        NativeTabCloseReason::User => {
            if let Err(error) =
                close_desktop_session::execute(session, desktop, client, renderer).await
            {
                reconcile_desktop_tabs::execute((), desktop, renderer).await?;
                return Err(error);
            }
        }
        NativeTabCloseReason::Controller => {}
        NativeTabCloseReason::Detached => {
            if let Some(tab) = desktop
                .tabs
                .entries
                .iter_mut()
                .find(|tab| tab.session == session)
            {
                tab.stopped = true;
            }
            "Terminal detached; saved tab retained. Open it in Sessions to attach again."
                .clone_into(&mut desktop.message);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use mimux_models::{
        HostSession, ProfileId, ProfileTerminalTab, ProfileTerminalTabs, ProjectId,
        RemoteHostListing, RemoteHostSessions, TerminalTabTitleMode,
        terminal_activity::{
            TerminalActivitySession, TerminalActivitySessionName, TerminalActivitySnapshot,
            TerminalSessionActivities, TerminalSessionActivity, TerminalTitle,
        },
    };

    use super::DesktopEvent;
    use crate::ghostty::{
        apply_desktop_event, change_desktop_profile, open_desktop_session,
        ports::{DesktopRenderer as _, NativeTabCloseReason},
        test_support::{
            Fixture, Settings, fixture, fixture_with, host, id, profile, remote, session,
        },
    };

    fn listing(host_name: &str, sessions: &[&str]) -> DesktopEvent {
        DesktopEvent::RemoteHosts(vec![RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host(host_name),
            listing: RemoteHostListing::Running(
                sessions.iter().map(|name| session(name)).collect(),
            ),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }])
    }

    async fn open(fixture: &mut Fixture, session: HostSession) -> anyhow::Result<()> {
        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(session),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await
    }

    fn saved_sessions(fixture: &Fixture) -> Vec<String> {
        fixture
            .client
            .saved_tabs
            .lock()
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    fn remove_native_tab(fixture: &Fixture, key: &str) {
        fixture
            .renderer
            .tabs
            .lock()
            .unwrap()
            .retain(|tab| tab.key != key);
    }

    #[tokio::test]
    async fn activity_subscriptions_name_the_tabs_on_every_host() -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture.apply(listing("notebook", &["alpha"])).await?;
        fixture
            .apply(snapshot_sessions(1, id(1), &["alpha", "alpha-1"]))
            .await?;
        open(&mut fixture, remote("notebook", "alpha")).await?;
        let subscriptions = fixture.desktop.activity_subscriptions(None);
        let sessions: Vec<_> = subscriptions
            .sessions()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(sessions, ["alpha", "alpha-1", "notebook: alpha"]);
        assert_eq!(subscriptions.viewed(), None);
        let viewing = |session: HostSession| {
            fixture
                .desktop
                .activity_subscriptions(Some(&session))
                .viewed()
                .map(ToString::to_string)
        };
        assert_eq!(
            viewing(HostSession::local(session("alpha-1"))),
            Some("alpha-1".to_owned())
        );
        assert_eq!(
            viewing(remote("notebook", "alpha")),
            Some("notebook: alpha".to_owned())
        );
        assert_eq!(viewing(HostSession::local(session("beta"))), None);
        Ok(())
    }

    #[tokio::test]
    async fn remote_tabs_follow_their_program_titles_after_their_host() -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture.apply(listing("notebook", &["alpha"])).await?;
        fixture.apply(snapshot(1, id(1))).await?;
        open(&mut fixture, remote("notebook", "alpha")).await?;
        let titled = |session: HostSession, title: &str| {
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new([(
                    TerminalActivitySession::try_from(session).unwrap(),
                    TerminalSessionActivity {
                        attention: None,
                        title: TerminalTitle::from_text(title),
                        tool: None,
                    },
                )])
                .unwrap(),
            )
        };
        fixture
            .apply(DesktopEvent::session_titles(&titled(
                remote("notebook", "alpha"),
                "vim notes",
            )))
            .await?;
        assert_eq!(fixture.renderer.titles(), ["alpha", "notebook: alpha"]);
        fixture
            .apply(DesktopEvent::TabTitleMode(
                TerminalTabTitleMode::NameAndTerminal,
            ))
            .await?;
        assert_eq!(
            fixture.renderer.titles(),
            ["alpha", "notebook: alpha | vim notes"]
        );
        fixture
            .apply(DesktopEvent::TabTitleMode(TerminalTabTitleMode::Terminal))
            .await?;
        assert_eq!(fixture.renderer.titles(), ["alpha", "notebook: vim notes"]);

        // This machine's namesake titles only its own tab.
        fixture
            .apply(DesktopEvent::session_titles(&titled(
                HostSession::local(session("alpha")),
                "htop",
            )))
            .await?;
        assert_eq!(fixture.renderer.titles(), ["htop", "notebook: alpha"]);
        fixture
            .remote_listing("notebook", Err("cannot reach notebook".to_owned()))
            .await?;
        assert_eq!(
            fixture.renderer.titles(),
            ["htop", "notebook: alpha (offline)"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn remote_tabs_save_with_the_profile_and_follow_their_hosts_reachability()
    -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture
            .apply(listing("notebook", &["alpha", "alpha-2"]))
            .await?;
        fixture.apply(snapshot(1, id(1))).await?;
        open(&mut fixture, remote("notebook", "alpha-2")).await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:notebook:alpha-2"]);
        assert_eq!(saved_sessions(&fixture), ["alpha", "notebook: alpha-2"]);

        fixture
            .remote_listing("notebook", Err("cannot reach notebook".to_owned()))
            .await?;
        assert_eq!(fixture.renderer.titles()[1], "notebook: alpha-2 (offline)");
        assert_eq!(
            fixture.desktop.state().offline_hosts[0].reason,
            "cannot reach notebook"
        );

        remove_native_tab(&fixture, "1:notebook:alpha-2");
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:notebook:alpha-2".to_owned(),
                reason: NativeTabCloseReason::User,
            })
            .await?;
        assert_eq!(saved_sessions(&fixture), ["alpha"]);
        assert_eq!(fixture.desktop.state().remote_tabs, []);
        Ok(())
    }

    #[tokio::test]
    async fn host_snapshots_preserve_offline_closures_and_remove_unconfigured_tabs()
    -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture
            .remote_listing("notebook", Ok(vec![session("alpha")]))
            .await?;
        fixture.apply(snapshot(1, id(1))).await?;
        open(&mut fixture, remote("notebook", "alpha")).await?;
        fixture
            .apply(DesktopEvent::Disconnected {
                generation: 1,
                message: "Offline".to_owned(),
            })
            .await?;
        remove_native_tab(&fixture, "1:notebook:alpha");
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:notebook:alpha".to_owned(),
                reason: NativeTabCloseReason::User,
            })
            .await?;
        fixture
            .remote_listing("notebook", Err("host unreachable".to_owned()))
            .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        assert_eq!(saved_sessions(&fixture), ["alpha", "notebook: alpha"]);

        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(
                    id(1),
                    vec![
                        ProfileTerminalTab::new(
                            ProjectId::try_new("ALP".to_owned())?,
                            HostSession::local(session("alpha")),
                        ),
                        ProfileTerminalTab::new(
                            ProjectId::try_new("ALP".to_owned())?,
                            remote("notebook", "alpha"),
                        ),
                    ],
                )?,
            })
            .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:notebook:alpha"]);
        fixture.apply(DesktopEvent::RemoteHosts(Vec::new())).await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        assert_eq!(
            fixture.desktop.state().remote_tabs,
            Vec::<mimux_wire::ghostty::RemoteSessionEntry>::new()
        );
        assert_eq!(saved_sessions(&fixture), ["alpha", "notebook: alpha"]);
        Ok(())
    }

    #[tokio::test]
    async fn snapshots_restore_remote_tabs_only_for_listed_hosts() -> anyhow::Result<()> {
        let tabs = |generation| DesktopEvent::Snapshot {
            generation,
            tabs: ProfileTerminalTabs::try_new(
                id(1),
                vec![
                    ProfileTerminalTab::new(
                        ProjectId::try_new("ALP".to_owned()).unwrap(),
                        HostSession::local(session("alpha")),
                    ),
                    ProfileTerminalTab::new(
                        ProjectId::try_new("ALP".to_owned()).unwrap(),
                        remote("notebook", "alpha-2"),
                    ),
                ],
            )
            .unwrap(),
        };
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture.apply(tabs(1)).await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:notebook:alpha-2"]);
        fixture.apply(snapshot(1, id(1))).await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);

        let mut fixture = fixture_with(&[], Settings::new()).await?;
        fixture.apply(tabs(1)).await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        Ok(())
    }

    fn snapshot(generation: u64, profile_id: ProfileId) -> DesktopEvent {
        snapshot_sessions(generation, profile_id, &["alpha"])
    }

    fn snapshot_sessions(
        generation: u64,
        profile_id: ProfileId,
        sessions: &[&str],
    ) -> DesktopEvent {
        DesktopEvent::Snapshot {
            generation,
            tabs: ProfileTerminalTabs::try_new(
                profile_id,
                sessions
                    .iter()
                    .map(|name| {
                        ProfileTerminalTab::new(
                            ProjectId::try_new(
                                if name.starts_with("beta") {
                                    "BET"
                                } else {
                                    "ALP"
                                }
                                .to_owned(),
                            )
                            .unwrap(),
                            HostSession::local(session(name)),
                        )
                    })
                    .collect(),
            )
            .unwrap(),
        }
    }

    #[tokio::test]
    async fn profile_switch_ignores_previous_generation_and_foreign_snapshots() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        change_desktop_profile::execute(
            id(2),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: NativeTabCloseReason::User,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(
            apply_desktop_event::execute(
                snapshot(2, id(1)),
                &mut fixture.desktop,
                &mut fixture.client,
                &fixture.renderer,
                &fixture.settings
            )
            .await
            .is_err()
        );
        assert_eq!(fixture.desktop.state().profile, 2);
        assert_eq!(fixture.desktop.state().tabs, Vec::<String>::new());
        assert!(!fixture.desktop.state().connected);
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [HostSession::local(session("alpha"))]
        );
        assert_eq!(fixture.client.active, Some(id(1)));
        Ok(())
    }

    #[tokio::test]
    async fn profile_switch_retains_shared_native_tabs_and_applies_their_closures()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture.client.profiles.lock().unwrap()[1] = profile(2, "Phone", &["ALP", "BET"]);
        fixture
            .apply(snapshot_sessions(1, id(1), &["alpha", "alpha-1"]))
            .await?;
        fixture.renderer.create_picker_tab().await?;
        let retained_id = fixture.renderer.tabs.lock().unwrap()[0].id;
        let picker_id = fixture.renderer.tabs.lock().unwrap()[2].id;
        change_desktop_profile::execute(
            id(2),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.settings,
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-1", "settings"]
        );
        assert_eq!(fixture.desktop.state().tabs, Vec::<String>::new());
        assert_eq!(fixture.desktop.state().stopped, Vec::<String>::new());
        fixture
            .apply(snapshot_sessions(2, id(2), &["beta", "alpha"]))
            .await?;
        assert_eq!(fixture.renderer.keys(), ["2:beta", "1:alpha", "settings"]);
        assert_eq!(fixture.renderer.tabs.lock().unwrap()[1].id, retained_id);
        assert_eq!(fixture.renderer.tabs.lock().unwrap()[2].id, picker_id);
        assert_eq!(fixture.desktop.state().tabs, ["beta", "alpha"]);
        let moves = fixture.renderer.moves.load(Ordering::Relaxed);
        fixture
            .apply(snapshot_sessions(2, id(2), &["beta", "alpha"]))
            .await?;
        assert_eq!(fixture.renderer.moves.load(Ordering::Relaxed), moves);
        fixture
            .apply(DesktopEvent::TabTitleMode(TerminalTabTitleMode::Terminal))
            .await?;
        fixture
            .apply(DesktopEvent::SessionTitles(
                [(
                    HostSession::local(session("alpha")),
                    TerminalTitle::from_text("Retained").unwrap(),
                )]
                .into(),
            ))
            .await?;
        assert_eq!(fixture.renderer.titles(), ["beta", "Retained", "Mimux"]);
        fixture.renderer.close_tab(retained_id).await?;
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: NativeTabCloseReason::User,
            })
            .await?;
        assert_eq!(fixture.desktop.state().tabs, ["beta"]);
        assert_eq!(*fixture.client.saved_tabs.lock().unwrap(), []);
        Ok(())
    }

    #[tokio::test]
    async fn switching_away_and_back_rejects_closures_from_replaced_native_tabs()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture.apply(snapshot(1, id(1))).await?;
        for (generation, profile, sessions) in [(2, id(2), vec!["beta"]), (3, id(1), vec!["alpha"])]
        {
            change_desktop_profile::execute(
                profile,
                &mut fixture.desktop,
                &fixture.client,
                &fixture.settings,
            )
            .await?;
            fixture
                .apply(snapshot_sessions(generation, profile, &sessions))
                .await?;
        }
        assert_eq!(fixture.renderer.keys(), ["3:alpha", "settings"]);
        for reason in [
            NativeTabCloseReason::User,
            NativeTabCloseReason::Controller,
            NativeTabCloseReason::Detached,
        ] {
            fixture
                .apply(DesktopEvent::Closed {
                    key: "1:alpha".to_owned(),
                    reason,
                })
                .await?;
        }
        assert_eq!(fixture.desktop.state().tabs, ["alpha"]);
        assert_eq!(fixture.desktop.state().stopped, Vec::<String>::new());
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [HostSession::local(session("alpha"))]
        );
        Ok(())
    }

    #[tokio::test]
    async fn offline_and_process_closures_preserve_intent_and_explicit_open_reattaches()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            DesktopEvent::Disconnected {
                generation: 1,
                message: "Offline".to_owned(),
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: NativeTabCloseReason::User,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.desktop.state().tabs, ["alpha"]);
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [HostSession::local(session("alpha"))]
        );
        assert!(
            open_desktop_session::execute(
                open_desktop_session::OpenDesktopSession::new(HostSession::local(session("alpha"))),
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
            .is_err()
        );
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        fixture
            .renderer
            .tabs
            .lock()
            .unwrap()
            .retain(|tab| tab.key != "1:alpha");
        apply_desktop_event::execute(
            DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: NativeTabCloseReason::Detached,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.desktop.state().stopped, ["alpha"]);
        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(HostSession::local(session("alpha"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.desktop.state().stopped, Vec::<String>::new());
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        Ok(())
    }

    #[tokio::test]
    async fn failed_native_close_restores_surface_and_sessions_outside_profile_cannot_open()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        fixture.client.reject_close = true;
        fixture
            .renderer
            .tabs
            .lock()
            .unwrap()
            .retain(|tab| tab.key != "1:alpha");
        assert!(
            apply_desktop_event::execute(
                DesktopEvent::Closed {
                    key: "1:alpha".to_owned(),
                    reason: NativeTabCloseReason::User
                },
                &mut fixture.desktop,
                &mut fixture.client,
                &fixture.renderer,
                &fixture.settings
            )
            .await
            .is_err()
        );
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        assert!(
            open_desktop_session::execute(
                open_desktop_session::OpenDesktopSession::new(HostSession::local(session("beta"))),
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
            .is_err()
        );
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [HostSession::local(session("alpha"))]
        );
        Ok(())
    }

    #[tokio::test]
    async fn restored_tabs_replace_the_startup_picker_and_later_pickers_stay_until_used()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        apply_desktop_event::execute(
            DesktopEvent::NewTab,
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "settings"]);
        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(HostSession::local(session("alpha"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        Ok(())
    }

    #[tokio::test]
    async fn startup_without_saved_tabs_keeps_the_picker() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), [""]);
        Ok(())
    }

    #[tokio::test]
    async fn a_remote_close_of_the_last_session_leaves_the_picker_in_its_place()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            snapshot(1, id(1)),
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        apply_desktop_event::execute(
            DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["settings"]);
        Ok(())
    }

    #[tokio::test]
    async fn session_tabs_follow_their_program_titles_in_the_selected_mode() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let mut apply = async |event| {
            apply_desktop_event::execute(
                event,
                &mut fixture.desktop,
                &mut fixture.client,
                &fixture.renderer,
                &fixture.settings,
            )
            .await
        };
        apply(snapshot(1, id(1))).await?;
        let titled = TerminalActivitySnapshot::Known(TerminalSessionActivities::try_new([(
            TerminalActivitySession::local(TerminalActivitySessionName::try_new(
                "alpha".to_owned(),
            )?),
            TerminalSessionActivity {
                attention: None,
                title: TerminalTitle::from_text("\u{2733} Fix bug"),
                tool: None,
            },
        )])?);
        apply(DesktopEvent::session_titles(&titled)).await?;
        assert_eq!(fixture.renderer.titles(), ["alpha"]);
        apply(DesktopEvent::TabTitleMode(
            TerminalTabTitleMode::NameAndTerminal,
        ))
        .await?;
        assert_eq!(fixture.renderer.titles(), ["alpha | \u{2733} Fix bug"]);
        apply(DesktopEvent::TabTitleMode(TerminalTabTitleMode::Terminal)).await?;
        assert_eq!(fixture.renderer.titles(), ["\u{2733} Fix bug"]);
        apply(DesktopEvent::session_titles(
            &TerminalActivitySnapshot::Unavailable,
        ))
        .await?;
        assert_eq!(fixture.renderer.titles(), ["alpha"]);
        Ok(())
    }
}
