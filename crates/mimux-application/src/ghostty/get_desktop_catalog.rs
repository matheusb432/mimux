use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectColor, ProjectId, ProjectSessionIndex,
    SessionName, ghostty::RemoteTab,
};
use mimux_wire::ghostty::{Catalog, ProfileEntry, SessionEntry};

use super::{RemoteHostState, ports::DesktopClient};

/// Server-owned profiles and projects with this machine's running sessions.
pub struct DesktopCatalog {
    pub profiles: Vec<Profile>,
    pub projects: Vec<Project>,
    pub live: Vec<SessionName>,
}

pub struct DesktopSession {
    pub project: ProjectId,
    pub project_name: String,
    pub session: HostSession,
    pub color: ProjectColor,
    pub live: bool,
    pub in_profile: bool,
    /// The session the picker offers to start on its host, one per project and host.
    pub host_offer: bool,
}

impl DesktopCatalog {
    /// Lists each profile project's sessions, then those of active projects outside it. A
    /// project shows this machine's sessions, then each host's sessions and remote tabs, then
    /// the session it offers to start on each host.
    pub(super) fn sessions(
        &self,
        profile_id: ProfileId,
        hosts: &[RemoteHostState],
        remote_tabs: &[RemoteTab],
    ) -> Vec<DesktopSession> {
        let profile = self.profile(profile_id);
        let members = profile
            .into_iter()
            .flat_map(Profile::projects)
            .filter_map(|member| {
                self.projects
                    .iter()
                    .find(|project| project.id() == member.id())
                    .map(|project| (project, true))
            });
        let available = self
            .projects
            .iter()
            .filter(|project| {
                project.is_active()
                    && !profile.is_some_and(|profile| {
                        profile
                            .projects()
                            .iter()
                            .any(|member| member.id() == project.id())
                    })
            })
            .map(|project| (project, false));
        let canonical_names = self
            .projects
            .iter()
            .filter(|project| project.is_active())
            .map(|project| SessionName::from(project.mux_session_name().clone()))
            .collect::<Vec<_>>();
        members
            .chain(available)
            .flat_map(|(project, in_profile)| {
                self.project_rows(project, in_profile, &canonical_names, hosts, remote_tabs)
            })
            .collect()
    }

    fn project_rows(
        &self,
        project: &Project,
        in_profile: bool,
        canonical_names: &[SessionName],
        hosts: &[RemoteHostState],
        remote_tabs: &[RemoteTab],
    ) -> Vec<DesktopSession> {
        let row = |session: HostSession, live: bool, host_offer: bool| DesktopSession {
            project: project.id().clone(),
            project_name: project.display_name().to_string(),
            session,
            color: project.appearance().color(),
            live,
            in_profile,
            host_offer,
        };
        let mut rows = project_session_rows(project, canonical_names, &self.live)
            .into_iter()
            .map(|name| {
                let live = self.live.contains(&name);
                row(HostSession::local(name), live, false)
            })
            .collect::<Vec<_>>();
        let mut offers = Vec::with_capacity(hosts.len());
        for host in hosts {
            let names = remote_session_rows(project, canonical_names, host, remote_tabs);
            if let Some(offer) = remote_session_offer(project, canonical_names, &names) {
                offers.push(row(
                    HostSession::remote(host.host.clone(), offer),
                    false,
                    true,
                ));
            }
            for name in names {
                let live = host.sessions.contains(&name);
                rows.push(row(
                    HostSession::remote(host.host.clone(), name),
                    live,
                    false,
                ));
            }
        }
        rows.extend(offers);
        rows
    }

    pub(super) fn to_wire(
        &self,
        profile_id: ProfileId,
        hosts: &[RemoteHostState],
        remote_tabs: &[RemoteTab],
    ) -> Catalog {
        Catalog {
            profiles: self
                .profiles
                .iter()
                .map(|profile| ProfileEntry {
                    id: *profile.id().as_ref(),
                    name: profile.name().to_string(),
                    color: profile.appearance().color().rgb().to_string(),
                })
                .collect(),
            sessions: self
                .sessions(profile_id, hosts, remote_tabs)
                .into_iter()
                .map(|entry| SessionEntry {
                    project: entry.project.to_string(),
                    project_name: entry.project_name,
                    host: entry.session.host().map(ToString::to_string),
                    session: entry.session.name().to_string(),
                    color: entry.color.to_string(),
                    live: entry.live,
                    in_profile: entry.in_profile,
                    host_offer: entry.host_offer,
                })
                .collect(),
        }
    }

    fn profile(&self, profile_id: ProfileId) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| profile.id() == profile_id)
    }
}

#[cqrsy::query]
pub async fn execute(_query: (), client: &impl DesktopClient) -> anyhow::Result<DesktopCatalog> {
    let (profiles, projects, live) =
        tokio::try_join!(client.profiles(), client.projects(), client.sessions())?;
    Ok(DesktopCatalog {
        profiles,
        projects,
        live,
    })
}

