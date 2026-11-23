//! Terminal sessions on this machine and its configured hosts, with what runs in each.

use std::{fmt::Write as _, time::Duration};

use mimux_client::{MimuxClient, request};
use mimux_models::{
    HostSession, ProfileTerminalTabs, ProjectId, ProjectName, RemoteHost, RemoteHostListing,
    RemoteHostSessions, SessionName,
    agents::{AgentHarness, AgentStatus, AgentsSnapshot, RemoteHostAgentsObservation},
    terminal_catalog::{
        TerminalCatalog,
        search::{self, SearchableSession},
    },
};
use mimux_wire::pb;
use schemars::JsonSchema;
use serde::Deserialize;
use tonic::Code;

use crate::{
    ToolError,
    caller::Caller,
    connection::{Connection, Server},
    panes::{self, PaneListing, SessionPanes},
    vocabulary,
};

const LIMIT_DEFAULT: usize = 50;
/// Bounds the wait for an online host's panes, which its own Mimux lists over SSH; a host that
/// takes longer lists its sessions without them.
const HOST_PANES_WAIT_MAX: Duration = Duration::from_secs(5);
const LIMIT_MAX: usize = 200;
/// The `host` value that names this machine.
const LOCAL_HOST: &str = "local";

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Matches session, project, and host names, closest first.
    query: Option<String>,
    /// Only this project's sessions, by ID.
    project: Option<String>,
    /// Only this configured host's sessions, or `local` for this box's.
    host: Option<String>,
    /// At most this many sessions, up to 200; defaults to 50.
    limit: Option<usize>,
}

/// Which sessions to list, decoded from the parameters.
struct Filter {
    query: Option<String>,
    project: Option<ProjectId>,
    host: Option<HostFilter>,
    limit: usize,
}

enum HostFilter {
    Local,
    Remote(RemoteHost),
}

impl TryFrom<Parameters> for Filter {
    type Error = ToolError;

    fn try_from(parameters: Parameters) -> Result<Self, Self::Error> {
        let project = parameters
            .project
            .map(|id| {
                ProjectId::try_new(id.clone())
                    .map_err(|_| ToolError::InvalidInput(format!("{id:?} is not a project ID")))
            })
            .transpose()?;
        let host = match parameters.host.as_deref() {
            None => None,
            Some(LOCAL_HOST) => Some(HostFilter::Local),
            Some(host) => Some(HostFilter::Remote(vocabulary::parse_host(host)?)),
        };
        let limit = match parameters.limit {
            None => LIMIT_DEFAULT,
            Some(limit @ 1..=LIMIT_MAX) => limit,
            Some(_) => {
                return Err(ToolError::InvalidInput(format!(
                    "limit is 1 to {LIMIT_MAX}"
                )));
            }
        };
        Ok(Self {
            query: parameters.query.filter(|query| !query.trim().is_empty()),
            project,
            host,
            limit,
        })
    }
}

impl Filter {
    const fn narrows(&self) -> bool {
        self.query.is_some() || self.project.is_some() || self.host.is_some()
    }

    fn keeps(&self, row: &SessionRow) -> bool {
        let project = self.project.as_ref().is_none_or(|id| {
            row.project
                .as_ref()
                .is_some_and(|(project, _)| project == id)
        });
        let host = match &self.host {
            None => true,
            Some(HostFilter::Local) => row.session.host().is_none(),
            Some(HostFilter::Remote(host)) => row.session.host() == Some(host),
        };
        project && host
    }
}

/// What the server reports, gathered before any row is built.
struct Sources {
    profile_name: Option<String>,
    catalog: Option<TerminalCatalog>,
    live: Vec<SessionName>,
    hosts: Vec<RemoteHostSessions>,
    tabs: Option<ProfileTerminalTabs>,
    agents: AgentsSnapshot,
    /// Empty on the direct-shell lifecycle, or when listing them failed.
    local_panes: PaneListing,
    /// Why this machine's panes could not be listed, other than a lifecycle without them.
    local_panes_failure: Option<String>,
    /// The online hosts that listed their panes in time.
    host_panes: Vec<(RemoteHost, Vec<SessionPanes>)>,
}

