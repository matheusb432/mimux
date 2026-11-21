//! Pure projection of managed-project configuration over available terminal targets.

use mimux_models::{
    GatewayMachine, HostSession, Project, ProjectSessionIndex, ProjectSessionSlot, RemoteHost,
    RemoteHostListing, RemoteHostSessions, SessionName, find_project_session_owner,
};

/// Returns the project's sessions with a saved tab in `saved_tabs` order, then the rest on the box
/// the app calls, `gateway`, then on each other machine: on `gateway`, the canonical session
/// followed by the represented indexed sessions and tool tabs that no other project's canonical
/// name claims, in index order with the tool tabs last; on another machine, only its represented
/// sessions.
pub(in crate::views::terminal) fn project_session_names(
    project: &Project,
    projects: &[Project],
    represented: &[HostSession],
    saved_tabs: &[HostSession],
    gateway: &GatewayMachine,
) -> Vec<HostSession> {
    let mut sessions = project_session_names_by_index(project, projects, represented, gateway);
    sessions.sort_by_key(|session| {
        saved_tabs
            .iter()
            .position(|saved| saved == session)
            .unwrap_or(usize::MAX)
    });
    sessions
}

fn project_session_names_by_index(
    project: &Project,
    projects: &[Project],
    represented: &[HostSession],
    gateway: &GatewayMachine,
) -> Vec<HostSession> {
    let mut hosts = Vec::new();
    for session in represented {
        if let Some(host) = session.host()
            && !gateway.runs(Some(host))
            && !hosts.contains(&host)
            && owned_slot(project, projects, session.name()).is_some()
        {
            hosts.push(host);
        }
    }
    let canonical = gateway.session(SessionName::from(project.mux_session_name().clone()));
    std::iter::once(canonical)
        .chain(indexed_session_names(
            project,
            projects,
            represented,
            |host| gateway.runs(host),
            false,
        ))
        .chain(hosts.into_iter().flat_map(|host| {
            indexed_session_names(
                project,
                projects,
                represented,
                |candidate| candidate == Some(host),
                true,
            )
        }))
        .collect()
}

/// The represented sessions the project owns on the machine `on_machine` accepts, in slot order,
/// with or without its canonical session.
fn indexed_session_names(
    project: &Project,
    projects: &[Project],
    represented: &[HostSession],
    on_machine: impl Fn(Option<&RemoteHost>) -> bool,
    includes_canonical: bool,
) -> Vec<HostSession> {
    let mut indexed = represented
        .iter()
        .filter(|candidate| on_machine(candidate.host()))
        .filter_map(|candidate| {
            owned_slot(project, projects, candidate.name())
                .filter(|slot| {
                    includes_canonical
                        || *slot != ProjectSessionSlot::Indexed(ProjectSessionIndex::CANONICAL)
                })
                .map(|slot| (slot, candidate.clone()))
        })
        .collect::<Vec<_>>();
    indexed.sort_by_key(|(slot, _)| *slot);
    indexed.dedup_by_key(|(slot, _)| *slot);
    indexed.into_iter().map(|(_, session)| session).collect()
}

fn owned_slot(
    project: &Project,
    projects: &[Project],
    name: &SessionName,
) -> Option<ProjectSessionSlot> {
    find_project_session_owner(projects, name, Project::mux_session_name)
        .filter(|(owner, _)| owner.id() == project.id())
        .map(|(_, slot)| slot)
}

/// Returns the project's lowest free indexed session on `host`, or on the box the app calls when
/// `host` is none, beside the sessions shown there.
fn next_project_session_name(
    project: &Project,
    projects: &[Project],
    shown: &[HostSession],
    host: Option<&RemoteHost>,
    gateway: &GatewayMachine,
) -> Option<HostSession> {
    let canonical_names = projects
        .iter()
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect::<Vec<_>>();
    let base = project.mux_session_name();
    let shown_on_host = shown
        .iter()
        .filter(|session| match host {
            Some(host) => session.host() == Some(host),
            None => gateway.runs(session.host()),
        })
        .map(HostSession::name);
    let name = base
        .first_free_session_index(shown_on_host.chain(&canonical_names))
        .map(|index| base.session_name(index))?;
    Some(match host {
        Some(host) => HostSession::remote(host.clone(), name),
        None => gateway.session(name),
    })
}

