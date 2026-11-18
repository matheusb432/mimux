use anyhow::Context as _;

use super::{
    Desktop,
    open_desktop_session::{self, OpenDesktopSession},
    ports::{DesktopClient, DesktopRenderer},
    quake_sessions,
};

/// Where a session the desktop was asked to open belongs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenedAvailableSession {
    /// Its tab opened in the profile, which gained its project when it lacked it.
    InProfile,
    /// It runs outside every active project, so no profile holds a tab for it and nothing
    /// opened; the quake window keeps such sessions.
    OutsideEveryProject,
}

/// Opens a session of an active project outside the desktop profile by adding the project to the
/// profile first; a session of a member project opens directly. A running session outside every
/// active project opens nothing and says so. Joining starts a new saved-tab subscription, since
/// the previous one may still deliver tabs it read before the open saved its tab, which would
/// close that tab again.
#[cqrsy::command]
pub async fn execute(
    command: OpenDesktopSession,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<OpenedAvailableSession> {
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let catalog = client.catalog(desktop.profile_id).await?;
    let Some(entry) = catalog
        .sessions
        .iter()
        .find(|entry| entry.session == command.session)
    else {
        let local_sessions = client.local_sessions().await?;
        anyhow::ensure!(
            quake_sessions::still_runs(&command.session, &local_sessions, &catalog.remote_hosts),
            "{} isn't running",
            command.session
        );
        return Ok(OpenedAvailableSession::OutsideEveryProject);
    };
    if entry.in_profile {
        open_desktop_session::execute(command, desktop, client, renderer).await?;
        return Ok(OpenedAvailableSession::InProfile);
    }
    client
        .add_profile_project(desktop.profile_id, &entry.project)
        .await?;
    open_desktop_session::execute(command, desktop, client, renderer).await?;
    desktop.generation = desktop
        .generation
        .checked_add(1)
        .context("desktop generation overflow")?;
    Ok(OpenedAvailableSession::InProfile)
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, ProfileTerminalTab, ProfileTerminalTabs, ProjectId};

    use crate::ghostty::{
        DesktopEvent,
        open_available_desktop_session::{self, OpenedAvailableSession},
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

        let opened = open_available_desktop_session::execute(
            OpenDesktopSession::new(HostSession::local(session("beta"))),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await?;
        assert_eq!(opened, OpenedAvailableSession::InProfile);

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

    #[tokio::test]
    async fn a_running_session_outside_every_project_opens_no_tab_and_a_stopped_one_fails()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), vec![])?,
            })
            .await?;
        fixture.client.live.lock().unwrap().push(session("scratch"));
        let tabs_before = fixture.renderer.keys();
        let mut open = async |name: &str| {
            open_available_desktop_session::execute(
                OpenDesktopSession::new(HostSession::local(session(name))),
                &mut fixture.desktop,
                &fixture.client,
                &fixture.renderer,
            )
            .await
        };

        assert_eq!(
            open("scratch").await?,
            OpenedAvailableSession::OutsideEveryProject
        );
        let stopped = open("gone").await.unwrap_err();
        assert_eq!(stopped.to_string(), "gone isn't running");
        assert_eq!(fixture.renderer.keys(), tabs_before, "neither opened a tab");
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
