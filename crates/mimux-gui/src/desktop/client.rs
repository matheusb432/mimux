//! The desktop's remote capabilities, forwarded to the server over gRPC.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ghostty::ports::{DesktopClient, DesktopWakeError};
use mimux_client::{MimuxClient, RpcError, host_request, request, streaming::StreamConnection};
use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectId, ProjectPath, RemoteHost,
    RemoteHostWakeRefusal, ScratchSessionBase, SessionName, TerminalShellLifecycle,
    TerminalTabTitleMode,
    profiles::update::{ObservedChange, ProfileUpdate},
    task_session::TaskSessionOptions,
    task_tracker::{
        TrackedTask, TrackedTaskDraft, TrackedTaskListing, TrackedTaskRequestId,
        TrackedTaskShorthand,
    },
    terminal::TerminalCommandLine,
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::{DecodeModelError, pb};

use super::task_picker::server_failure;
use crate::{
    desktop_clock::desktop_clock,
    pane_folder::{ShownTerminal, shown_pane_folder},
    sentence::capitalized,
    server_access::ServerAccess,
    window_shell::{
        ScratchFolder,
        palette::{ProfileProjects, ProfileProjectsUpdate},
        profile_selector::ProfileSummaries,
        status_card::{
            HostRefusedWork, host_refusal_message, project_checkout_missing_message, refused_host,
        },
    },
};

/// Bounds connecting and listing projects for the profile selector, and separately reading every
/// profile's saved tabs, so the stream connection always closes.
const PROFILE_SUMMARIES_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the profiles whose saved tabs one summary reads.
const SUMMARIZED_PROFILES_MAX: usize = 64;

/// Cloning shares the connection.
#[derive(Clone)]
pub struct RpcDesktopClient {
    access: ServerAccess,
    client: MimuxClient,
}

/// Why the server could not answer for this machine's pwf.
#[derive(Debug, thiserror::Error)]
pub enum TaskTrackerRequestError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("the server answered in a form this window can't read")]
    Undecodable(#[from] DecodeModelError),
}

/// The shell on this machine that [`RpcDesktopClient::run_command`] types into.
#[derive(Clone, Copy, Debug)]
pub enum CommandShell<'a> {
    /// `idle_session` when it is one of the project's sessions and nothing runs in it, or else a
    /// new session of the project under its first free session name, in its directory.
    ProjectSession {
        project: &'a ProjectId,
        idle_session: Option<&'a SessionName>,
    },
    /// The pane the running session shows, which must wait at an idle shell.
    IdleSession(&'a SessionName),
}

/// The session [`RpcDesktopClient::run_command`] typed into.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandSession {
    pub session: SessionName,
    /// Whether running the command started the session.
    pub created: bool,
}

/// Why [`RpcDesktopClient::start_scratch_session_with_command`] did not run its command.
#[derive(Debug, thiserror::Error)]
pub enum ScratchCommandError {
    /// The server started `session` but did not type the command into it.
    #[error("session {session} started without its command")]
    Untyped {
        session: SessionName,
        source: mimux_client::RpcError,
    },
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

impl RpcDesktopClient {
    pub async fn connect(
        access: ServerAccess,
    ) -> Result<Self, mimux_client::local_server::LocalServerError> {
        let client = access.connect().await?;
        Ok(Self::new(access, client))
    }

    #[must_use]
    pub const fn new(access: ServerAccess, client: MimuxClient) -> Self {
        Self { access, client }
    }

    pub(super) const fn mimux(&self) -> &MimuxClient {
        &self.client
    }

    /// Asks the server to fetch from GitHub soon, for an opened Branches panel; a server that
    /// cannot only leaves the counts as old as its last fetch.
    pub(super) async fn refresh_project_branches(&self) {
        let refreshed = self
            .client
            .git_projects()
            .refresh_project_branches(request(gtl_wire::v1::RefreshProjectBranchesRequest {}))
            .await;
        if let Err(status) = refreshed {
            tracing::debug!(error = %status.message(), "asking for fresh branch counts failed");
        }
    }
}

impl DesktopClient for RpcDesktopClient {
    async fn reconnect(&mut self) -> anyhow::Result<()> {
        self.client = self.access.connect().await?;
        Ok(())
    }

