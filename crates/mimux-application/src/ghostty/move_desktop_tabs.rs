use anyhow::Context as _;
use mimux_models::{
    HostSession, ProfileTerminalTab, ProfileTerminalTabs, ProjectBeside, ProjectId,
    move_project_beside, reorder_sessions_in_place,
};

use super::{
    Desktop,
    ports::{DesktopClient, DesktopRenderer},
    reconcile_desktop_tabs,
};

/// A drop on the window's tab row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MoveDesktopTabs {
    /// Tabs of `project` the window shows, in their new order; its other tabs keep their places.
    Tabs {
        project: ProjectId,
        sessions: Vec<HostSession>,
    },
    /// The run of `project`'s tabs moved beside another project's run, so the project moves
    /// beside that project in the profile.
    Project {
        project: ProjectId,
        beside: ProjectBeside,
    },
}

/// What a move saves, against what the desktop last read.
enum MoveSave {
    Tabs {
        project: ProjectId,
        order: Vec<HostSession>,
        observed: Vec<HostSession>,
    },
    Projects {
        order: Vec<ProjectId>,
        observed: Vec<ProjectId>,
    },
}

/// Shows the moved tabs at once, then saves the move for every client. When the move does not
/// apply or its save fails, as it does once another client changed the project's tabs or the
/// profile's projects first, the tabs return to the order the server last sent, which the window
/// may have left already.
#[cqrsy::command]
pub async fn execute(
    command: MoveDesktopTabs,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    renderer: &impl DesktopRenderer,
) -> anyhow::Result<()> {
    let planned = gather(&command, desktop);
    let (saved, save) = match planned {
        Ok(Some(planned)) => planned,
        Ok(None) => return reconcile_desktop_tabs::execute((), desktop, renderer).await,
        Err(error) => {
            reconcile_desktop_tabs::execute((), desktop, renderer).await?;
            return Err(error);
        }
    };
    let project_name = project_name(desktop, &command);
    let shown = shown_order(desktop, &saved, &save);
    desktop.arrange_tabs(&shown);
    reconcile_desktop_tabs::execute((), desktop, renderer).await?;
    let saved_move = match &save {
        MoveSave::Tabs {
            project,
            order,
            observed,
        } => client.reorder_project_tabs(project, order, observed).await,
        MoveSave::Projects { order, observed } => {
            client
                .reorder_profile_projects(desktop.profile_id, order, observed)
                .await
        }
    };
    if let Err(error) = saved_move {
        desktop.replace_tabs(&saved);
        let error = error.context(format!("moving {project_name}'s tabs"));
        return match reconcile_desktop_tabs::execute((), desktop, renderer).await {
            Ok(()) => Err(error),
            Err(revert) => Err(error.context(format!("putting the tabs back: {revert:#}"))),
        };
    }
    match save {
        MoveSave::Tabs { order, .. } => {
            desktop.saved_tabs = Some(with_tab_order(&saved, &order)?);
        }
        // The profile's new order reaches the catalog the next move reads.
        MoveSave::Projects { .. } => match client.catalog(desktop.profile_id).await {
            Ok(catalog) => desktop.catalog = catalog,
            Err(error) => desktop.report_error(&error),
        },
    }
    Ok(())
}

/// The saved tabs `command` moves among, and what it saves; none when it leaves everything in
/// place.
fn gather(
    command: &MoveDesktopTabs,
    desktop: &Desktop,
) -> anyhow::Result<Option<(ProfileTerminalTabs, MoveSave)>> {
    anyhow::ensure!(
        desktop.connected,
        "desktop is reconnecting; retry after a fresh snapshot"
    );
    let saved = desktop
        .current_saved_tabs()
        .context("the saved tabs have not arrived yet")?
        .clone();
    Ok(plan(command, desktop, &saved)?.map(|save| (saved, save)))
}

/// What `command` saves; none when it leaves everything in place.
fn plan(
    command: &MoveDesktopTabs,
    desktop: &Desktop,
    saved: &ProfileTerminalTabs,
) -> anyhow::Result<Option<MoveSave>> {
    match command {
        MoveDesktopTabs::Tabs { project, sessions } => {
            let observed: Vec<HostSession> = saved
                .tabs_for_project(project)
                .map(|tab| tab.session().clone())
                .collect();
            let order = reorder_sessions_in_place(&observed, sessions)
                .context("the project's tabs changed meanwhile")?;
            Ok((order != observed).then(|| MoveSave::Tabs {
                project: project.clone(),
                order,
                observed,
            }))
        }
        MoveDesktopTabs::Project { project, beside } => {
            let observed: Vec<ProjectId> = desktop
                .catalog
                .profiles
                .iter()
                .find(|profile| profile.id() == desktop.profile_id)
                .context("the profile is gone")?
                .projects()
                .iter()
                .map(|member| member.id().clone())
                .collect();
            let order = move_project_beside(&observed, project, beside)
                .context("the profile's projects changed meanwhile")?;
            Ok((order != observed).then_some(MoveSave::Projects { order, observed }))
        }
    }
}

