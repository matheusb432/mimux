use mimux_models::HostSession;

use super::{
    Desktop, get_desktop_catalog,
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

/// Ends a profile session's multiplexer session, on this machine or through its host's own
/// Mimux; the server closes its saved tabs everywhere.
#[cqrsy::command]
pub async fn execute(
    session: HostSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let mut catalog = get_desktop_catalog::execute((), client).await?;
    anyhow::ensure!(
        catalog
            .sessions(desktop.profile_id, &desktop.hosts, &desktop.remote_tabs())
            .iter()
            .any(|entry| entry.in_profile && entry.session == session),
        "session does not belong to the desktop profile"
    );
    client.delete_session(&session).await?;
    match session.host() {
        Some(host) => {
            if let Some(state) = desktop.hosts.iter_mut().find(|state| &state.host == host) {
                state.sessions.retain(|name| name != session.name());
            }
        }
        None => catalog.live.retain(|live| live != session.name()),
    }
    desktop.catalog = catalog;
    desktop.remove_tab(&session);
    reconcile_desktop_tabs::execute((), desktop, renderer).await
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, ProfileTerminalTab, ProfileTerminalTabs, ProjectId};

    use crate::ghostty::{
        DesktopEvent, apply_desktop_event, kill_desktop_session, open_desktop_session,
        test_support::{Settings, fixture, fixture_with, host, id, remote, session},
    };

    #[tokio::test]
    async fn killing_an_open_session_ends_it_and_leaves_the_picker_without_a_detached_tab()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        apply_desktop_event::execute(
            DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(
                    id(1),
                    vec![ProfileTerminalTab::new(
                        ProjectId::try_new("ALP".to_owned())?,
                        HostSession::local(session("alpha")),
                    )],
                )?,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        kill_desktop_session::execute(
            HostSession::local(session("alpha")),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        apply_desktop_event::execute(
            DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: "process".to_owned(),
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;

        assert_eq!(*fixture.client.live.lock().unwrap(), []);
        assert_eq!(*fixture.client.saved_tabs.lock().unwrap(), []);
        let state = fixture.desktop.state();
        assert_eq!(state.tabs, Vec::<String>::new());
        assert_eq!(state.stopped, Vec::<String>::new());
        assert!(state.catalog.sessions.iter().all(|entry| !entry.live));
        assert_eq!(fixture.renderer.keys(), ["settings"]);
        Ok(())
    }

    #[tokio::test]
    async fn sessions_outside_the_profile_cannot_be_killed() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture.client.live.lock().unwrap().push(session("beta"));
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

        assert!(
            kill_desktop_session::execute(
                HostSession::local(session("beta")),
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
            .is_err()
        );
        assert!(
            fixture
                .client
                .live
                .lock()
                .unwrap()
                .contains(&session("beta"))
        );
        Ok(())
    }

    #[tokio::test]
    async fn killing_a_remote_session_ends_it_through_the_server_and_closes_its_tab()
    -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture
            .apply(DesktopEvent::RemoteSessions {
                host: host("notebook"),
                listing: Ok(vec![session("alpha-2")]),
            })
            .await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        open_desktop_session::execute(
            remote("notebook", "alpha-2"),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:notebook:alpha-2"]);

        kill_desktop_session::execute(
            remote("notebook", "alpha-2"),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [HostSession::local(session("alpha"))]
        );
        assert_eq!(fixture.renderer.keys(), ["settings"]);
        assert!(
            fixture
                .desktop
                .state()
                .catalog
                .sessions
                .iter()
                .filter(|entry| entry.host.is_some())
                .all(|entry| !entry.live)
        );
        Ok(())
    }
}