    async fn refresh_remote_hosts(&self) -> anyhow::Result<()> {
        self.client
            .terminal_sessions()
            .refresh_remote_hosts(request(pb::RefreshRemoteHostsRequest {}))
            .await?;
        Ok(())
    }

    async fn wake_remote_host(&self, host: &RemoteHost) -> Result<(), DesktopWakeError> {
        let Err(status) = self
            .client
            .terminal_sessions()
            .wake_remote_host(request(pb::WakeRemoteHostRequest {
                host: host.to_string(),
            }))
            .await
        else {
            return Ok(());
        };
        let error = RpcError::from_status(&status);
        match error
            .reason()
            .and_then(|reason| RemoteHostWakeRefusal::try_from(reason).ok())
        {
            Some(refusal) => Err(DesktopWakeError::Refused(refusal)),
            None => Err(DesktopWakeError::Failed(anyhow::Error::from(error))),
        }
    }

    async fn ensure_session(&self, session: &HostSession) -> anyhow::Result<()> {
        self.client
            .terminal_sessions()
            .ensure_terminal_session(host_request(pb::EnsureTerminalSessionRequest {
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
            }))
            .await
            .map_err(|status| session_start_failure(&status, session.host()))?;
        Ok(())
    }

    async fn profiles(&self) -> anyhow::Result<Vec<Profile>> {
        let response = self
            .client
            .profiles()
            .list_profiles(request(pb::ListProfilesRequest {}))
            .await?
            .into_inner();
        Ok(response
            .profiles
            .into_iter()
            .map(Profile::try_from)
            .collect::<Result<_, _>>()?)
    }

    async fn projects(&self) -> anyhow::Result<Vec<Project>> {
        let response = self
            .client
            .projects()
            .list_projects(request(pb::ListProjectsRequest {}))
            .await
            .map_err(rpc_error)?
            .into_inner();
        Ok(response
            .projects
            .into_iter()
            .map(Project::try_from)
            .collect::<Result<_, _>>()?)
    }

    async fn local_sessions(&self) -> anyhow::Result<Vec<SessionName>> {
        let response = self
            .client
            .terminal_sessions()
            .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
            .await
            .map_err(rpc_error)?
            .into_inner();
        Ok(response
            .session_names
            .into_iter()
            .map(SessionName::try_new)
            .collect::<Result<_, _>>()?)
    }

    async fn catalog(&self, profile_id: ProfileId) -> anyhow::Result<TerminalCatalog> {
        let response = self
            .client
            .terminal_sessions()
            .get_terminal_catalog(request(pb::GetTerminalCatalogRequest {
                profile_id: *profile_id.as_ref(),
            }))
            .await?
            .into_inner();
        Ok(TerminalCatalog::try_from(response)?)
    }

    async fn active_profile(&self) -> anyhow::Result<Option<ProfileId>> {
        Ok(self
            .client
            .active_profile()
            .await?
            .map(|profile| profile.id()))
    }

    async fn terminal_lifecycle(&self) -> anyhow::Result<TerminalShellLifecycle> {
        let settings = self
            .client
            .system_settings()
            .get_system_settings(request(pb::GetSystemSettingsRequest {}))
            .await?
            .into_inner()
            .settings
            .context("server omitted terminal settings")?;
        Ok(mimux_wire::decode_terminal_shell_lifecycle(
            settings.active_terminal_shell_lifecycle,
        )?)
    }

    async fn delete_session(&self, session: &HostSession) -> anyhow::Result<()> {
        let deleted = self
            .client
            .terminal_sessions()
            .delete_terminal_session(host_request(pb::DeleteTerminalSessionRequest {
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
            }))
            .await;
        match deleted {
            Err(status) if status.code() != tonic::Code::NotFound => {
                Err(match refused_host(&RpcError::from_status(&status)) {
                    Some(unavailable) => anyhow::anyhow!(host_refusal_message(
                        &unavailable,
                        HostRefusedWork::SessionDeletion,
                        &jiff::Zoned::now(),
                        desktop_clock(),
                    )),
                    None => status.into(),
                })
            }
            _ => Ok(()),
        }
    }

    async fn open_tab(
        &self,
        profile: ProfileId,
        session: &HostSession,
        insert_after: Option<&HostSession>,
    ) -> anyhow::Result<()> {
        self.client
            .profile_terminal_tabs()
            .open_profile_terminal_tab(request(pb::OpenProfileTerminalTabRequest {
                profile_id: *profile.as_ref(),
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
                insert_after: insert_after.map(pb::HostSessionName::from),
            }))
            .await?;
        Ok(())
    }