/// Lists the canonical session followed, in index order, by the running indexed sessions and
/// the lowest free index, which the picker can start.
fn project_session_rows(
    project: &Project,
    canonical_names: &[SessionName],
    live: &[SessionName],
) -> Vec<SessionName> {
    let base = project.mux_session_name();
    let mut indexed = owned_sessions(project, canonical_names, live)
        .filter(|(index, _)| !index.is_canonical())
        .collect::<Vec<_>>();
    if let Some(free) = base.first_free_session_index(live.iter().chain(canonical_names)) {
        indexed.push((free, base.session_name(free)));
    }
    indexed.sort_by_key(|(index, _)| *index);
    std::iter::once(SessionName::from(base.clone()))
        .chain(indexed.into_iter().map(|(_, session)| session))
        .collect()
}

/// Lists, in index order, the project's sessions running on the host and its remote tabs there.
fn remote_session_rows(
    project: &Project,
    canonical_names: &[SessionName],
    host: &RemoteHostState,
    remote_tabs: &[RemoteTab],
) -> Vec<SessionName> {
    let base = project.mux_session_name();
    let mut rows = owned_sessions(project, canonical_names, &host.sessions)
        .map(|(index, session)| (Some(index), session))
        .collect::<Vec<_>>();
    for tab in remote_tabs {
        if tab.host == host.host
            && &tab.project == project.id()
            && !rows.iter().any(|(_, session)| session == &tab.session)
        {
            rows.push((base.session_index(&tab.session), tab.session.clone()));
        }
    }
    rows.sort_by_key(|(index, _)| (index.is_none(), *index));
    rows.into_iter().map(|(_, session)| session).collect()
}

/// Offers the canonical session when the host neither runs it nor has its tab, and otherwise
/// the lowest free index.
fn remote_session_offer(
    project: &Project,
    canonical_names: &[SessionName],
    shown: &[SessionName],
) -> Option<SessionName> {
    let base = project.mux_session_name();
    let canonical = SessionName::from(base.clone());
    if !shown.contains(&canonical) {
        return Some(canonical);
    }
    base.first_free_session_index(shown.iter().chain(canonical_names))
        .map(|free| base.session_name(free))
}

