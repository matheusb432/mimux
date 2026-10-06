use anyhow::Context as _;
use mimux_models::{ProjectId, SessionName};

use super::{
    Desktop,
    focus_desktop::{self, FocusDesktop},
    get_desktop_catalog,
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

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
    let catalog = get_desktop_catalog::execute(desktop.profile_id, client).await?;
    let entry = catalog
        .sessions
        .iter()
        .find(|entry| entry.session == session.as_ref())
        .context("session does not belong to the desktop profile")?;
    if !entry.live {
        client
            .create_session(&ProjectId::try_new(entry.project.clone())?, &session)
            .await?;
        let key = desktop.session_key(&session);
        if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
            renderer.close_tab(tab.id).await?;
        }
    }
    client.open_tab(desktop.profile_id, &session).await?;
    desktop
        .state
        .stopped
        .retain(|stopped| stopped != session.as_ref());
    if !desktop.state.tabs.iter().any(|tab| tab == session.as_ref()) {
        desktop.state.tabs.push(session.to_string());
        desktop
            .tab_generations
            .insert(session.clone(), desktop.generation);
    }
    desktop.state.catalog = catalog;
    reconcile_desktop_tabs::execute((), desktop, renderer).await?;
    focus_desktop::execute(FocusDesktop::Session(session), desktop, renderer).await?;
    reconcile_desktop_tabs::dismiss_picker(renderer).await
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileTerminalTabs;

    use crate::ghostty::{
        DesktopEvent, apply_desktop_event, open_desktop_session,
        test_support::{fixture, id, session},
    };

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
        )
        .await?;
        open_desktop_session::execute(
            session("alpha-1"),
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
                .contains(&session("alpha-1"))
        );
        assert_eq!(fixture.desktop.state().tabs, ["alpha-1"]);
        assert_eq!(fixture.renderer.keys(), ["1:alpha-1"]);
        Ok(())
    }
}