    async fn close_tab(&self, profile: ProfileId, session: &HostSession) -> anyhow::Result<()> {
        self.client
            .profile_terminal_tabs()
            .close_profile_terminal_tabs(request(pb::CloseProfileTerminalTabsRequest {
                profile_id: *profile.as_ref(),
                sessions: vec![pb::HostSessionName::from(session)],
            }))
            .await?;
        Ok(())
    }

    async fn add_profile_project(
        &self,
        profile: ProfileId,
        project: &ProjectId,
    ) -> anyhow::Result<()> {
        self.client
            .profiles()
            .add_profile_projects(request(pb::AddProfileProjectsRequest {
                profile_id: *profile.as_ref(),
                project_ids: vec![project.to_string()],
            }))
            .await
            .map_err(rpc_error)?;
        Ok(())
    }

    async fn reorder_project_tabs(
        &self,
        project: &ProjectId,
        sessions: &[HostSession],
        sessions_observed: &[HostSession],
    ) -> anyhow::Result<()> {
        let names = |sessions: &[HostSession]| {
            sessions
                .iter()
                .map(pb::HostSessionName::from)
                .collect::<Vec<_>>()
        };
        self.client
            .profile_terminal_tabs()
            .reorder_project_terminal_tabs(request(pb::ReorderProjectTerminalTabsRequest {
                project_id: project.to_string(),
                sessions: names(sessions),
                sessions_observed: names(sessions_observed),
            }))
            .await
            .map_err(|status| {
                conflict_or_rpc_error(
                    status,
                    pb::ErrorReason::ProjectTerminalTabOrderConflict,
                    "another client changed these tabs first",
                )
            })?;
        Ok(())
    }

    async fn reorder_profile_projects(
        &self,
        profile: ProfileId,
        projects: &[ProjectId],
        projects_observed: &[ProjectId],
    ) -> anyhow::Result<()> {
        self.replace_profile_projects(profile, projects, projects_observed)
            .await
            .map_err(|status| {
                conflict_or_rpc_error(
                    status,
                    pb::ErrorReason::ProjectOrderConflict,
                    "another client changed the profile's projects first",
                )
            })
    }
}

impl RpcDesktopClient {
    /// Starts a session outside every project on this machine, or on `host`, named after `base`,
    /// in `folder` there; returns the session the server started.
    pub async fn start_scratch_session(
        &self,
        base: &ScratchSessionBase,
        host: Option<&RemoteHost>,
        folder: &ScratchFolder,
    ) -> anyhow::Result<HostSession> {
        let directory = match folder {
            ScratchFolder::Home => None,
            ScratchFolder::Chosen(directory) => Some(directory.clone()),
            ScratchFolder::Inherited(shown) => self.inherited_folder(shown).await,
        };
        let started = self
            .request_scratch_session(scratch_request(base, host, directory.as_ref()))
            .await;
        let session_name = match (started, folder) {
            (Err(error), ScratchFolder::Inherited(shown))
                if directory.is_some() && refuses_inherited_folder(&error, host) =>
            {
                tracing::info!(
                    %error,
                    session = %shown.session.key(),
                    "starting a new tab's shell in its inherited folder was refused; starting it \
                     in the home folder"
                );
                self.request_scratch_session(scratch_request(base, host, None))
                    .await
            }
            (started, _) => started,
        }
        .map_err(|error| SessionStartError::new(error, host))?;
        Ok(match host {
            Some(host) => HostSession::remote(host.clone(), session_name),
            None => HostSession::local(session_name),
        })
    }

