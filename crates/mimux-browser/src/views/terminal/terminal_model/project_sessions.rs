//! Pure projection of managed-project configuration over available terminal targets.

use mimux_models::{
    HostSession, Project, RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName,
    find_project_session_owner,
};

/// Returns the project's sessions on this machine, then on each host: on this machine, the
/// canonical session followed by the represented indexed sessions that no other project's
/// canonical name claims, in index order; on another host, only its represented sessions.
pub(in crate::views::terminal) fn project_session_names(
    project: &Project,
    projects: &[Project],
    represented: &[HostSession],
) -> Vec<HostSession> {
    let mut hosts = Vec::new();
    for session in represented {
        if let Some(host) = session.host()
            && !hosts.contains(&host)
            && owned_index(project, projects, session.name()).is_some()
        {
            hosts.push(host);
        }
    }
    let canonical = HostSession::local(SessionName::from(project.mux_session_name().clone()));
    std::iter::once(canonical)
        .chain(indexed_session_names(
            project,
            projects,
            represented,
            None,
            false,
        ))
        .chain(hosts.into_iter().flat_map(|host| {
            indexed_session_names(project, projects, represented, Some(host), true)
        }))
        .collect()
}

/// The represented sessions the project owns on `host`, in index order, with or without its
/// canonical session.
fn indexed_session_names(
    project: &Project,
    projects: &[Project],
    represented: &[HostSession],
    host: Option<&RemoteHost>,
    includes_canonical: bool,
) -> Vec<HostSession> {
    let mut indexed = represented
        .iter()
        .filter(|candidate| candidate.host() == host)
        .filter_map(|candidate| {
            owned_index(project, projects, candidate.name())
                .filter(|index| includes_canonical || !index.is_canonical())
                .map(|index| (index, candidate.clone()))
        })
        .collect::<Vec<_>>();
    indexed.sort_by_key(|(index, _)| *index);
    indexed.dedup_by_key(|(index, _)| *index);
    indexed.into_iter().map(|(_, session)| session).collect()
}

fn owned_index(
    project: &Project,
    projects: &[Project],
    name: &SessionName,
) -> Option<mimux_models::ProjectSessionIndex> {
    find_project_session_owner(projects, name, Project::mux_session_name)
        .filter(|(owner, _)| owner.id() == project.id())
        .map(|(_, index)| index)
}

/// Returns the project's lowest free indexed session on `host`, or on this machine, beside the
/// sessions shown there.
pub(in crate::views::terminal) fn next_project_session_name(
    project: &Project,
    projects: &[Project],
    shown: &[HostSession],
    host: Option<&RemoteHost>,
) -> Option<HostSession> {
    let canonical_names = projects
        .iter()
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect::<Vec<_>>();
    let base = project.mux_session_name();
    let shown_on_host = shown
        .iter()
        .filter(|session| session.host() == host)
        .map(HostSession::name);
    let name = base
        .first_free_session_index(shown_on_host.chain(&canonical_names))
        .map(|index| base.session_name(index))?;
    Some(match host {
        Some(host) => HostSession::remote(host.clone(), name),
        None => HostSession::local(name),
    })
}

/// Starting a project session on another host.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct RemoteSessionOffer {
    pub host: RemoteHost,
    pub availability: RemoteSessionOfferAvailability,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) enum RemoteSessionOfferAvailability {
    /// The host's latest listing succeeded, so it can start this session.
    Ready(HostSession),
    /// No listing of the host has finished yet.
    Pending,
    Unreachable {
        reason: String,
    },
}

/// Offers each configured host in configuration order: the project's canonical session there
/// unless a shown session already has it, else its lowest free indexed session there.
pub(in crate::views::terminal) fn remote_session_offers(
    project: &Project,
    projects: &[Project],
    shown: &[HostSession],
    remote_hosts: &[RemoteHostSessions],
) -> Vec<RemoteSessionOffer> {
    remote_hosts
        .iter()
        .filter_map(|state| {
            let availability = match &state.listing {
                RemoteHostListing::Pending => RemoteSessionOfferAvailability::Pending,
                RemoteHostListing::Unreachable { reason, .. } => {
                    RemoteSessionOfferAvailability::Unreachable {
                        reason: reason.clone(),
                    }
                }
                RemoteHostListing::Running(_) => {
                    let canonical = HostSession::remote(
                        state.host.clone(),
                        SessionName::from(project.mux_session_name().clone()),
                    );
                    let session = if shown.contains(&canonical) {
                        next_project_session_name(project, projects, shown, Some(&state.host))?
                    } else {
                        canonical
                    };
                    RemoteSessionOfferAvailability::Ready(session)
                }
            };
            Some(RemoteSessionOffer {
                host: state.host.clone(),
                availability,
            })
        })
        .collect()
}