/// The sessions that follow the project's grammar, without another project's canonical name.
fn owned_sessions<'a>(
    project: &'a Project,
    canonical_names: &'a [SessionName],
    sessions: &'a [SessionName],
) -> impl Iterator<Item = (ProjectSessionIndex, SessionName)> + 'a {
    let base = project.mux_session_name();
    sessions.iter().filter_map(move |session| {
        let index = base.session_index(session)?;
        (index.is_canonical() || !canonical_names.contains(session))
            .then(|| (index, session.clone()))
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectId, RemoteHost, ghostty::RemoteTab};

    use super::DesktopSession;
    use crate::ghostty::{
        RemoteHostState, RemoteHostStatus, get_desktop_catalog,
        test_support::{Client, id, project, session},
    };

    fn rows(catalog: &get_desktop_catalog::DesktopCatalog) -> Vec<DesktopSession> {
        catalog.sessions(id(1), &[], &[])
    }

    fn labels(rows: &[DesktopSession]) -> Vec<String> {
        rows.iter().map(|entry| entry.session.to_string()).collect()
    }

    fn host(name: &str, sessions: &[&str], status: RemoteHostStatus) -> RemoteHostState {
        RemoteHostState {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            sessions: sessions.iter().map(|name| session(name)).collect(),
            status,
        }
    }

    #[tokio::test]
    async fn catalog_lists_members_before_active_projects_outside_the_profile() -> anyhow::Result<()>
    {
        let client = Client::new();
        client
            .live
            .lock()
            .unwrap()
            .extend([session("alpha-11"), session("alpha-2")]);
        let catalog = get_desktop_catalog::execute((), &client).await?;
        assert_eq!(catalog.profiles.len(), 2);
        let rows = rows(&catalog);
        assert_eq!(
            labels(&rows),
            ["alpha", "alpha-1", "alpha-2", "alpha-11", "beta", "beta-1"]
        );
        assert!(
            rows[..4]
                .iter()
                .all(|entry| entry.project.as_ref() == "ALP" && entry.in_profile)
        );
        assert!(
            rows[4..]
                .iter()
                .all(|entry| entry.project.as_ref() == "BET" && !entry.in_profile)
        );
        assert_eq!(
            rows.iter().map(|entry| entry.live).collect::<Vec<_>>(),
            [true, false, true, true, false, false]
        );
        Ok(())
    }

    #[tokio::test]
    async fn another_projects_canonical_name_is_neither_listed_nor_offered_as_an_index()
    -> anyhow::Result<()> {
        let mut client = Client::new();
        client.projects.push(project("ALO", "alpha-1"));
        client.live.lock().unwrap().push(session("alpha-1"));
        let catalog = get_desktop_catalog::execute((), &client).await?;
        let rows = rows(&catalog);
        assert_eq!(
            labels(&rows),
            ["alpha", "alpha-2", "beta", "beta-1", "alpha-1", "alpha-1-1"]
        );
        assert_eq!(rows[4].project.as_ref(), "ALO");
        Ok(())
    }

    #[tokio::test]
    async fn projects_list_each_hosts_sessions_and_remote_tabs_then_one_offer_per_host()
    -> anyhow::Result<()> {
        let mut client = Client::new();
        client.projects.push(project("ALO", "alpha-1"));
        let catalog = get_desktop_catalog::execute((), &client).await?;
        let hosts = [
            host(
                "notebook",
                &["alpha-3", "alpha", "alpha-1", "beta", "scratch"],
                RemoteHostStatus::Online,
            ),
            host("rig", &["alpha-2"], RemoteHostStatus::Pending),
        ];
        let saved = [RemoteTab {
            host: RemoteHost::try_new("rig".to_owned())?,
            project: ProjectId::try_new("ALP".to_owned())?,
            session: session("alpha-7"),
        }];
        let rows = catalog.sessions(id(1), &hosts, &saved);
        assert_eq!(
            labels(&rows),
            [
                "alpha",
                "alpha-2",
                "notebook: alpha",
                "notebook: alpha-3",
                "rig: alpha-2",
                "rig: alpha-7",
                "notebook: alpha-2",
                "rig: alpha",
                "beta",
                "beta-1",
                "notebook: beta",
                "notebook: beta-1",
                "rig: beta",
                "alpha-1",
                "alpha-1-1",
                "notebook: alpha-1",
                "notebook: alpha-1-1",
                "rig: alpha-1",
            ]
        );
        assert_eq!(
            rows[2..8]
                .iter()
                .map(|entry| (entry.live, entry.host_offer))
                .collect::<Vec<_>>(),
            [
                (true, false),
                (true, false),
                (true, false),
                (false, false),
                (false, true),
                (false, true)
            ]
        );
        assert_eq!(rows[16].project.as_ref(), "ALO");
        Ok(())
    }

    #[tokio::test]
    async fn every_host_offers_the_canonical_session_unless_it_runs_or_has_a_tab_there()
    -> anyhow::Result<()> {
        let catalog = get_desktop_catalog::execute((), &Client::new()).await?;
        let saved = [RemoteTab {
            host: RemoteHost::try_new("notebook".to_owned())?,
            project: ProjectId::try_new("ALP".to_owned())?,
            session: session("alpha-1"),
        }];
        let hosts = [
            host("notebook", &["alpha-2"], RemoteHostStatus::Online),
            host(
                "rig",
                &[],
                RemoteHostStatus::Offline {
                    reason: "cannot reach rig".to_owned(),
                },
            ),
        ];
        let rows = catalog.sessions(id(1), &hosts, &saved);
        let remote = rows
            .iter()
            .filter(|entry| entry.project.as_ref() == "ALP" && entry.session.host().is_some())
            .collect::<Vec<_>>();
        assert_eq!(
            remote
                .iter()
                .map(|entry| (entry.session.to_string(), entry.live, entry.host_offer))
                .collect::<Vec<_>>(),
            [
                ("notebook: alpha-1".to_owned(), false, false),
                ("notebook: alpha-2".to_owned(), true, false),
                ("notebook: alpha".to_owned(), false, true),
                ("rig: alpha".to_owned(), false, true),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn paused_projects_only_appear_when_they_are_members_and_keep_profile_order()
    -> anyhow::Result<()> {
        use mimux_models::{Project, ProjectStatus};

        use crate::ghostty::test_support::profile;

        let mut client = Client::new();
        let project = &client.projects[1];
        client.projects[1] = Project::new(
            project.id().clone(),
            project.display_name().clone(),
            project.mux_session_name().clone(),
            project.path().clone(),
            Some(project.appearance().color()),
            ProjectStatus::Paused,
        );
        let catalog = get_desktop_catalog::execute((), &client).await?;
        let listed = rows(&catalog);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|entry| entry.project.as_ref() == "ALP"));

        client.profiles[0] = profile(1, "Work", &["BET", "ALP"]);
        let catalog = get_desktop_catalog::execute((), &client).await?;
        let listed = rows(&catalog);
        assert_eq!(labels(&listed), ["beta", "beta-1", "alpha", "alpha-1"]);
        assert_eq!(listed[0].project.as_ref(), "BET");
        assert!(listed.iter().all(|entry| entry.in_profile));
        Ok(())
    }
}