/// One session and what this machine knows runs in it.
struct SessionRow<'a> {
    session: HostSession,
    project: Option<(ProjectId, ProjectName)>,
    liveness: Liveness,
    /// Saved as a tab in the active profile.
    tab: bool,
    agents: Vec<(AgentHarness, &'static str)>,
    panes: Option<&'a SessionPanes>,
    caller: bool,
}

/// Whether a session runs, as far as this machine knows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Liveness {
    Live,
    Stopped,
    /// In the last listing of a host that is not online now, so it may have stopped since.
    Stale,
}

impl SearchableSession for SessionRow<'_> {
    fn session_name(&self) -> &str {
        self.session.name().as_ref()
    }

    fn project_key(&self) -> &str {
        self.project.as_ref().map_or("", |(id, _)| id.as_ref())
    }

    fn project_name(&self) -> &str {
        self.project.as_ref().map_or("", |(_, name)| name.as_ref())
    }

    fn host_name(&self) -> Option<&str> {
        self.session.host().map(AsRef::as_ref)
    }

    fn is_live(&self) -> bool {
        self.liveness != Liveness::Stopped
    }

    fn is_host_offer(&self) -> bool {
        false
    }
}

pub(crate) async fn execute(
    server: &Server,
    caller: &Caller,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let filter = Filter::try_from(parameters)?;
    let connection = server.connect().await?;
    let sources = read_sources(&connection).await?;
    let caller_session = caller
        .session(&sources.agents.local, &sources.local_panes)
        .cloned();
    let rows = rows(&sources, caller_session.as_ref());
    Ok(render(&sources, &filter, &rows))
}

