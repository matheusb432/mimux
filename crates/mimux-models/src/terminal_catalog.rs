//! Renderer-independent terminal choices projected from server-owned state.

use crate::{
    HostSession, Profile, ProfileId, ProfileTerminalTab, Project, ProjectAppearance, ProjectId,
    ProjectName, ProjectSessionIndex, ProjectSessionSlot, RemoteHost, RemoteHostListing,
    RemoteHostSessions, SessionName,
};

pub mod search;

/// The terminal choices for one profile, with all profiles available for switching.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCatalog {
    pub profiles: Vec<Profile>,
    pub sessions: Vec<TerminalCatalogSession>,
    pub remote_hosts: Vec<RemoteHostSessions>,
}

/// One session a client can display, attach, or offer to start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCatalogSession {
    pub project: ProjectId,
    pub project_name: ProjectName,
    pub session: HostSession,
    pub appearance: ProjectAppearance,
    /// Present in the host's last successful listing, which may precede an outage.
    pub live: bool,
    pub in_profile: bool,
    pub host_offer: bool,
}

impl TerminalCatalog {
    /// Keeps profile project order, then active projects outside it. Each project shows its
    /// sessions and saved tabs on this machine, then on each remote host, then each remote host's
    /// creation offer.
    #[must_use]
    pub fn from_sources(
        profile_id: ProfileId,
        profiles: Vec<Profile>,
        projects: &[Project],
        live: &[SessionName],
        remote_hosts: Vec<RemoteHostSessions>,
        saved_tabs: &[ProfileTerminalTab],
    ) -> Self {
        let profile = profiles.iter().find(|profile| profile.id() == profile_id);
        let members = profile
            .into_iter()
            .flat_map(Profile::projects)
            .filter_map(|member| {
                projects
                    .iter()
                    .find(|project| project.id() == member.id())
                    .map(|project| (project, true))
            });
        let available = projects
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
        let canonical_names = projects
            .iter()
            .filter(|project| project.is_active())
            .map(|project| SessionName::from(project.mux_session_name().clone()))
            .collect::<Vec<_>>();
        let sessions = members
            .chain(available)
            .flat_map(|(project, in_profile)| {
                project_rows(
                    project,
                    in_profile,
                    &canonical_names,
                    live,
                    &remote_hosts,
                    saved_tabs,
                )
            })
            .collect();
        Self {
            profiles,
            sessions,
            remote_hosts,
        }
    }
}

fn project_rows(
    project: &Project,
    in_profile: bool,
    canonical_names: &[SessionName],
    live: &[SessionName],
    remote_hosts: &[RemoteHostSessions],
    saved_tabs: &[ProfileTerminalTab],
) -> Vec<TerminalCatalogSession> {
    let row = |session: HostSession, live: bool, host_offer: bool| TerminalCatalogSession {
        project: project.id().clone(),
        project_name: project.display_name().clone(),
        session,
        appearance: project.appearance().clone(),
        live,
        in_profile,
        host_offer,
    };
    let mut rows = project_session_rows(project, canonical_names, live, saved_tabs)
        .into_iter()
        .map(|name| {
            let live = live.contains(&name);
            row(HostSession::local(name), live, false)
        })
        .collect::<Vec<_>>();
    let mut offers = Vec::with_capacity(remote_hosts.len());
    for host in remote_hosts {
        let names = shown_sessions(
            project,
            canonical_names,
            Some(&host.host),
            host.listing.sessions_last_known(),
            saved_tabs,
        );
        if matches!(host.listing, RemoteHostListing::Running(_))
            && let Some(offer) = remote_session_offer(project, canonical_names, &names)
        {
            offers.push(row(
                HostSession::remote(host.host.clone(), offer),
                false,
                true,
            ));
        }
        for name in names {
            let live = host.listing.sessions_last_known().contains(&name);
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

/// Lists the canonical session followed, in index order, by the project's other sessions running
/// or saved as tabs on this machine and the lowest index neither uses, which the picker can start.
fn project_session_rows(
    project: &Project,
    canonical_names: &[SessionName],
    live: &[SessionName],
    saved_tabs: &[ProfileTerminalTab],
) -> Vec<SessionName> {
    let base = project.mux_session_name();
    let canonical = SessionName::from(base.clone());
    let mut rows = shown_sessions(project, canonical_names, None, live, saved_tabs);
    rows.retain(|session| *session != canonical);
    if let Some(free) = base.first_free_session_index(rows.iter().chain(canonical_names)) {
        let position = rows.partition_point(|session| {
            base.session_slot(session)
                .is_some_and(|slot| slot < ProjectSessionSlot::Indexed(free))
        });
        rows.insert(position, base.session_name(free));
    }
    rows.insert(0, canonical);
    rows
}

/// The project's sessions in `running` and its saved tabs on `host`, or on this machine without
/// one, in index order and then its tool tabs, followed by tabs outside the project's session
/// grammar.
fn shown_sessions(
    project: &Project,
    canonical_names: &[SessionName],
    host: Option<&RemoteHost>,
    running: &[SessionName],
    saved_tabs: &[ProfileTerminalTab],
) -> Vec<SessionName> {
    let base = project.mux_session_name();
    let mut rows = owned_sessions(project, canonical_names, running)
        .map(|(slot, session)| (Some(slot), session))
        .collect::<Vec<_>>();
    for tab in saved_tabs {
        if tab.session().host() == host
            && tab.project_id() == project.id()
            && !rows
                .iter()
                .any(|(_, session)| session == tab.session().name())
        {
            rows.push((
                base.session_slot(tab.session().name()),
                tab.session().name().clone(),
            ));
        }
    }
    rows.sort_by_key(|(slot, _)| (slot.is_none(), *slot));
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
) -> impl Iterator<Item = (ProjectSessionSlot, SessionName)> + 'a {
    let base = project.mux_session_name();
    sessions.iter().filter_map(move |session| {
        let slot = base.session_slot(session)?;
        let canonical = slot.index().is_some_and(ProjectSessionIndex::is_canonical);
        (canonical || !canonical_names.contains(session)).then(|| (slot, session.clone()))
    })
}

#[cfg(test)]
mod tests;
