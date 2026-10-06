use anyhow::Context as _;
use mimux_models::SessionName;

use super::{
    Desktop, get_desktop_catalog,
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

/// Ends a profile session's multiplexer session; the server closes its saved tabs everywhere.
#[cqrsy::command]
pub async fn execute(
    session: SessionName,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        desktop.state.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let mut catalog = get_desktop_catalog::execute(desktop.profile_id, client).await?;
    let entry = catalog
        .sessions
        .iter_mut()
        .find(|entry| entry.session == session.as_ref())
        .context("session does not belong to the desktop profile")?;
    client.delete_session(&session).await?;
    entry.live = false;
    desktop.state.catalog = catalog;
    desktop.remove_tab(&session);
    reconcile_desktop_tabs::execute((), desktop, renderer).await
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileTerminalTab, ProfileTerminalTabs, ProjectId};

    use crate::ghostty::{
        DesktopEvent, apply_desktop_event, kill_desktop_session,
        test_support::{fixture, id, session},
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
                        session("alpha"),
                    )],
                )?,
            },
            &mut fixture.desktop,
            &mut fixture.client,
            &fixture.renderer,
        )
        .await?;
        kill_desktop_session::execute(
            session("alpha"),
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
        )
        .await?;

        assert!(
            kill_desktop_session::execute(
                session("beta"),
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
}