/// Lists the drawer's session tabs: `shown`, in the order [`project_session_names`] gives, with
/// the session the box the app calls can start next placed by index among its sessions that have
/// no saved tab. Other machines start sessions through [`remote_session_offers`].
pub(in crate::views::terminal) fn project_drawer_sessions(
    project: &Project,
    projects: &[Project],
    shown: &[HostSession],
    saved_tabs: &[HostSession],
    gateway: &GatewayMachine,
) -> Vec<(ProjectSessionSlot, HostSession)> {
    let session_slot = |session: &HostSession| {
        project
            .mux_session_name()
            .session_slot(session.name())
            .map(|slot| (slot, session.clone()))
    };
    let mut sessions = shown.iter().filter_map(session_slot).collect::<Vec<_>>();
    if let Some(next) = next_project_session_name(project, projects, shown, None, gateway)
        .and_then(|next| session_slot(&next))
    {
        let unsaved_start = sessions
            .iter()
            .position(|(_, session)| !saved_tabs.contains(session))
            .unwrap_or(sessions.len());
        let next_position = sessions[unsaved_start..]
            .iter()
            .position(|(index, session)| !gateway.runs(session.host()) || *index > next.0)
            .map_or(sessions.len(), |offset| unsaved_start + offset);
        sessions.insert(next_position, next);
    }
    sessions
}

/// Starting a project session on another host.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct RemoteSessionOffer {
    pub host: RemoteHost,
    pub session: HostSession,
}

/// Offers each available host in configuration order: the project's canonical session there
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
            if !matches!(state.listing, RemoteHostListing::Running(_)) {
                return None;
            }
            let canonical = HostSession::remote(
                state.host.clone(),
                SessionName::from(project.mux_session_name().clone()),
            );
            let session = if shown.contains(&canonical) {
                next_project_session_name(
                    project,
                    projects,
                    shown,
                    Some(&state.host),
                    &GatewayMachine::default(),
                )?
            } else {
                canonical
            };
            Some(RemoteSessionOffer {
                host: state.host.clone(),
                session,
            })
        })
        .collect()
}