    /// The folder of the pane `shown` shows, or `None` when the server names none or cannot
    /// list its machine's panes.
    async fn inherited_folder(&self, shown: &ShownTerminal) -> Option<ProjectPath> {
        let folder = shown_pane_folder(&self.client, shown)
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    session = %shown.session.key(),
                    "listing panes for a new tab's folder failed; starting it in the home folder"
                );
            })
            .ok()
            .flatten()?;
        ProjectPath::try_new(folder.into_inner()).ok()
    }

    /// Starts a session outside every project on this machine, named after `base`, in
    /// `directory`; returns the session's name.
    pub async fn start_scratch_session_in_directory(
        &self,
        base: &ScratchSessionBase,
        directory: &ProjectPath,
    ) -> anyhow::Result<SessionName> {
        Ok(self
            .request_scratch_session(scratch_request(base, None, Some(directory)))
            .await
            .map_err(|error| SessionStartError::new(error, None))?)
    }

    async fn request_scratch_session(
        &self,
        request: pb::StartScratchTerminalSessionRequest,
    ) -> Result<SessionName, RpcError> {
        let session_name = self
            .client
            .terminal_sessions()
            .start_scratch_terminal_session(host_request(request))
            .await
            .map_err(RpcError::from)?
            .into_inner()
            .session_name;
        SessionName::try_new(session_name).map_err(|_| RpcError::invalid_response())
    }

    /// Starts a session outside every project on this machine, named after `base`, in
    /// `directory`, and types `command` into its shell, which must be of the POSIX family; returns
    /// the session's name.
    pub async fn start_scratch_session_with_command(
        &self,
        base: &ScratchSessionBase,
        directory: &ProjectPath,
        command: &TerminalCommandLine,
    ) -> Result<SessionName, ScratchCommandError> {
        let session_name = self
            .client
            .terminal_sessions()
            .run_terminal_command(host_request(pb::RunTerminalCommandRequest {
                host: None,
                target: Some(pb::run_terminal_command_request::Target::ScratchNameBase(
                    base.to_string(),
                )),
                directory: Some(directory.to_string()),
                command: command.as_ref().to_owned(),
                busy_allowed: false,
                posix_shell_required: true,
                idle_session_name: None,
            }))
            .await
            .map_err(scratch_command_error)?
            .into_inner()
            .session_name;
        Ok(SessionName::try_new(session_name).map_err(anyhow::Error::from)?)
    }

    pub async fn project(&self, project: &ProjectId) -> anyhow::Result<Project> {
        Ok(self.client.get_project(project).await?)
    }

    /// The active tasks of every pwf project, as this machine's pwf lists them.
    pub async fn tracked_tasks(&self) -> Result<TrackedTaskListing, TaskTrackerRequestError> {
        let response = self
            .client
            .task_tracker()
            .list_tracked_tasks(request(pb::ListTrackedTasksRequest {}))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        Ok(TrackedTaskListing::try_from(response)?)
    }

    /// The choices `pwf session` accepts on this machine.
    pub async fn task_session_options(
        &self,
    ) -> Result<TaskSessionOptions, TaskTrackerRequestError> {
        let response = self
            .client
            .task_tracker()
            .get_task_session_options(request(pb::GetTaskSessionOptionsRequest {}))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        Ok(TaskSessionOptions::try_from(response)?)
    }

    /// Adds a task to `project` from `shorthand` through this machine's pwf, as `pwf task add`
    /// does. A retry with the same `request_id` returns the task the first attempt added instead
    /// of adding another, so keep it across the retries of one add, including after a failure
    /// that may have added the task.
    pub async fn add_tracked_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
        request_id: &TrackedTaskRequestId,
    ) -> Result<TrackedTask, TaskTrackerRequestError> {
        let response = self
            .client
            .task_tracker()
            .add_tracked_task(request(pb::AddTrackedTaskRequest {
                project_id: project.to_string(),
                shorthand: shorthand.as_str().to_owned(),
                request_id: request_id.to_string(),
            }))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        Ok(TrackedTask::try_from(response)?)
    }

    /// The task adding `shorthand` to `project` would add, as this machine's pwf renders it;
    /// adds nothing.
    pub async fn draft_tracked_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
    ) -> Result<TrackedTaskDraft, TaskTrackerRequestError> {
        let response = self
            .client
            .task_tracker()
            .draft_tracked_task(request(pb::DraftTrackedTaskRequest {
                project_id: project.to_string(),
                shorthand: shorthand.as_str().to_owned(),
            }))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        Ok(TrackedTaskDraft::try_from(response)?)
    }

    /// Types `command` and Enter into `shell` on this machine, a shell of the POSIX family;
    /// returns the session it ran in.
    pub async fn run_command(
        &self,
        shell: CommandShell<'_>,
        command: &TerminalCommandLine,
    ) -> Result<CommandSession, RpcError> {
        let (target, idle_session) = match shell {
            CommandShell::ProjectSession {
                project,
                idle_session,
            } => (
                pb::run_terminal_command_request::Target::ProjectId(project.to_string()),
                idle_session,
            ),
            CommandShell::IdleSession(session) => (
                pb::run_terminal_command_request::Target::SessionName(session.to_string()),
                None,
            ),
        };
        let ran = self
            .client
            .terminal_sessions()
            .run_terminal_command(host_request(pb::RunTerminalCommandRequest {
                host: None,
                target: Some(target),
                directory: None,
                command: command.as_ref().to_owned(),
                busy_allowed: false,
                posix_shell_required: true,
                idle_session_name: idle_session.map(ToString::to_string),
            }))
            .await?
            .into_inner();
        Ok(CommandSession {
            session: SessionName::try_new(ran.session_name)
                .map_err(|_| RpcError::invalid_response())?,
            created: ran.created,
        })
    }

    /// Sets what session tabs show for every client; the server's settings stream then reports
    /// the new mode.
    pub async fn set_tab_title_mode(&self, mode: TerminalTabTitleMode) -> anyhow::Result<()> {
        self.client
            .system_settings()
            .set_terminal_tab_title_mode(request(pb::SetTerminalTabTitleModeRequest {
                terminal_tab_title_mode: i32::from(pb::TerminalTabTitleMode::from(mode)),
            }))
            .await
            .map_err(rpc_error)?;
        Ok(())
    }

    /// Reads a profile's membership with every project, for the membership editor.
    pub async fn profile_projects(&self, profile_id: ProfileId) -> anyhow::Result<ProfileProjects> {
        let mut profiles = self.client.profiles();
        let mut all_projects = self.client.projects();
        let (profile, projects) = tokio::try_join!(
            profiles.get_profile(request(pb::GetProfileRequest {
                profile_id: *profile_id.as_ref(),
            })),
            all_projects.list_projects(request(pb::ListProjectsRequest {})),
        )
        .map_err(rpc_error)?;
        let profile = profile
            .into_inner()
            .profile
            .with_context(|| format!("profile {profile_id} no longer exists"))?;
        Ok(ProfileProjects {
            profile: Profile::try_from(profile)?,
            projects: projects
                .into_inner()
                .projects
                .into_iter()
                .map(Project::try_from)
                .collect::<Result<_, _>>()?,
        })
    }

    /// Replaces a profile's members for every client, unless another client changed them since
    /// the editor read `update.observed`.
    pub async fn update_profile_projects(
        &self,
        update: &ProfileProjectsUpdate,
    ) -> anyhow::Result<()> {
        self.replace_profile_projects(update.profile_id, &update.project_ids, &update.observed)
            .await
            .map_err(|status| {
                conflict_or_rpc_error(
                    status,
                    pb::ErrorReason::ProjectOrderConflict,
                    "another client changed them first. Your changes stay; save again to replace \
                     theirs",
                )
            })
    }

    /// Replaces a profile's members with `project_ids` in order, unless they differ from
    /// `observed`.
    async fn replace_profile_projects(
        &self,
        profile_id: ProfileId,
        project_ids: &[ProjectId],
        observed: &[ProjectId],
    ) -> Result<(), RpcError> {
        self.client
            .update_profile(&ProfileUpdate::replace_projects(
                profile_id,
                ObservedChange {
                    observed: observed.to_vec(),
                    replacement: project_ids.to_vec(),
                },
            ))
            .await
    }
}