async fn read_sources(connection: &Connection) -> Result<Sources, ToolError> {
    let client = &connection.client;
    let profile = client.active_profile().await.map_err(ToolError::rpc)?;
    let catalog = match &profile {
        Some(profile) => Some(
            TerminalCatalog::try_from(
                client
                    .terminal_sessions()
                    .get_terminal_catalog(request(pb::GetTerminalCatalogRequest {
                        profile_id: profile.profile_id,
                    }))
                    .await
                    .map_err(ToolError::rpc)?
                    .into_inner(),
            )
            .map_err(|source| ToolError::InvalidResponse {
                what: "terminal catalog",
                source,
            })?,
        ),
        None => None,
    };
    let listing = client
        .terminal_sessions()
        .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
        .await
        .map_err(ToolError::rpc)?
        .into_inner();
    let invalid = |source| ToolError::InvalidResponse {
        what: "sessions",
        source,
    };
    let live = listing
        .session_names
        .into_iter()
        .map(|name| {
            SessionName::try_new(name)
                .map_err(|_| invalid(mimux_wire::DecodeModelError::InvalidField("session_names")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let hosts = listing
        .remote_hosts
        .into_iter()
        .map(RemoteHostSessions::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid)?;
    let online: Vec<RemoteHost> = hosts
        .iter()
        .filter(|host| matches!(host.listing, RemoteHostListing::Running(_)))
        .map(|host| host.host.clone())
        .collect();
    let feeds = connection.feeds().await?;
    let read = async {
        let agents = feeds.agents(false).await?;
        let tabs = match &profile {
            Some(profile) => Some(read_tabs(&feeds, profile.profile_id).await?),
            None => None,
        };
        Ok::<_, ToolError>((agents, tabs))
    };
    // The direct-shell lifecycle lists no panes, so its sessions list without them.
    let (read, local_panes, host_panes) = tokio::join!(
        read,
        panes::list(client, None),
        read_host_panes(client, &online)
    );
    feeds.close().await;
    let (agents, tabs) = read?;
    let (local_panes, local_panes_failure) = match local_panes {
        Ok(panes) => (panes, None),
        Err(ToolError::Rpc(error)) if error.code() == Code::FailedPrecondition => {
            (PaneListing::default(), None)
        }
        Err(error) => (PaneListing::default(), Some(error.to_string())),
    };
    Ok(Sources {
        profile_name: profile.map(|profile| profile.name),
        catalog,
        live,
        hosts,
        tabs,
        agents,
        local_panes,
        local_panes_failure,
        host_panes,
    })
}

/// The panes of each host in `hosts` that lists them within [`HOST_PANES_WAIT_MAX`].
async fn read_host_panes(
    client: &MimuxClient,
    hosts: &[RemoteHost],
) -> Vec<(RemoteHost, Vec<SessionPanes>)> {
    let listings = hosts.iter().map(|host| async move {
        let listed = tokio::time::timeout(HOST_PANES_WAIT_MAX, panes::list(client, Some(host)));
        Some((host.clone(), listed.await.ok()?.ok()?.sessions))
    });
    futures_util::future::join_all(listings)
        .await
        .into_iter()
        .flatten()
        .collect()
}

async fn read_tabs(
    feeds: &crate::connection::Feeds,
    profile_id: i64,
) -> Result<ProfileTerminalTabs, ToolError> {
    let response: pb::WatchProfileTerminalTabsResponse = feeds
        .first(
            "profile tabs",
            pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
                held_fingerprint: None,
                profile_id,
            }),
        )
        .await?;
    let tabs = response.tabs.ok_or(ToolError::InvalidResponse {
        what: "profile tabs",
        source: mimux_wire::DecodeModelError::MissingField("tabs"),
    })?;
    ProfileTerminalTabs::try_from(tabs).map_err(|source| ToolError::InvalidResponse {
        what: "profile tabs",
        source,
    })
}

/// The catalog's sessions in its order, then saved tabs it leaves out, then sessions outside
/// every project here and on each host; sessions of hosts that are not online come last.
fn rows<'a>(sources: &'a Sources, caller_session: Option<&SessionName>) -> Vec<SessionRow<'a>> {
    let mut rows: Vec<SessionRow<'a>> = Vec::new();
    let mut add = |session: HostSession, project: Option<(ProjectId, ProjectName)>, live| {
        if rows.iter().any(|row| row.session == session) {
            return;
        }
        let liveness = match (live, is_offline(sources, session.host())) {
            (false, _) => Liveness::Stopped,
            (true, false) => Liveness::Live,
            (true, true) => Liveness::Stale,
        };
        let tab = sources
            .tabs
            .as_ref()
            .is_some_and(|tabs| tabs.contains_session(&session));
        let caller = session.host().is_none() && Some(session.name()) == caller_session;
        let agents = session_agents(&sources.agents, &session)
            .map(|agent| (agent.thread.harness, vocabulary::agent_state(agent)))
            .collect();
        let panes = session_panes(sources, &session);
        rows.push(SessionRow {
            session,
            project,
            liveness,
            tab,
            agents,
            panes,
            caller,
        });
    };
    let catalog = sources.catalog.iter().flat_map(|catalog| &catalog.sessions);
    for entry in catalog.filter(|entry| !entry.host_offer) {
        add(
            entry.session.clone(),
            Some((entry.project.clone(), entry.project_name.clone())),
            entry.live,
        );
    }
    for tab in sources.tabs.iter().flat_map(ProfileTerminalTabs::tabs) {
        let live = is_listed(sources, tab.session());
        let project = sources.catalog.as_ref().and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| &entry.project == tab.project_id())
                .map(|entry| (entry.project.clone(), entry.project_name.clone()))
        });
        add(tab.session().clone(), project, live);
    }
    for name in &sources.live {
        add(HostSession::local(name.clone()), None, true);
    }
    for host in &sources.hosts {
        for name in host.listing.sessions_last_known() {
            add(
                HostSession::remote(host.host.clone(), name.clone()),
                None,
                true,
            );
        }
    }
    rows.sort_by_key(|row| is_offline(sources, row.session.host()));
    rows
}

