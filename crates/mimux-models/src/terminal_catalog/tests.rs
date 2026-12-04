use super::*;
use crate::{
    ProfileFileFilter, ProfileName, ProjectColor, ProjectMuxSessionName, ProjectPath,
    ProjectStatus, RemoteHost, RemoteHostListing, profiles::appearance::ProfileAppearance,
};

struct Sources {
    profiles: Vec<Profile>,
    projects: Vec<Project>,
    live: Vec<SessionName>,
}

impl Sources {
    fn new() -> Self {
        Self {
            profiles: vec![profile(1, "Work", &["ALP"]), profile(2, "Phone", &["BET"])],
            projects: vec![project("ALP", "alpha"), project("BET", "beta")],
            live: vec![session("alpha")],
        }
    }

    fn catalog(
        &self,
        hosts: &[RemoteHostSessions],
        saved: &[ProfileTerminalTab],
    ) -> TerminalCatalog {
        TerminalCatalog::from_sources(
            id(1),
            self.profiles.clone(),
            &self.projects,
            &self.live,
            hosts.to_vec(),
            saved,
        )
    }
}

fn labels(rows: &[TerminalCatalogSession]) -> Vec<String> {
    rows.iter().map(|entry| entry.session.to_string()).collect()
}

fn host(name: &str, sessions: &[&str], listing: RemoteHostListing) -> RemoteHostSessions {
    let sessions = sessions.iter().map(|name| session(name)).collect();
    RemoteHostSessions {
        connection: crate::RemoteHostConnection::default(),
        host: RemoteHost::try_new(name.to_owned()).unwrap(),
        listing: match listing {
            RemoteHostListing::Running(_) => RemoteHostListing::Running(sessions),
            RemoteHostListing::Unreachable { reason, .. } => RemoteHostListing::Unreachable {
                cause: crate::RemoteHostUnavailableCause::NotAnswering,
                reason,
                last_known_sessions: sessions,
            },
            RemoteHostListing::Pending => RemoteHostListing::Pending,
        },
        wake: crate::RemoteHostWake::default(),
        wakeable_hosts: Vec::new(),
    }
}

fn remote_tab(host: &str, name: &str) -> ProfileTerminalTab {
    ProfileTerminalTab::new(
        ProjectId::try_new("ALP".to_owned()).unwrap(),
        HostSession::remote(RemoteHost::try_new(host.to_owned()).unwrap(), session(name)),
    )
}

fn local_tab(name: &str) -> ProfileTerminalTab {
    ProfileTerminalTab::new(
        ProjectId::try_new("ALP".to_owned()).unwrap(),
        HostSession::local(session(name)),
    )
}

fn id(value: i64) -> ProfileId {
    ProfileId::try_new(value).unwrap()
}

fn session(name: &str) -> SessionName {
    SessionName::try_new(name.to_owned()).unwrap()
}

fn profile(value: i64, name: &str, projects: &[&str]) -> Profile {
    Profile::try_new(
        id(value),
        ProfileName::try_new(name.to_owned()).unwrap(),
        projects
            .iter()
            .map(|id| ProjectId::try_new((*id).to_owned()).unwrap()),
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
    )
    .unwrap()
}

fn project(id: &str, name: &str) -> Project {
    Project::new(
        ProjectId::try_new(id.to_owned()).unwrap(),
        ProjectName::try_new(name.to_owned()).unwrap(),
        ProjectMuxSessionName::try_new(name.to_owned()).unwrap(),
        ProjectPath::try_new(format!("/{name}").into()).unwrap(),
        Some(ProjectColor::default()),
        ProjectStatus::Active,
    )
}

#[test]
fn catalog_lists_members_before_active_projects_outside_the_profile() {
    let mut sources = Sources::new();
    sources
        .live
        .extend([session("alpha-11"), session("alpha-2")]);
    let catalog = sources.catalog(&[], &[]);
    assert_eq!(catalog.profiles.len(), 2);
    let rows = catalog.sessions;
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
}

#[test]
fn stopped_sessions_saved_as_tabs_are_listed_and_hold_their_indexes() {
    let mut sources = Sources::new();
    sources.live.push(session("alpha-2"));
    let saved = [local_tab("alpha-4"), local_tab("alpha-1")];
    let rows = sources.catalog(&[], &saved).sessions;
    assert_eq!(
        rows.iter()
            .filter(|entry| entry.project.as_ref() == "ALP")
            .map(|entry| (entry.session.to_string(), entry.live))
            .collect::<Vec<_>>(),
        [
            ("alpha".to_owned(), true),
            ("alpha-1".to_owned(), false),
            ("alpha-2".to_owned(), true),
            ("alpha-3".to_owned(), false),
            ("alpha-4".to_owned(), false),
        ]
    );
}