/// Reads every project's color and the saved tab count of each profile in `profile_ids`, for the
/// profile selector.
pub async fn profile_summaries(
    access: &ServerAccess,
    profile_ids: &[ProfileId],
) -> anyhow::Result<ProfileSummaries> {
    let started = async {
        let client = access.connect().await?;
        let projects = client
            .projects()
            .list_projects(request(pb::ListProjectsRequest {}))
            .await
            .map_err(rpc_error)?
            .into_inner()
            .projects;
        let connection = access.open_stream_connection(&client).await?;
        anyhow::Ok((projects, connection))
    };
    let (projects, connection) = tokio::time::timeout(PROFILE_SUMMARIES_DURATION_MAX, started)
        .await
        .context("the server did not list projects in time")??;
    let profile_ids: Vec<ProfileId> = profile_ids
        .iter()
        .copied()
        .take(SUMMARIZED_PROFILES_MAX)
        .collect();
    let counts = tokio::time::timeout(
        PROFILE_SUMMARIES_DURATION_MAX,
        futures_util::future::try_join_all(
            profile_ids
                .iter()
                .map(|profile_id| saved_tab_count(&connection, *profile_id)),
        ),
    )
    .await;
    connection.close().await;
    let counts = counts.context("the server did not send saved tabs in time")??;
    let project_colors = projects
        .into_iter()
        .map(|project| {
            let project = Project::try_from(project)?;
            anyhow::Ok((project.id().clone(), project.appearance().color()))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(ProfileSummaries {
        project_colors,
        tab_counts: profile_ids.into_iter().zip(counts).collect(),
    })
}

async fn saved_tab_count(
    connection: &StreamConnection,
    profile_id: ProfileId,
) -> anyhow::Result<usize> {
    let mut stream = connection
        .open(pb::stream_open::Request::ProfileTabs(
            pb::WatchProfileTerminalTabsRequest {
                held_fingerprint: None,
                profile_id: *profile_id.as_ref(),
            },
        ))
        .await?;
    let tabs = stream
        .message::<pb::WatchProfileTerminalTabsResponse>()
        .await?
        .context("the saved tab stream closed")?
        .tabs
        .context("server omitted profile tabs")?;
    Ok(tabs.tabs.len())
}

fn scratch_request(
    base: &ScratchSessionBase,
    host: Option<&RemoteHost>,
    directory: Option<&ProjectPath>,
) -> pb::StartScratchTerminalSessionRequest {
    pb::StartScratchTerminalSessionRequest {
        name_base: base.to_string(),
        host: host.map(ToString::to_string),
        directory: directory.map(ToString::to_string),
    }
}

/// Whether the session's machine refused a new tab's inherited folder, such as one deleted since
/// its pane last stood in it, so that the home folder there may serve instead. A host relays only
/// its Mimux's message, so any refusal there but one saying its Mimux cannot start the session
/// counts.
fn refuses_inherited_folder(error: &RpcError, host: Option<&RemoteHost>) -> bool {
    if error.code() != tonic::Code::FailedPrecondition {
        return false;
    }
    match host {
        None => error.reason() == Some(pb::ErrorReason::NotDirectory),
        Some(_) => error.reason() != Some(pb::ErrorReason::HostMimuxUnsupported),
    }
}

fn rpc_error(status: tonic::Status) -> anyhow::Error {
    mimux_client::RpcError::from(status).into()
}

/// Names the session a refused command started, which the server left without the command.
fn scratch_command_error(status: tonic::Status) -> ScratchCommandError {
    let error = mimux_client::RpcError::from(status);
    let untyped = error
        .detail()
        .and_then(|detail| detail.session_name.clone())
        .filter(|_| error.reason() == Some(pb::ErrorReason::TerminalCommandNotTyped))
        .and_then(|session| SessionName::try_new(session).ok());
    match untyped {
        Some(session) => ScratchCommandError::Untyped {
            session,
            source: error,
        },
        None => ScratchCommandError::Failed(SessionStartError::new(error, None).into()),
    }
}

/// Says `conflict` when the server refused for `reason`, and what it said otherwise.
fn conflict_or_rpc_error(
    error: impl Into<RpcError>,
    reason: pb::ErrorReason,
    conflict: &'static str,
) -> anyhow::Error {
    let error = error.into();
    if error.reason() == Some(reason) {
        anyhow::anyhow!(conflict)
    } else {
        error.into()
    }
}

/// Why the server did not start a session, in the window's words for a box without the
/// project's checkout.
fn session_start_failure(status: &tonic::Status, host: Option<&RemoteHost>) -> anyhow::Error {
    let error = RpcError::from_status(status);
    let refused = error
        .detail()
        .filter(|_| error.reason() == Some(pb::ErrorReason::ProjectCheckoutMissing))
        .and_then(|detail| {
            let project = ProjectId::try_new(detail.project_id.clone()?).ok()?;
            let host = RemoteHost::try_new(detail.host.clone()?).ok()?;
            Some((project, host))
        });
    match refused {
        Some((project, host)) => {
            anyhow::anyhow!(project_checkout_missing_message(&project, host.as_ref()))
        }
        None => SessionStartError::new(error, host).into(),
    }
}

/// Why the server did not start a session, as the window says it: the server's own message, with
/// what to run when this machine's setup is at fault.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct SessionStartError {
    message: String,
    rpc: RpcError,
}

impl SessionStartError {
    pub(crate) fn new(rpc: RpcError, host: Option<&RemoteHost>) -> Self {
        let failure = server_failure(&rpc);
        let setup_failed = matches!(
            rpc.reason(),
            Some(pb::ErrorReason::TerminalUnavailable | pb::ErrorReason::Unexpected)
        );
        Self {
            message: if setup_failed && host.is_none() {
                format!(
                    "{}. Run `mimux doctor` to check your setup.",
                    capitalized(failure.trim_end_matches('.'))
                )
            } else {
                failure
            },
            rpc,
        }
    }

    pub(crate) const fn code(&self) -> tonic::Code {
        self.rpc.code()
    }
}

#[cfg(test)]
mod tests {
    use prost::Message as _;

    use super::*;

    #[test]
    fn a_box_without_the_projects_checkout_says_so_when_a_session_would_start() {
        let refused = tonic::Status::with_details(
            tonic::Code::FailedPrecondition,
            "project ACME has no checkout at /projects/acme on gus",
            pb::ErrorDetail {
                reason: pb::ErrorReason::ProjectCheckoutMissing.into(),
                project_id: Some("ACME".to_owned()),
                path: Some("/projects/acme".to_owned()),
                host: Some("gus".to_owned()),
                ..pb::ErrorDetail::default()
            }
            .encode_to_vec()
            .into(),
        );
        assert_eq!(
            session_start_failure(&refused, None).to_string(),
            "gus has no checkout of ACME, so the session wasn't created"
        );
    }

    #[test]
    fn a_session_this_machine_could_not_start_says_what_to_run_next() {
        let failed = |reason: pb::ErrorReason| {
            tonic::Status::with_details(
                tonic::Code::Unavailable,
                "terminal session could not be started",
                pb::ErrorDetail {
                    reason: reason.into(),
                    ..pb::ErrorDetail::default()
                }
                .encode_to_vec()
                .into(),
            )
        };
        let unavailable = failed(pb::ErrorReason::TerminalUnavailable);
        let error = session_start_failure(&unavailable, None);
        assert_eq!(
            format!("{error:#}"),
            "Terminal session could not be started. Run `mimux doctor` to check your setup."
        );
        assert!(
            crate::server_access::can_retry(&error),
            "a quake that starts while its server restarts waits for it"
        );

        let laptop = RemoteHost::try_new("laptop".to_owned()).unwrap();
        assert_eq!(
            session_start_failure(&unavailable, Some(&laptop)).to_string(),
            "terminal session could not be started",
            "this machine's setup is not at fault"
        );
        let locked = failed(pb::ErrorReason::DeviceLocked);
        assert_eq!(
            session_start_failure(&locked, None).to_string(),
            "terminal session could not be started"
        );
    }

    fn refusal(code: tonic::Code, reason: Option<pb::ErrorReason>) -> RpcError {
        let status = match reason {
            Some(reason) => tonic::Status::with_details(
                code,
                "refused",
                pb::ErrorDetail {
                    reason: reason.into(),
                    ..pb::ErrorDetail::default()
                }
                .encode_to_vec()
                .into(),
            ),
            None => tonic::Status::new(code, "refused"),
        };
        RpcError::from(status)
    }

    #[test]
    fn an_inherited_folder_falls_back_home_when_its_machine_refuses_the_folder() {
        let laptop = RemoteHost::try_new("laptop".to_owned()).unwrap();
        let precondition = tonic::Code::FailedPrecondition;
        for (error, host, expected) in [
            (
                refusal(precondition, Some(pb::ErrorReason::NotDirectory)),
                None,
                true,
            ),
            (refusal(precondition, None), None, false),
            (
                refusal(
                    tonic::Code::Unavailable,
                    Some(pb::ErrorReason::NotDirectory),
                ),
                None,
                false,
            ),
            (refusal(precondition, None), Some(&laptop), true),
            (
                refusal(precondition, Some(pb::ErrorReason::HostMimuxUnsupported)),
                Some(&laptop),
                false,
            ),
            (
                refusal(
                    tonic::Code::Unavailable,
                    Some(pb::ErrorReason::TerminalUnavailable),
                ),
                Some(&laptop),
                false,
            ),
        ] {
            assert_eq!(
                refuses_inherited_folder(&error, host),
                expected,
                "{error} on {host:?}"
            );
        }
    }
}