/// Resolves the managed project that owns a selectable session in the current projection.
pub(crate) fn project_for_session<'a>(
    projects: &'a [Project],
    available: &[HostSession],
    session: &HostSession,
) -> Option<&'a Project> {
    find_project_session_owner(projects, session.name(), Project::mux_session_name)
        .filter(|(_, index)| index.is_canonical() || available.contains(session))
        .map(|(project, _)| project)
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    };

    use super::*;

    fn project(id: &str, canonical: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        )
    }

    fn session_name(value: &str) -> HostSession {
        HostSession::local(SessionName::try_new(value.to_owned()).unwrap())
    }

    fn remote(host: &str, value: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            SessionName::try_new(value.to_owned()).unwrap(),
        )
    }

    #[test]
    fn another_projects_canonical_session_owns_a_colliding_index() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let available = [
            session_name("mux-12"),
            session_name("mux"),
            session_name("mux-1"),
            session_name("mux-2"),
        ];

        assert_eq!(
            project_session_names(&projects[0], &projects, &available),
            [
                session_name("mux"),
                session_name("mux-2"),
                session_name("mux-12")
            ]
        );
        assert_eq!(
            project_for_session(&projects, &available, &session_name("mux-1"))
                .unwrap()
                .id()
                .as_ref(),
            "MXO"
        );
    }

    #[test]
    fn next_session_fills_the_lowest_index_no_session_or_project_uses() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let shown = [session_name("mux"), session_name("mux-2")];

        assert_eq!(
            next_project_session_name(&projects[0], &projects, &shown, None),
            Some(session_name("mux-3"))
        );
        assert_eq!(
            next_project_session_name(&projects[1], &projects, &[session_name("mux-1")], None),
            Some(session_name("mux-1-1"))
        );
        let notebook = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert_eq!(
            next_project_session_name(&projects[0], &projects, &shown, Some(&notebook)),
            Some(remote("notebook", "mux-2"))
        );
    }

    #[test]
    fn other_hosts_show_only_their_represented_sessions_after_this_machines() {
        let projects = [project("MUX", "mux"), project("OTH", "other")];
        let represented = [
            remote("rig", "mux-4"),
            remote("rig", "other-1"),
            remote("notebook", "mux"),
            remote("notebook", "mux-2"),
            remote("build", "other"),
            session_name("mux-1"),
        ];
        assert_eq!(
            project_session_names(&projects[0], &projects, &represented)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [
                "mux",
                "mux-1",
                "rig: mux-4",
                "notebook: mux",
                "notebook: mux-2"
            ]
        );
    }

    #[test]
    fn hosts_offer_the_canonical_session_until_one_is_shown_then_the_lowest_free_index() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let host = |name: &str, listing| RemoteHostSessions {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            listing,
        };
        let hosts = [
            host("notebook", RemoteHostListing::Running(Vec::new())),
            host("rig", RemoteHostListing::Running(Vec::new())),
            host("build", RemoteHostListing::Pending),
            host(
                "lab",
                RemoteHostListing::Unreachable {
                    reason: "cannot reach lab".to_owned(),
                    last_known_sessions: Vec::new(),
                },
            ),
        ];
        let shown = [
            session_name("mux"),
            remote("rig", "mux"),
            remote("rig", "mux-2"),
        ];
        assert_eq!(
            remote_session_offers(&projects[0], &projects, &shown, &hosts)
                .into_iter()
                .map(|offer| offer.availability)
                .collect::<Vec<_>>(),
            [
                RemoteSessionOfferAvailability::Ready(remote("notebook", "mux")),
                RemoteSessionOfferAvailability::Ready(remote("rig", "mux-3")),
                RemoteSessionOfferAvailability::Pending,
                RemoteSessionOfferAvailability::Unreachable {
                    reason: "cannot reach lab".to_owned()
                },
            ]
        );
    }

    #[test]
    fn only_indexed_sessions_require_availability_when_resolving_a_project() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        for (name, available, expected) in [
            ("mux", false, Some("MUX")),
            ("mux-1", false, Some("MXO")),
            ("mux-1", true, Some("MXO")),
            ("mux-2", false, None),
            ("mux-2", true, Some("MUX")),
            ("mux-1-1", true, Some("MXO")),
            ("mux-37", true, Some("MUX")),
            ("mux-03", true, None),
            ("unmanaged", true, None),
        ] {
            let name = session_name(name);
            let available = if available {
                vec![name.clone()]
            } else {
                Vec::new()
            };
            assert_eq!(
                project_for_session(&projects, &available, &name)
                    .map(|project| project.id().as_ref()),
                expected,
                "session {name}",
            );
        }
    }
}