/// The desktop's tabs in the order the move shows: the moved project's tabs in their new places,
/// or every tab ordered by its project's new place, with tabs of unknown projects last.
fn shown_order(
    desktop: &Desktop,
    saved: &ProfileTerminalTabs,
    save: &MoveSave,
) -> Vec<HostSession> {
    let current: Vec<HostSession> = desktop
        .tabs
        .entries
        .iter()
        .map(|tab| tab.session.clone())
        .collect();
    match save {
        MoveSave::Tabs { order, .. } => {
            let shown: Vec<HostSession> = order
                .iter()
                .filter(|session| current.contains(session))
                .cloned()
                .collect();
            reorder_sessions_in_place(&current, &shown).unwrap_or(current)
        }
        MoveSave::Projects { order, .. } => {
            let rank = |session: &HostSession| {
                let project = saved
                    .project_id_for_session(session)
                    .cloned()
                    .or_else(|| desktop.tab_project(session).map(|project| project.id));
                project
                    .and_then(|project| order.iter().position(|id| *id == project))
                    .unwrap_or(order.len())
            };
            let mut shown = current;
            shown.sort_by_key(rank);
            shown
        }
    }
}

/// `saved` with its tabs of one project in `order`.
fn with_tab_order(
    saved: &ProfileTerminalTabs,
    order: &[HostSession],
) -> anyhow::Result<ProfileTerminalTabs> {
    let sessions: Vec<HostSession> = saved.sessions().cloned().collect();
    let reordered =
        reorder_sessions_in_place(&sessions, order).context("the moved tabs left the profile")?;
    let tabs = reordered
        .into_iter()
        .filter_map(|session| {
            let project = saved.project_id_for_session(&session)?.clone();
            Some(ProfileTerminalTab::new(project, session))
        })
        .collect();
    Ok(ProfileTerminalTabs::try_new(saved.profile_id(), tabs)?)
}