/// Whether `host` is a configured host whose sessions are not listed now.
fn is_offline(sources: &Sources, host: Option<&RemoteHost>) -> bool {
    host.is_some_and(|host| {
        sources
            .hosts
            .iter()
            .find(|listed| &listed.host == host)
            .is_none_or(|listed| !matches!(listed.listing, RemoteHostListing::Running(_)))
    })
}

fn is_listed(sources: &Sources, session: &HostSession) -> bool {
    match session.host() {
        None => sources.live.contains(session.name()),
        Some(host) => sources
            .hosts
            .iter()
            .find(|listed| &listed.host == host)
            .is_some_and(|listed| {
                listed
                    .listing
                    .sessions_last_known()
                    .contains(session.name())
            }),
    }
}

fn session_panes<'a>(sources: &'a Sources, session: &HostSession) -> Option<&'a SessionPanes> {
    let panes = match session.host() {
        None => sources.local_panes.sessions.as_slice(),
        Some(host) => sources
            .host_panes
            .iter()
            .find(|(listed, _)| listed == host)
            .map_or_default(|(_, panes)| panes.as_slice()),
    };
    panes.iter().find(|panes| &panes.session == session.name())
}

fn session_agents<'a>(
    snapshot: &'a AgentsSnapshot,
    session: &'a HostSession,
) -> impl Iterator<Item = &'a AgentStatus> {
    let agents = match session.host() {
        None => snapshot.local.as_slice(),
        Some(host) => snapshot
            .remote_hosts
            .iter()
            .find(|observed| &observed.host == host)
            .and_then(|observed| match &observed.observation {
                RemoteHostAgentsObservation::Observed(agents) => Some(agents.as_slice()),
                RemoteHostAgentsObservation::Pending
                | RemoteHostAgentsObservation::Unreachable(_) => None,
            })
            .unwrap_or_default(),
    };
    agents
        .iter()
        .filter(move |agent| &agent.session == session.name())
}

fn render(sources: &Sources, filter: &Filter, rows: &[SessionRow]) -> String {
    let mut text = String::new();
    if let Some(profile) = &sources.profile_name {
        let _ = writeln!(text, "profile: {profile}");
    }
    for host in &sources.hosts {
        if !matches!(host.listing, RemoteHostListing::Running(_)) {
            let _ = writeln!(text, "host: {}", vocabulary::host_text(host));
        }
    }
    if let Some(reason) = &sources.local_panes_failure {
        let _ = writeln!(text, "panes: unknown: {}", vocabulary::reason_text(reason));
    }
    let ranked = match &filter.query {
        Some(query) => search::rank(rows, query)
            .into_iter()
            .map(|matched| matched.catalog_row)
            .collect(),
        None => (0..rows.len()).collect::<Vec<_>>(),
    };
    let kept = ranked
        .into_iter()
        .filter_map(|index| rows.get(index))
        .filter(|row| filter.keeps(row))
        .collect::<Vec<_>>();
    for row in kept.iter().take(filter.limit) {
        let _ = writeln!(text, "{}", row_text(row));
    }
    if kept.len() > filter.limit {
        let _ = writeln!(
            text,
            "more: {} not shown; narrow with query, project, or host",
            kept.len() - filter.limit
        );
    }
    if kept.is_empty() {
        text.push_str(if filter.narrows() {
            "no sessions match\n"
        } else {
            "no sessions\n"
        });
    }
    text
}