/// Resolves the managed project whose session grammar owns a session, whether or not it runs.
pub(crate) fn project_for_session<'a>(
    projects: &'a [Project],
    session: &HostSession,
) -> Option<&'a Project> {
    find_project_session_owner(projects, session.name(), Project::mux_session_name)
        .map(|(project, _)| project)
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
        terminal_activity::TerminalTool,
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

    fn gateway(name: &str) -> GatewayMachine {
        GatewayMachine::new(Some(
            mimux_models::MachineName::try_new(name.to_owned()).unwrap(),
        ))
    }

    #[test]
    fn the_box_the_app_calls_holds_the_canonical_session_and_the_one_it_left_is_another_host() {
        let projects = [project("mux", "mux")];
        let represented = [remote("tower", "mux"), remote("gus", "mux-2")];
        assert_eq!(
            project_session_names(
                &projects[0],
                &projects,
                &represented,
                &[],
                &gateway("tower")
            ),
            [remote("tower", "mux"), remote("gus", "mux-2")]
        );
        assert_eq!(
            project_session_names(&projects[0], &projects, &represented, &[], &gateway("gus")),
            [
                remote("gus", "mux"),
                remote("gus", "mux-2"),
                remote("tower", "mux")
            ],
            "after a move the canonical session is gus's, and tower's keeps its name"
        );
        let shown =
            project_session_names(&projects[0], &projects, &represented, &[], &gateway("gus"));
        assert_eq!(
            project_drawer_sessions(&projects[0], &projects, &shown, &[], &gateway("gus"))
                .into_iter()
                .map(|(_, session)| session)
                .collect::<Vec<_>>(),
            [
                remote("gus", "mux"),
                remote("gus", "mux-1"),
                remote("gus", "mux-2"),
                remote("tower", "mux")
            ],
            "the next session starts on the box the app calls"
        );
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
            project_session_names(
                &projects[0],
                &projects,
                &available,
                &[],
                &GatewayMachine::default()
            ),
            [
                session_name("mux"),
                session_name("mux-2"),
                session_name("mux-12")
            ]
        );
        assert_eq!(
            project_for_session(&projects, &session_name("mux-1"))
                .unwrap()
                .id()
                .as_ref(),
            "MXO"
        );
    }

    #[test]
    fn saved_tabs_lead_in_their_saved_order_and_the_rest_keep_index_order() {
        let projects = [project("MUX", "mux"), project("OTH", "other")];
        let represented = [
            session_name("mux-2"),
            session_name("mux-1"),
            remote("rig", "mux-4"),
            session_name("mux-3"),
            remote("rig", "mux-1"),
            session_name("other-1"),
        ];
        let saved_tabs = [
            session_name("other-1"),
            session_name("mux-3"),
            remote("rig", "mux-1"),
            session_name("mux"),
        ];

        assert_eq!(
            project_session_names(
                &projects[0],
                &projects,
                &represented,
                &saved_tabs,
                &GatewayMachine::default()
            )
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
            ["mux-3", "rig: mux-1", "mux", "mux-1", "mux-2", "rig: mux-4"]
        );
    }

    #[test]
    fn drawer_keeps_the_shown_order_and_places_the_next_session_among_unsaved_local_ones() {
        let projects = [project("MUX", "mux")];
        let drawer = |represented: &[HostSession], saved_tabs: &[HostSession]| {
            let shown = project_session_names(
                &projects[0],
                &projects,
                represented,
                saved_tabs,
                &GatewayMachine::default(),
            );
            project_drawer_sessions(
                &projects[0],
                &projects,
                &shown,
                saved_tabs,
                &GatewayMachine::default(),
            )
            .into_iter()
            .map(|(slot, session)| (slot.index().unwrap().get(), session.to_string()))
            .collect::<Vec<_>>()
        };
        let owned = |values: &[(u32, &str)]| {
            values
                .iter()
                .map(|(index, session)| (*index, (*session).to_owned()))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            drawer(
                &[
                    session_name("mux-3"),
                    session_name("mux-1"),
                    remote("rig", "mux")
                ],
                &[session_name("mux-3"), session_name("mux")],
            ),
            owned(&[
                (3, "mux-3"),
                (0, "mux"),
                (1, "mux-1"),
                (2, "mux-2"),
                (0, "rig: mux"),
            ])
        );
        assert_eq!(
            drawer(
                &[session_name("mux-2"), session_name("mux-3")],
                &[session_name("mux-2")],
            ),
            owned(&[(2, "mux-2"), (0, "mux"), (1, "mux-1"), (3, "mux-3")])
        );
        assert_eq!(
            drawer(
                &[remote("rig", "mux"), session_name("mux-1")],
                &[
                    session_name("mux-1"),
                    remote("rig", "mux"),
                    session_name("mux")
                ],
            ),
            owned(&[(1, "mux-1"), (0, "rig: mux"), (0, "mux"), (2, "mux-2")])
        );
    }

    #[test]
    fn tool_tabs_follow_the_numbered_sessions_on_each_machine() {
        let projects = [project("MUX", "mux"), project("MXG", "mux-gtl")];
        let represented = [
            session_name("mux-pwf"),
            remote("rig", "mux-pwf"),
            session_name("mux-1"),
            session_name("mux-gtl"),
            session_name("mux-gtl-1"),
        ];
        let shown = project_session_names(
            &projects[0],
            &projects,
            &represented,
            &[],
            &GatewayMachine::default(),
        );
        assert_eq!(
            shown.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["mux", "mux-1", "mux-pwf", "rig: mux-pwf"],
            "another project named after a tool tab keeps that name"
        );
        let drawer = project_drawer_sessions(
            &projects[0],
            &projects,
            &shown,
            &[],
            &GatewayMachine::default(),
        );
        assert_eq!(
            drawer
                .iter()
                .map(|(slot, session)| (*slot, session.to_string()))
                .collect::<Vec<_>>(),
            [
                (
                    ProjectSessionSlot::Indexed(ProjectSessionIndex::CANONICAL),
                    "mux".to_owned()
                ),
                (
                    ProjectSessionSlot::Indexed(ProjectSessionIndex::new(1)),
                    "mux-1".to_owned()
                ),
                (
                    ProjectSessionSlot::Indexed(ProjectSessionIndex::new(2)),
                    "mux-2".to_owned()
                ),
                (
                    ProjectSessionSlot::Tool(TerminalTool::Pwf),
                    "mux-pwf".to_owned()
                ),
                (
                    ProjectSessionSlot::Tool(TerminalTool::Pwf),
                    "rig: mux-pwf".to_owned()
                ),
            ],
            "the next numbered session comes before the tool tabs"
        );
    }

    #[test]
    fn next_session_fills_the_lowest_index_no_session_or_project_uses() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let shown = [session_name("mux"), session_name("mux-2")];

        assert_eq!(
            next_project_session_name(
                &projects[0],
                &projects,
                &shown,
                None,
                &GatewayMachine::default()
            ),
            Some(session_name("mux-3"))
        );
        assert_eq!(
            next_project_session_name(
                &projects[1],
                &projects,
                &[session_name("mux-1")],
                None,
                &GatewayMachine::default()
            ),
            Some(session_name("mux-1-1"))
        );
        let notebook = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert_eq!(
            next_project_session_name(
                &projects[0],
                &projects,
                &shown,
                Some(&notebook),
                &GatewayMachine::default()
            ),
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
            project_session_names(
                &projects[0],
                &projects,
                &represented,
                &[],
                &GatewayMachine::default()
            )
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
            connection: mimux_models::RemoteHostConnection::default(),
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
                .map(|offer| offer.session)
                .collect::<Vec<_>>(),
            [remote("notebook", "mux"), remote("rig", "mux-3"),]
        );
    }

    #[test]
    fn sessions_resolve_to_the_project_whose_grammar_owns_them() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        for (name, expected) in [
            ("mux", Some("MUX")),
            ("mux-1", Some("MXO")),
            ("mux-2", Some("MUX")),
            ("mux-1-1", Some("MXO")),
            ("mux-37", Some("MUX")),
            ("mux-03", None),
            ("unmanaged", None),
        ] {
            let name = session_name(name);
            assert_eq!(
                project_for_session(&projects, &name).map(|project| project.id().as_ref()),
                expected,
                "session {name}",
            );
        }
    }
}