/// The moved project's name as the catalog lists it, or its ID.
fn project_name(desktop: &Desktop, command: &MoveDesktopTabs) -> String {
    let (MoveDesktopTabs::Tabs { project, .. } | MoveDesktopTabs::Project { project, .. }) =
        command;
    desktop
        .catalog
        .sessions
        .iter()
        .find(|entry| entry.project == *project)
        .map_or_else(
            || project.to_string(),
            |entry| entry.project_name.to_string(),
        )
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        HostSession, ProfileTerminalTab, ProfileTerminalTabs, ProjectBeside, ProjectId,
    };

    use crate::ghostty::{
        DesktopEvent, move_desktop_tabs,
        move_desktop_tabs::MoveDesktopTabs,
        test_support::{Fixture, fixture, id, profile, project, remote, session},
    };

    fn local(name: &str) -> HostSession {
        HostSession::local(session(name))
    }

    fn project_id(id: &str) -> ProjectId {
        ProjectId::try_new(id.to_owned()).unwrap()
    }

    /// Saves `sessions` as Work's tabs on the server and delivers them to the desktop.
    async fn saved(fixture: &mut Fixture, sessions: &[(&str, HostSession)]) -> anyhow::Result<()> {
        *fixture.client.saved_tabs.lock().unwrap() = sessions
            .iter()
            .map(|(_, session)| session.clone())
            .collect();
        let tabs = sessions
            .iter()
            .map(|(project, session)| ProfileTerminalTab::new(project_id(project), session.clone()))
            .collect();
        fixture
            .apply(DesktopEvent::Snapshot {
                generation: 1,
                tabs: ProfileTerminalTabs::try_new(id(1), tabs)?,
            })
            .await
    }

    async fn move_tabs(fixture: &mut Fixture, command: MoveDesktopTabs) -> anyhow::Result<()> {
        move_desktop_tabs::execute(
            command,
            &mut fixture.desktop,
            &fixture.client,
            &fixture.renderer,
        )
        .await
    }

    #[tokio::test]
    async fn a_tab_move_shows_and_saves_the_order_keeping_hidden_tabs_in_place()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        // The desktop lists no host `rig`, so it hides that tab.
        saved(
            &mut fixture,
            &[
                ("ALP", local("alpha")),
                ("ALP", remote("rig", "alpha-3")),
                ("ALP", local("alpha-1")),
                ("ALP", local("alpha-2")),
            ],
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-1", "1:alpha-2"]
        );

        move_tabs(
            &mut fixture,
            MoveDesktopTabs::Tabs {
                project: project_id("ALP"),
                sessions: vec![local("alpha-2"), local("alpha"), local("alpha-1")],
            },
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha-2", "1:alpha", "1:alpha-1"]
        );
        assert_eq!(
            *fixture.client.saved_tabs.lock().unwrap(),
            [
                local("alpha-2"),
                remote("rig", "alpha-3"),
                local("alpha"),
                local("alpha-1")
            ]
        );

        // A second move before the stream confirms the first observes the first.
        move_tabs(
            &mut fixture,
            MoveDesktopTabs::Tabs {
                project: project_id("ALP"),
                sessions: vec![local("alpha"), local("alpha-1"), local("alpha-2")],
            },
        )
        .await?;
        assert_eq!(
            fixture.renderer.keys(),
            ["1:alpha", "1:alpha-1", "1:alpha-2"]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_tab_move_another_client_beat_returns_to_the_servers_last_order() -> anyhow::Result<()>
    {
        let mut fixture = fixture().await?;
        saved(
            &mut fixture,
            &[("ALP", local("alpha")), ("ALP", local("alpha-1"))],
        )
        .await?;
        // Another client swapped them, and the stream has not said so yet.
        *fixture.client.saved_tabs.lock().unwrap() = vec![local("alpha-1"), local("alpha")];

        let error = move_tabs(
            &mut fixture,
            MoveDesktopTabs::Tabs {
                project: project_id("ALP"),
                sessions: vec![local("alpha-1"), local("alpha")],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "moving alpha's tabs: another client changed these tabs first"
        );
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:alpha-1"]);
        assert_eq!(fixture.desktop.state().tabs, ["alpha", "alpha-1"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_project_move_lands_beside_its_neighbor_and_keeps_tabless_projects_in_order()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture.client.projects.push(project("DEL", "delta"));
        fixture.client.profiles.lock().unwrap()[0] = profile(1, "Work", &["ALP", "DEL", "BET"]);
        saved(
            &mut fixture,
            &[("ALP", local("alpha")), ("BET", local("beta"))],
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:beta"]);

        move_tabs(
            &mut fixture,
            MoveDesktopTabs::Project {
                project: project_id("BET"),
                beside: ProjectBeside::Before(project_id("ALP")),
            },
        )
        .await?;
        assert_eq!(fixture.renderer.keys(), ["1:beta", "1:alpha"]);
        let members: Vec<String> = fixture.client.profiles.lock().unwrap()[0]
            .projects()
            .iter()
            .map(|member| member.id().to_string())
            .collect();
        assert_eq!(members, ["BET", "ALP", "DEL"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_project_move_another_client_beat_returns_to_the_servers_last_order()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture.client.profiles.lock().unwrap()[0] = profile(1, "Work", &["ALP", "BET"]);
        saved(
            &mut fixture,
            &[("ALP", local("alpha")), ("BET", local("beta"))],
        )
        .await?;
        fixture.client.profiles.lock().unwrap()[0] = profile(1, "Work", &["ALP"]);

        let error = move_tabs(
            &mut fixture,
            MoveDesktopTabs::Project {
                project: project_id("ALP"),
                beside: ProjectBeside::After(project_id("BET")),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "moving alpha's tabs: another client changed the profile's projects first"
        );
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:beta"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_move_that_does_not_apply_puts_the_windows_tabs_back() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        saved(
            &mut fixture,
            &[("ALP", local("alpha")), ("ALP", local("alpha-1"))],
        )
        .await?;
        // The window shows its drop before the desktop hears of it.
        fixture.renderer.tabs.lock().unwrap().swap(0, 1);

        let error = move_tabs(
            &mut fixture,
            MoveDesktopTabs::Tabs {
                project: project_id("ALP"),
                sessions: vec![local("alpha-1"), local("beta")],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "the project's tabs changed meanwhile");
        assert_eq!(fixture.renderer.keys(), ["1:alpha", "1:alpha-1"]);
        Ok(())
    }

    #[tokio::test]
    async fn a_move_that_changes_nothing_saves_nothing() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        saved(&mut fixture, &[("ALP", local("alpha"))]).await?;
        // A save would fail, since the server's tabs differ from those the desktop saw.
        fixture.client.saved_tabs.lock().unwrap().clear();
        move_tabs(
            &mut fixture,
            MoveDesktopTabs::Tabs {
                project: project_id("ALP"),
                sessions: vec![local("alpha")],
            },
        )
        .await?;
        assert!(
            move_tabs(
                &mut fixture,
                MoveDesktopTabs::Tabs {
                    project: project_id("ALP"),
                    sessions: vec![local("beta")],
                },
            )
            .await
            .is_err()
        );
        assert_eq!(fixture.renderer.keys(), ["1:alpha"]);
        Ok(())
    }
}
