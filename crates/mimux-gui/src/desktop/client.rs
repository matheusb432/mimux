//! The desktop's remote capabilities, forwarded to the server over gRPC.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopClient;
use mimux_client::{MimuxClient, host_request, request, streaming::StreamConnection};
use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectId, RemoteHost, ScratchSessionBase,
    SessionName, TerminalShellLifecycle, TerminalTabTitleMode, terminal_catalog::TerminalCatalog,
};
use mimux_wire::pb;

use crate::{
    server_access::ServerAccess,
    window_shell::{
        palette::{ProfileProjects, ProfileProjectsUpdate},
        profile_selector::ProfileSummaries,
    },
};

/// Bounds connecting and listing projects for the profile selector, and separately reading every
/// profile's saved tabs, so the stream connection always closes.
const PROFILE_SUMMARIES_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the profiles whose saved tabs one summary reads.
const SUMMARIZED_PROFILES_MAX: usize = 64;

pub struct RpcDesktopClient {
    access: ServerAccess,
    client: MimuxClient,
}

impl RpcDesktopClient {
    pub async fn connect(access: ServerAccess) -> Result<Self, tonic::transport::Error> {
        let client = access.connect().await?;
        Ok(Self::new(access, client))
    }

    #[must_use]
    pub const fn new(access: ServerAccess, client: MimuxClient) -> Self {
        Self { access, client }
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

    async fn ensure_session(&self, session: &HostSession) -> anyhow::Result<()> {
        self.client
            .terminal_sessions()
            .ensure_terminal_session(host_request(pb::EnsureTerminalSessionRequest {
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
            }))
            .await?;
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
            .map(|profile| ProfileId::try_new(profile.profile_id))
            .transpose()?)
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
            Err(status) if status.code() != tonic::Code::NotFound => Err(status.into()),
            _ => Ok(()),
        }
    }

    async fn open_tab(&self, profile: ProfileId, session: &HostSession) -> anyhow::Result<()> {
        self.client
            .profile_terminal_tabs()
            .open_profile_terminal_tab(request(pb::OpenProfileTerminalTabRequest {
                profile_id: *profile.as_ref(),
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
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
}

impl RpcDesktopClient {
    /// Starts a session outside every project on this machine, or on `host`, named after `base`;
    /// returns the session the server started.
    pub async fn start_scratch_session(
        &self,
        base: &ScratchSessionBase,
        host: Option<&RemoteHost>,
    ) -> anyhow::Result<HostSession> {
        let session_name = self
            .client
            .terminal_sessions()
            .start_scratch_terminal_session(host_request(pb::StartScratchTerminalSessionRequest {
                name_base: base.to_string(),
                host: host.map(ToString::to_string),
            }))
            .await
            .map_err(rpc_error)?
            .into_inner()
            .session_name;
        let session_name = SessionName::try_new(session_name)?;
        Ok(match host {
            Some(host) => HostSession::remote(host.clone(), session_name),
            None => HostSession::local(session_name),
        })
    }

    /// The sessions this machine runs.
    pub async fn local_sessions(&self) -> anyhow::Result<Vec<SessionName>> {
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
        let ids = |ids: &[ProjectId]| pb::ProfileProjectIds {
            project_ids: ids.iter().map(ToString::to_string).collect(),
        };
        let mut request_value = pb::UpdateProfileRequest {
            profile_id: *update.profile_id.as_ref(),
            changes: Some(pb::ProfileChanges {
                projects: Some(ids(&update.project_ids)),
            }),
            preconditions: Some(pb::ProfilePreconditions {
                projects: Some(ids(&update.observed)),
            }),
            ..pb::UpdateProfileRequest::default()
        };
        request_value
            .update_mask
            .get_or_insert_default()
            .paths
            .push("projects".to_owned());
        self.client
            .profiles()
            .update_profile(request(request_value))
            .await
            .map_err(|status| {
                let error = mimux_client::RpcError::from(status);
                if error.reason() == Some(pb::ErrorReason::ProjectOrderConflict) {
                    anyhow::anyhow!(
                        "another client changed them first. Your changes stay; save again to \
                         replace theirs"
                    )
                } else {
                    error.into()
                }
            })?;
        Ok(())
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

fn rpc_error(status: tonic::Status) -> anyhow::Error {
    mimux_client::RpcError::from(status).into()
}
