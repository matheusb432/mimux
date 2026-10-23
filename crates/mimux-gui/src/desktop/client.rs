//! The desktop's remote capabilities, forwarded to the server over gRPC.

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectId, RemoteHost, ScratchSessionBase,
    SessionName, TerminalShellLifecycle, terminal_catalog::TerminalCatalog,
};
use mimux_wire::pb;

use crate::{
    server_access::ServerAccess,
    window_shell::palette::{ProfileProjects, ProfileProjectsUpdate},
};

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
            .ensure_terminal_session(request(pb::EnsureTerminalSessionRequest {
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
            .delete_terminal_session(request(pb::DeleteTerminalSessionRequest {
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
            .start_scratch_terminal_session(request(pb::StartScratchTerminalSessionRequest {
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
            .map_err(rpc_error)?;
        Ok(())
    }
}

fn rpc_error(status: tonic::Status) -> anyhow::Error {
    mimux_client::RpcError::from(status).into()
}
