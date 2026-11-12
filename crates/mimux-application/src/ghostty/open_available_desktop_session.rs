use anyhow::Context as _;

use super::{
    Desktop,
    open_desktop_session::{self, OpenDesktopSession},
    ports::{DesktopClient, DesktopRenderer},
};

/// Opens a session of an active project outside the desktop profile by adding the project to the
/// profile first; a session of a member project opens directly. Joining starts a new saved-tab
/// subscription, since the previous one may still deliver tabs it read before the open saved its
/// tab, which would close that tab again.
#[cqrsy::command]
pub async fn execute(
    command: OpenDesktopSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let catalog = client.catalog(desktop.profile_id).await?;
    let entry = catalog
        .sessions
        .iter()
        .find(|entry| entry.session == command.session)
        .context("session belongs to no active project")?;
    if entry.in_profile {
        return open_desktop_session::execute(command, desktop, client, renderer).await;
    }
    client
        .add_profile_project(desktop.profile_id, &entry.project)
        .await?;
    open_desktop_session::execute(command, desktop, client, renderer).await?;
    desktop.generation = desktop
        .generation
        .checked_add(1)
        .context("desktop generation overflow")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, ProfileTerminalTab, ProfileTerminalTabs, ProjectId};

    use crate::ghostty::{
        DesktopEvent, open_available_desktop_session,
        open_desktop_session::OpenDesktopSession,
        test_support::{fixture, id, session},
    };

    #[tokio::test]
    async fn an_outside_project_joins_the_profile_before_its_session_opens() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;

        open_available_desktop_session::execute(
            OpenDesktopSession::new(HostSession::local(session("beta"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;

        let work = fixture.client.profiles.lock().unwrap()[0].clone();
        let members: Vec<_> = work
            .projects()
            .iter()
            .map(mimux_models::ProfileProject::id)
            .collect();
        assert_eq!(
            members,
            [
                &ProjectId::try_new("ALP".to_owned())?,
                &ProjectId::try_new("BET".to_owned())?
            ]
        );
        assert!(
            fixture
                .client
                .live
                .lock()
                .unwrap()
                .contains(&session("beta"))
        );
        assert_eq!(fixture.renderer.keys(), ["1:beta"]);
        assert!(
            fixture
                .desktop
                .catalog()
                .sessions
                .iter()
                .all(|entry| entry.in_profile)
        );
        Ok(())
    }

    fn tab(project: &str, name: &str) -> ProfileTerminalTab {
        ProfileTerminalTab::new(
            ProjectId::try_new(project.to_owned()).unwrap(),
            HostSession::local(session(name)),
        )
    }

    #[tokio::test]
    async fn tab_reports_read_before_the_project_joined_leave_its_opened_tab() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        open_available_desktop_session::execute(
            OpenDesktopSession::new(HostSession::local(session("beta"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:beta"]);

        // Read before beta's tab was saved, with the tabs that joined the profile with its project.
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![tab("ALP", "alpha")])?,
            })
            .await?;
        assert_eq!(fixture.renderer.keys(), ["1:beta"]);
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: fixture.desktop.subscription().generation,
                tabs: ProfileTerminalTabs::try_new(
                    id(1),
                    vec![tab("ALP", "alpha"), tab("BET", "beta")],
                )?,
            })
            .await?;
        assert_eq!(fixture.renderer.keys(), ["2:alpha", "1:beta"]);
        Ok(())
    }
}
