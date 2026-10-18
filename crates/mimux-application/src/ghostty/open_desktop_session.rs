use anyhow::Context as _;
use mimux_models::{HostSession, RemoteHost};

use super::{
    Desktop,
    focus_desktop::{self, FocusDesktop},
    get_desktop_catalog::{self, DesktopSession},
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

/// Opens a profile session in its tab, starting a missing session first. A remote session starts
/// once its host's latest listing shows it missing; while the host is unreachable or not yet
/// listed, its tab waits for it.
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
    let catalog = get_desktop_catalog::execute((), client).await?;
    let entry = catalog
        .sessions(desktop.profile_id, &desktop.hosts, &desktop.remote_tabs())
        .into_iter()
        .find(|entry| entry.in_profile && entry.session == session)
        .context("session does not belong to the desktop profile")?;
    if let Some(host) = session.host() {
        start_missing_remote_session(host, &entry, desktop, client).await?;
    } else if !entry.live {
        client
            .create_session(&entry.project, session.name())
            .await?;
        let key = desktop.session_key(&session);
        if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
            renderer.close_tab(tab.id).await?;
        }
    }
    client.open_tab(desktop.profile_id, &session).await?;
    desktop.catalog = catalog;
    desktop.open_tab(entry.project, session.clone());
    reconcile_desktop_tabs::execute((), desktop, renderer).await?;
    focus_desktop::execute(FocusDesktop::Session(session), desktop, renderer).await?;
    reconcile_desktop_tabs::dismiss_picker(renderer).await
}

async fn start_missing_remote_session(
    host: &RemoteHost,
    entry: &DesktopSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
) -> anyhow::Result<()> {
    let state = desktop
        .hosts
        .iter_mut()
        .find(|state| &state.host == host)
        .with_context(|| format!("{host} is not a configured remote host"))?;
    let name = entry.session.name();
    if state.lists_as_ended(name) {
        client
            .create_remote_session(host, &entry.project, name)
            .await?;
        state.sessions.push(name.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, ProfileTerminalTabs};

    use crate::ghostty::{
        DesktopEvent, apply_desktop_event, open_desktop_session,
        test_support::{Settings, fixture, fixture_with, host, id, remote, session},
    };

    #[tokio::test]
    async fn remote_sessions_attach_while_running_or_wait_while_their_host_is_unreachable()
    -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        let listing = |listing| DesktopEvent::RemoteSessions {
            host: host("notebook"),
            listing,
        };
        fixture
            .apply(listing(Ok(vec![session("alpha"), session("beta")])))
            .await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        let mut open = async |session| {
            open_desktop_session::execute(
                session,
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
        };
        assert!(open(remote("notebook", "beta")).await.is_err());
        open(remote("notebook", "alpha")).await?;
        assert_eq!(fixture.renderer.keys(), ["1:notebook:alpha"]);
        assert_eq!(fixture.renderer.titles(), ["notebook: alpha"]);
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [
                HostSession::local(session("alpha")),
                remote("notebook", "alpha")
            ]
        );

        fixture.renderer.tabs.lock().unwrap().clear();
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:notebook:alpha".to_owned(),
                reason: "process".to_owned(),
            })
            .await?;
        fixture
            .apply(listing(Err("cannot reach notebook".to_owned())))
            .await?;
        open_desktop_session::execute(
            remote("notebook", "alpha"),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.desktop.state().remote_stopped, []);
        assert_eq!(fixture.renderer.titles(), ["notebook: alpha (offline)"]);
        assert_eq!(*fixture.client.remote_created.lock().unwrap(), []);
        Ok(())
    }

    #[tokio::test]
    async fn opening_a_session_its_host_lists_as_missing_starts_it_there() -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture
            .apply(DesktopEvent::RemoteSessions {
                host: host("notebook"),
                listing: Ok(Vec::new()),
            })
            .await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        open_desktop_session::execute(
            remote("notebook", "alpha"),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(
            *fixture.client.remote_created.lock().unwrap(),
            [remote("notebook", "alpha")]
        );
        assert_eq!(fixture.renderer.keys(), ["1:notebook:alpha"]);
        let state = fixture.desktop.state();
        let row = state
            .catalog
            .sessions
            .iter()
            .find(|entry| entry.host.as_deref() == Some("notebook") && entry.session == "alpha")
            .unwrap();
        assert!(row.live);
        Ok(())
    }

    #[tokio::test]
    async fn available_projects_must_join_the_profile_before_opening_a_session()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        assert!(
            open_desktop_session::execute(
                HostSession::local(session("beta")),
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
            .is_err()
        );
        assert_eq!(fixture.desktop.state().tabs, Vec::<String>::new());
        assert!(
            !fixture
                .client
                .live
                .lock()
                .unwrap()
                .contains(&session("beta"))
        );
        Ok(())
    }

    #[tokio::test]
    async fn opening_missing_project_session_creates_it_and_persists_tab_intent()
    -> anyhow::Result<()> {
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
        open_desktop_session::execute(
            HostSession::local(session("alpha-1")),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert!(
            fixture
                .client
                .live
                .lock()
                .unwrap()
                .contains(&session("alpha-1"))
        );
        assert!(
            fixture
                .client
                .saved_tabs
                .lock()
                .unwrap()
                .contains(&HostSession::local(session("alpha-1")))
        );
        assert_eq!(fixture.desktop.state().tabs, ["alpha-1"]);
        assert_eq!(fixture.renderer.keys(), ["1:alpha-1"]);
        Ok(())
    }
}
