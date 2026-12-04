//! What the quake decides about the sessions it keeps from what each machine runs: whether a saved
//! session still runs, which running sessions lie outside every project, and the session a new
//! project shell takes.

use anyhow::Context as _;
use mimux_models::{
    HostSession, Project, ProjectId, RemoteHost, RemoteHostListing, RemoteHostSessions,
    SessionName, terminal::is_companion, terminal_catalog::TerminalCatalog,
};

/// A saved session runs when its machine lists it: this machine's current sessions, or a
/// configured host whose latest listing does not show it ended.
#[must_use]
pub fn still_runs(
    session: &HostSession,
    local_sessions: &[SessionName],
    remote_hosts: &[RemoteHostSessions],
) -> bool {
    match session.host() {
        None => local_sessions.contains(session.name()),
        Some(host) => host_listing(remote_hosts, host)
            .is_some_and(|listing| !listing.lists_as_ended(session.name())),
    }
}

/// Whether `session` runs, as [`still_runs`] reads its machine, and belongs to no project
/// `catalog` knows, so the quake window rather than a profile's tab shows it.
#[must_use]
pub fn runs_outside_every_project(
    session: &HostSession,
    local_sessions: &[SessionName],
    catalog: &TerminalCatalog,
) -> bool {
    !catalog
        .sessions
        .iter()
        .any(|entry| &entry.session == session)
        && still_runs(session, local_sessions, &catalog.remote_hosts)
}

/// The latest listing of `host`, absent while the server configures no such host.
#[must_use]
pub fn host_listing<'a>(
    remote_hosts: &'a [RemoteHostSessions],
    host: &RemoteHost,
) -> Option<&'a RemoteHostListing> {
    remote_hosts
        .iter()
        .find(|state| &state.host == host)
        .map(|state| &state.listing)
}

/// Sessions that run on this machine or, by their latest listing, on a configured host, and that
/// belong to no project `catalog` knows and are no session's companion.
#[must_use]
pub fn sessions_outside_projects(
    local_sessions: &[SessionName],
    catalog: &TerminalCatalog,
) -> Vec<HostSession> {
    let outside = |session: &HostSession| {
        !is_companion(session.name())
            && !catalog
                .sessions
                .iter()
                .any(|entry| &entry.session == session)
    };
    let local = local_sessions
        .iter()
        .map(|name| HostSession::local(name.clone()));
    let remote = catalog.remote_hosts.iter().flat_map(|state| {
        let names = match &state.listing {
            RemoteHostListing::Running(names) => names.as_slice(),
            RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. } => &[],
        };
        names
            .iter()
            .map(|name| HostSession::remote(state.host.clone(), name.clone()))
    });
    local.chain(remote).filter(outside).collect()
}

/// The project `project_id` names among `projects`, unless it is gone or paused; `verb` names
/// what the user asked to do with its sessions.
pub fn active_project<'a>(
    projects: &'a [Project],
    project_id: &ProjectId,
    verb: &str,
) -> anyhow::Result<&'a Project> {
    let project = projects
        .iter()
        .find(|project| project.id() == project_id)
        .with_context(|| format!("project {project_id} no longer exists"))?;
    anyhow::ensure!(
        project.is_active(),
        "{} is paused; resume it to {verb} its sessions",
        project.display_name()
    );
    Ok(project)
}

/// The project's lowest numbered session, `<session>-N`, that `running` lacks and that no active
/// project takes as its own session name.
#[must_use]
pub fn next_project_shell(
    project: &Project,
    projects: &[Project],
    running: &[SessionName],
) -> Option<SessionName> {
    let canonical_names: Vec<SessionName> = projects
        .iter()
        .filter(|project| project.is_active())
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect();
    let base = project.mux_session_name();
    base.first_free_session_index(running.iter().chain(&canonical_names))
        .map(|index| base.session_name(index))
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, RemoteHostConnection,
    };

    use super::*;

    fn name(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn notebook() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    #[test]
    fn only_a_current_listing_proves_a_saved_session_ended() {
        let listing = |listing| RemoteHostSessions {
            connection: RemoteHostConnection::default(),
            host: notebook(),
            listing,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        };
        let remote = HostSession::remote(notebook(), name("quake"));
        for (hosts, runs) in [
            (
                vec![listing(RemoteHostListing::Running(vec![name("quake")]))],
                true,
            ),
            (vec![listing(RemoteHostListing::Running(Vec::new()))], false),
            (vec![listing(RemoteHostListing::Pending)], true),
            (
                vec![listing(RemoteHostListing::Unreachable {
                    cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                    reason: "refused".to_owned(),
                    last_known_sessions: Vec::new(),
                })],
                true,
            ),
            (Vec::new(), false),
        ] {
            assert_eq!(still_runs(&remote, &[], &hosts), runs, "{hosts:?}");
        }
        let local = HostSession::local(name("quake"));
        assert!(still_runs(&local, &[name("quake")], &[]));
        assert!(!still_runs(&local, &[name("quake-1")], &[]));
    }

    #[test]
    fn only_a_running_session_no_project_knows_runs_outside_every_project() {
        let entry = |session: &str| mimux_models::terminal_catalog::TerminalCatalogSession {
            project: ProjectId::try_new("ALP".to_owned()).unwrap(),
            project_name: ProjectName::try_new("alpha".to_owned()).unwrap(),
            session: HostSession::local(name(session)),
            appearance: mimux_models::ProjectAppearance::default(),
            live: true,
            in_profile: true,
            host_offer: false,
        };
        let catalog = TerminalCatalog {
            profiles: Vec::new(),
            sessions: vec![entry("alpha")],
            remote_hosts: Vec::new(),
        };
        let running = [name("alpha"), name("notes")];
        let outside = |session: &str| {
            runs_outside_every_project(&HostSession::local(name(session)), &running, &catalog)
        };
        assert!(outside("notes"));
        assert!(!outside("alpha"), "alpha is a project's session");
        assert!(!outside("gone"), "nothing runs gone");
    }

    #[test]
    fn a_project_shell_takes_the_lowest_numbered_name_no_session_or_active_project_holds() {
        let project = |id: &str, name: &str, status| {
            Project::new(
                ProjectId::try_new(id.to_owned()).unwrap(),
                ProjectName::try_new(name.to_owned()).unwrap(),
                ProjectMuxSessionName::try_new(name.to_owned()).unwrap(),
                ProjectPath::try_new(format!("/{name}").into()).unwrap(),
                None,
                status,
            )
        };
        let alpha = project("ALP", "alpha", ProjectStatus::Active);
        let projects = [
            alpha.clone(),
            project("ALT", "alpha-2", ProjectStatus::Active),
            project("PAU", "alpha-3", ProjectStatus::PAUSED),
        ];
        let next = |running: &[&str]| {
            let running: Vec<SessionName> = running.iter().map(|running| name(running)).collect();
            next_project_shell(&alpha, &projects, &running).map(|name| name.to_string())
        };
        assert_eq!(next(&[]).as_deref(), Some("alpha-1"), "always numbered");
        assert_eq!(
            next(&["alpha", "alpha-1"]).as_deref(),
            Some("alpha-3"),
            "alpha-2 is another project's own session; a paused project holds none"
        );
        assert_eq!(next(&["alpha-1", "alpha-3"]).as_deref(), Some("alpha-4"));
    }
}