#[test]
fn a_sessions_tool_companions_stay_out_of_its_projects_sessions() {
    let mut sources = Sources::new();
    sources.live.extend([
        session("pwf-alpha"),
        session("alpha-2"),
        session("gtl-alpha-2"),
    ]);
    let rows = sources.catalog(&[], &[]).sessions;
    assert_eq!(
        labels(&rows),
        ["alpha", "alpha-1", "alpha-2", "beta", "beta-1"]
    );
}

#[test]
fn another_projects_canonical_name_is_neither_listed_nor_offered_as_an_index() {
    let mut sources = Sources::new();
    sources.projects.push(project("ALO", "alpha-1"));
    sources.live.push(session("alpha-1"));
    let catalog = sources.catalog(&[], &[]);
    let rows = catalog.sessions;
    assert_eq!(
        labels(&rows),
        ["alpha", "alpha-2", "beta", "beta-1", "alpha-1", "alpha-1-1"]
    );
    assert_eq!(rows[4].project.as_ref(), "ALO");
}

#[test]
fn projects_keep_last_known_sessions_and_saved_tabs_but_offer_only_running_hosts() {
    let mut sources = Sources::new();
    sources.projects.push(project("ALO", "alpha-1"));
    let hosts = [
        host(
            "notebook",
            &["alpha-3", "alpha", "alpha-1", "beta", "scratch"],
            RemoteHostListing::Running(Vec::new()),
        ),
        host(
            "rig",
            &["alpha-2"],
            RemoteHostListing::Unreachable {
                cause: crate::RemoteHostUnavailableCause::NotAnswering,
                reason: "offline".to_owned(),
                last_known_sessions: Vec::new(),
            },
        ),
    ];
    let saved = [remote_tab("rig", "alpha-7")];
    let rows = sources.catalog(&hosts, &saved).sessions;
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
            "beta",
            "beta-1",
            "notebook: beta",
            "notebook: beta-1",
            "alpha-1",
            "alpha-1-1",
            "notebook: alpha-1",
            "notebook: alpha-1-1",
        ]
    );
    assert_eq!(
        rows[2..7]
            .iter()
            .map(|entry| (entry.live, entry.host_offer))
            .collect::<Vec<_>>(),
        [
            (true, false),
            (true, false),
            (true, false),
            (false, false),
            (false, true)
        ]
    );
    assert_eq!(rows[13].project.as_ref(), "ALO");
}

#[test]
fn reachable_hosts_offer_the_canonical_session_unless_it_runs_or_has_a_tab_there() {
    let sources = Sources::new();
    let saved = [remote_tab("notebook", "alpha-1")];
    let hosts = [
        host(
            "notebook",
            &["alpha-2"],
            RemoteHostListing::Running(Vec::new()),
        ),
        host(
            "rig",
            &[],
            RemoteHostListing::Unreachable {
                cause: crate::RemoteHostUnavailableCause::NotAnswering,
                reason: "cannot reach rig".to_owned(),
                last_known_sessions: Vec::new(),
            },
        ),
    ];
    let rows = sources.catalog(&hosts, &saved).sessions;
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
        ]
    );
}

#[test]
fn pending_hosts_keep_saved_tabs_without_offering_new_sessions() {
    let sources = Sources::new();
    let hosts = [host("rig", &[], RemoteHostListing::Pending)];
    let saved = [remote_tab("rig", "alpha-7")];
    let catalog = sources.catalog(&hosts, &saved);
    let remote = catalog
        .sessions
        .iter()
        .filter(|entry| entry.session.host().is_some())
        .collect::<Vec<_>>();
    assert_eq!(remote.len(), 1);
    assert_eq!(remote[0].session.to_string(), "rig: alpha-7");
    assert!(!remote[0].live);
    assert!(!remote[0].host_offer);
}

#[test]
fn paused_projects_only_appear_when_they_are_members_and_keep_profile_order() {
    let mut sources = Sources::new();
    let project = &sources.projects[1];
    sources.projects[1] = Project::new(
        project.id().clone(),
        project.display_name().clone(),
        project.mux_session_name().clone(),
        project.path().clone(),
        Some(project.appearance().color()),
        ProjectStatus::PAUSED,
    );
    let catalog = sources.catalog(&[], &[]);
    let listed = catalog.sessions;
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|entry| entry.project.as_ref() == "ALP"));

    sources.profiles[0] = profile(1, "Work", &["BET", "ALP"]);
    let catalog = sources.catalog(&[], &[]);
    let listed = catalog.sessions;
    assert_eq!(labels(&listed), ["beta", "beta-1", "alpha", "alpha-1"]);
    assert_eq!(listed[0].project.as_ref(), "BET");
    assert!(listed.iter().all(|entry| entry.in_profile));
}
