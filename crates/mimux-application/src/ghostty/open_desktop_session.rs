use anyhow::Context as _;
use mimux_models::HostSession;

use super::{
    Desktop,
    focus_desktop::{self, FocusDesktop},
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

/// A profile session to open, the tab of its project a new tab goes right after, and whether its
/// tab shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenDesktopSession {
    pub session: HostSession,
    pub insert_after: Option<HostSession>,
    /// Whether the tab shows once open; otherwise the shown tab and the picker stay as they were.
    pub show: bool,
}

impl OpenDesktopSession {
    /// Shows `session` in its tab, a new one going after its project's other tabs.
    #[must_use]
    pub const fn new(session: HostSession) -> Self {
        Self {
            session,
            insert_after: None,
            show: true,
        }
    }
}

/// Opens a profile session in its tab, starting a missing session first, and shows it when the
/// command asks. A remote session starts once its host's latest listing shows it missing; while
/// the host is unreachable or not yet listed, its tab waits for it.
#[cqrsy::command]
pub async fn execute(
    command: OpenDesktopSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    let OpenDesktopSession {
        session,
        insert_after,
        show,
    } = command;
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let catalog = client.catalog(desktop.profile_id).await?;
    let entry = catalog
        .sessions
        .iter()
        .find(|entry| entry.in_profile && entry.session == session)
        .context("session does not belong to the desktop profile")?;
    let should_start = session.host().map_or(!entry.live, |host| {
        catalog
            .remote_hosts
            .iter()
            .find(|state| &state.host == host)
            .is_some_and(|state| state.listing.lists_as_ended(session.name()))
    });
    if should_start {
        client.ensure_session(&session).await?;
    }
    // A stopped tab's native surface may remain, showing why it ended; a fresh one replaces it.
    let replace_native = (should_start && session.host().is_none()) || desktop.is_stopped(&session);
    if replace_native {
        let key = desktop.session_key(&session);
        if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
            renderer.close_tab(tab.id).await?;
        }
    }
    client
        .open_tab(desktop.profile_id, &session, insert_after.as_ref())
        .await?;
    desktop.catalog = client.catalog(desktop.profile_id).await?;
    desktop.open_tab(session.clone(), insert_after.as_ref());
    reconcile_desktop_tabs::execute((), desktop, renderer).await?;
    if !show {
        return Ok(());
    }
    focus_desktop::execute(FocusDesktop::Session(session), desktop, renderer).await?;
    reconcile_desktop_tabs::dismiss_picker(renderer).await
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, ProfileTerminalTabs};

    use crate::ghostty::{
        DesktopEvent, apply_desktop_event, open_desktop_session,
        ports::{DesktopRenderer as _, NativeTabCloseReason},
        test_support::{Settings, fixture, fixture_with, id, remote, session},
    };

    #[tokio::test]
    async fn remote_sessions_attach_while_running_or_wait_while_their_host_is_unreachable()
    -> anyhow::Result<()> {
        let mut fixture = fixture_with(&["notebook"], Settings::new()).await?;
        fixture
            .remote_listing("notebook", Ok(vec![session("alpha"), session("beta")]))
            .await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        let mut open = async |session| {
            open_desktop_session::execute(
                open_desktop_session::OpenDesktopSession::new(session),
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
                reason: NativeTabCloseReason::Detached,
            })
            .await?;
        fixture
            .remote_listing("notebook", Err("cannot reach notebook".to_owned()))
            .await?;
        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(remote("notebook", "alpha")),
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
        fixture.remote_listing("notebook", Ok(Vec::new())).await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(remote("notebook", "alpha")),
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
                open_desktop_session::OpenDesktopSession::new(HostSession::local(session("beta"))),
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
            open_desktop_session::OpenDesktopSession::new(HostSession::local(session("alpha-1"))),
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

    #[tokio::test]
    async fn a_new_tab_opens_right_after_the_tab_it_names() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let local = |name: &str| HostSession::local(session(name));
        *fixture.client.saved_tabs.lock().unwrap() = vec![local("alpha"), local("alpha-2")];
        let tab = |name: &str| {
            mimux_models::ProfileTerminalTab::new(
                mimux_models::ProjectId::try_new("ALP".to_owned()).unwrap(),
                local(name),
            )
        };
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![tab("alpha"), tab("alpha-2")])?,
            })
            .await?;

        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession {
                session: local("alpha-1"),
                insert_after: Some(local("alpha")),
                show: true,
            },
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-1", "1:alpha-2"]
        );
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [local("alpha"), local("alpha-1"), local("alpha-2")]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_tab_opened_without_showing_leaves_the_shown_tab_and_the_picker() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        let local = |name: &str| HostSession::local(session(name));
        *fixture.client.saved_tabs.lock().unwrap() = vec![local("alpha"), local("alpha-2")];
        let tab = |name: &str| {
            mimux_models::ProfileTerminalTab::new(
                mimux_models::ProjectId::try_new("ALP".to_owned()).unwrap(),
                local(name),
            )
        };
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![tab("alpha"), tab("alpha-2")])?,
            })
            .await?;
        // The session palette shows over the tabs.
        fixture.renderer.create_picker_tab().await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-2", "settings"]
        );
        let focused = fixture.renderer.focused.lock().unwrap().clone();

        let open = |session: &str, show| open_desktop_session::OpenDesktopSession {
            session: local(session),
            insert_after: Some(local("alpha")),
            show,
        };
        open_desktop_session::execute(
            open("alpha-1", false),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-1", "1:alpha-2", "settings"]
        );
        assert_eq!(*fixture.renderer.focused.lock().unwrap(), focused);

        open_desktop_session::execute(
            open("alpha-3", true),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        let shown = fixture.renderer.tabs.lock().unwrap()[1].id;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-3", "1:alpha-1", "1:alpha-2"]
        );
        assert_eq!(
            fixture.renderer.focused.lock().unwrap().last(),
            Some(&shown)
        );
        Ok(())
    }

    #[tokio::test]
    async fn reopening_a_detached_tab_replaces_the_native_tab_it_left_behind() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(
                    id(1),
                    vec![mimux_models::ProfileTerminalTab::new(
                        mimux_models::ProjectId::try_new("ALP".to_owned())?,
                        HostSession::local(session("alpha")),
                    )],
                )?,
            })
            .await?;
        let detached_id = fixture.renderer.tabs.lock().unwrap()[0].id;
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:alpha".to_owned(),
                reason: NativeTabCloseReason::Detached,
            })
            .await?;
        assert_eq!(fixture.desktop.state().stopped, ["alpha"]);
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);

        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(HostSession::local(session("alpha"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        assert_ne!(fixture.renderer.tabs.lock().unwrap()[0].id, detached_id);
        assert_eq!(fixture.desktop.state().stopped, Vec::<String>::new());
        Ok(())
    }

    #[tokio::test]
    async fn reopening_a_numbered_tab_whose_session_ended_starts_that_session() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        let ended = HostSession::local(session("alpha-3"));
        fixture
            .client
            .saved_tabs
            .lock()
            .unwrap()
            .push(ended.clone());
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(
                    id(1),
                    vec![mimux_models::ProfileTerminalTab::new(
                        mimux_models::ProjectId::try_new("ALP".to_owned())?,
                        ended.clone(),
                    )],
                )?,
            })
            .await?;
        fixture
            .apply(DesktopEvent::Closed {
                key: "1:alpha-3".to_owned(),
                reason: NativeTabCloseReason::Detached,
            })
            .await?;

        open_desktop_session::execute(
            open_desktop_session::OpenDesktopSession::new(ended),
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
                .contains(&session("alpha-3"))
        );
        assert_eq!(fixture.renderer.keys(), ["1:alpha-3"]);
        assert_eq!(fixture.desktop.state().stopped, Vec::<String>::new());
        Ok(())
    }
}