/// `mux project=MUX live tab command=zsh directory=/src/mimux panes=2 attached=1
/// agent=claude:working caller`, where the command and directory are the shown pane's.
fn row_text(row: &SessionRow<'_>) -> String {
    let mut text = row.session.name().to_string();
    if let Some(host) = row.session.host() {
        let _ = write!(text, " host={host}");
    }
    if let Some((project, _)) = &row.project {
        let _ = write!(text, " project={project}");
    }
    text.push_str(match row.liveness {
        Liveness::Live => " live",
        Liveness::Stopped => " stopped",
        Liveness::Stale => " stale",
    });
    if row.tab {
        text.push_str(" tab");
    }
    if let Some(panes) = row.panes {
        if let Some(shown) = panes.active() {
            if !shown.command.is_empty() {
                let _ = write!(text, " command={}", shown.command);
            }
            if let Some(directory) = &shown.directory {
                let _ = write!(text, " directory={}", vocabulary::token_value(directory));
            }
        }
        if panes.panes.len() > 1 {
            let _ = write!(text, " panes={}", panes.panes.len());
        }
        if panes.attached_clients > 0 {
            let _ = write!(text, " attached={}", panes.attached_clients);
        }
    }
    for (harness, state) in &row.agents {
        let _ = write!(
            text,
            " agent={}:{state}",
            vocabulary::harness_name(*harness)
        );
    }
    if row.caller {
        text.push_str(" caller");
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProfileId, ProfileTerminalTab, ProjectAppearance, RemoteHostConnection,
        agents::{AgentActivity, AgentStatuses, RemoteHostAgents},
        terminal_catalog::TerminalCatalogSession,
    };

    use super::*;
    use crate::{fixtures, panes::Pane};

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
    }

    fn host(value: &str) -> RemoteHost {
        RemoteHost::try_new(value.to_owned()).unwrap()
    }

    fn project(id: &str, name: &str) -> (ProjectId, ProjectName) {
        (
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn catalog_session(session: HostSession, live: bool) -> TerminalCatalogSession {
        let (project, project_name) = project("MUX", "Mimux");
        TerminalCatalogSession {
            project,
            project_name,
            session,
            appearance: ProjectAppearance::default(),
            live,
            in_profile: true,
            host_offer: false,
        }
    }

    fn pane(id: u32, active: bool, command: &str, directory: Option<&str>) -> Pane {
        Pane {
            id: mimux_models::terminal_activity::TerminalPaneId::new(id),
            active,
            command: command.to_owned(),
            directory: directory.map(str::to_owned),
        }
    }

    fn sources() -> Sources {
        let mux = HostSession::local(name("mux"));
        let remote = HostSession::remote(host("gus"), name("mux"));
        let (project_id, _) = project("MUX", "Mimux");
        Sources {
            profile_name: Some("Main".to_owned()),
            catalog: Some(TerminalCatalog {
                profiles: Vec::new(),
                sessions: vec![
                    catalog_session(mux.clone(), true),
                    catalog_session(remote.clone(), false),
                    TerminalCatalogSession {
                        host_offer: true,
                        ..catalog_session(HostSession::remote(host("gus"), name("mux-2")), false)
                    },
                ],
                remote_hosts: Vec::new(),
            }),
            live: vec![name("mux"), name("scratch")],
            hosts: vec![
                RemoteHostSessions {
                    host: host("nas"),
                    listing: RemoteHostListing::Unreachable {
                        reason: "timed out".to_owned(),
                        last_known_sessions: vec![name("backup")],
                    },
                    connection: RemoteHostConnection::default(),
                },
                RemoteHostSessions {
                    host: host("gus"),
                    listing: RemoteHostListing::Running(vec![name("notes")]),
                    connection: RemoteHostConnection::default(),
                },
            ],
            tabs: Some(
                ProfileTerminalTabs::try_new(
                    ProfileId::try_new(1).unwrap(),
                    vec![
                        ProfileTerminalTab::new(project_id.clone(), mux),
                        ProfileTerminalTab::new(project_id, remote),
                    ],
                )
                .unwrap(),
            ),
            agents: AgentsSnapshot {
                local: AgentStatuses::try_new(vec![
                    fixtures::agent("c-3", "mux", 3, AgentActivity::Working),
                    fixtures::agent("c-4", "scratch", 4, AgentActivity::Done(None)),
                ])
                .unwrap(),
                remote_hosts: vec![RemoteHostAgents {
                    host: host("gus"),
                    observation: RemoteHostAgentsObservation::Observed(
                        AgentStatuses::try_new(vec![fixtures::agent(
                            "c-1",
                            "notes",
                            1,
                            AgentActivity::Working,
                        )])
                        .unwrap(),
                    ),
                    connection: RemoteHostConnection::default(),
                }],
            },
            local_panes_failure: None,
            local_panes: PaneListing {
                server: None,
                sessions: vec![
                    SessionPanes {
                        session: name("mux"),
                        attached_clients: 1,
                        panes: vec![
                            pane(2, false, "zsh", Some("/src/mimux")),
                            pane(3, true, "claude", Some("/src/mimux")),
                        ],
                    },
                    SessionPanes {
                        session: name("scratch"),
                        attached_clients: 0,
                        panes: vec![pane(4, true, "", None)],
                    },
                ],
            },
            host_panes: vec![(
                host("gus"),
                vec![SessionPanes {
                    session: name("notes"),
                    attached_clients: 0,
                    panes: vec![pane(1, true, "vim", Some("/home/ana/my notes"))],
                }],
            )],
        }
    }

    fn filter(query: Option<&str>, host: Option<&str>, limit: Option<usize>) -> Filter {
        Filter::try_from(Parameters {
            query: query.map(str::to_owned),
            project: None,
            host: host.map(str::to_owned),
            limit,
        })
        .unwrap()
    }

    #[test]
    fn lists_catalog_sessions_then_the_rest_with_tabs_agents_and_the_caller() {
        let sources = sources();
        let rows = rows(&sources, Some(&name("mux")));

        assert_eq!(
            render(&sources, &filter(None, None, None), &rows),
            "profile: Main\nhost: nas offline: timed out\n\
             mux project=MUX live tab command=claude directory=/src/mimux panes=2 attached=1 \
             agent=claude:working caller\n\
             mux host=gus project=MUX stopped tab\n\
             scratch live agent=claude:idle\n\
             notes host=gus live command=vim directory=\"/home/ana/my notes\" \
             agent=claude:working\n\
             backup host=nas stale\n"
        );
    }

    #[test]
    fn a_failed_local_pane_listing_shows_as_a_header() {
        let sources = Sources {
            local_panes: PaneListing::default(),
            local_panes_failure: Some("the terminal panes are unavailable; retry".to_owned()),
            ..sources()
        };
        let text = render(&sources, &filter(None, None, None), &rows(&sources, None));

        assert!(
            text.starts_with(
                "profile: Main\nhost: nas offline: timed out\n\
                 panes: unknown: the terminal panes are unavailable; retry\n\
                 mux project=MUX live tab agent=claude:working\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_limit_doc_states_the_bounds_decoding_applies() {
        assert!(
            fixtures::field_doc::<Parameters>("limit")
                .contains(&format!("up to {LIMIT_MAX}; defaults to {LIMIT_DEFAULT}."))
        );
    }

    #[test]
    fn filters_rank_and_bound_the_rows() {
        let sources = sources();
        let render_with = |filter: Filter| render(&sources, &filter, &rows(&sources, None));

        assert!(
            render_with(filter(Some("scr"), None, None))
                .ends_with("\nscratch live agent=claude:idle\n")
        );
        assert!(render_with(filter(None, Some("local"), Some(1))).ends_with(
            "\nmux project=MUX live tab command=claude directory=/src/mimux panes=2 attached=1 \
             agent=claude:working\n\
             more: 1 not shown; narrow with query, project, or host\n"
        ));
        assert!(render_with(filter(Some("zzz"), None, None)).ends_with("\nno sessions match\n"));
        assert!(
            Filter::try_from(Parameters {
                query: None,
                project: None,
                host: None,
                limit: Some(LIMIT_MAX + 1),
            })
            .is_err()
        );
    }
}
