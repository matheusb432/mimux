use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectId, RemoteHost, SessionName,
    TerminalShellLifecycle, connections::ConfiguredServerPort,
};
use mimux_wire::pb;

pub(crate) struct RpcDesktopClient {
    port: ConfiguredServerPort,
    client: tokio::sync::OnceCell<MimuxClient>,
}

impl RpcDesktopClient {
    #[cfg(feature = "ghostty")]
    pub(crate) async fn connect(port: ConfiguredServerPort) -> anyhow::Result<Self> {
        Ok(Self::new(port, super::connect(port).await?))
    }

    pub(crate) fn new(port: ConfiguredServerPort, client: MimuxClient) -> Self {
        Self {
            port,
            client: tokio::sync::OnceCell::new_with(Some(client)),
        }
    }

    #[cfg(feature = "ghostty")]
    pub(crate) const fn for_port(port: ConfiguredServerPort) -> Self {
        Self {
            port,
            client: tokio::sync::OnceCell::const_new(),
        }
    }

    async fn connection(&self) -> anyhow::Result<&MimuxClient> {
        self.client
            .get_or_try_init(|| super::connect(self.port))
            .await
            .map_err(Into::into)
    }
}

impl DesktopClient for RpcDesktopClient {
    async fn reconnect(&mut self) -> anyhow::Result<()> {
        self.client = tokio::sync::OnceCell::new_with(Some(super::connect(self.port).await?));
        Ok(())
    }

    async fn profiles(&self) -> anyhow::Result<Vec<Profile>> {
        let response = self
            .connection()
            .await?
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
            .connection()
            .await?
            .projects()
            .list_projects(request(pb::ListProjectsRequest {}))
            .await?
            .into_inner();
        Ok(response
            .projects
            .into_iter()
            .map(Project::try_from)
            .collect::<Result<_, _>>()?)
    }

    async fn sessions(&self) -> anyhow::Result<Vec<SessionName>> {
        let response = self
            .connection()
            .await?
            .terminal_sessions()
            .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
            .await?
            .into_inner();
        Ok(response
            .session_names
            .into_iter()
            .map(SessionName::try_new)
            .collect::<Result<_, _>>()?)
    }

    async fn active_profile(&self) -> anyhow::Result<Option<ProfileId>> {
        let response = self
            .connection()
            .await?
            .profiles()
            .get_active_profile(request(pb::GetActiveProfileRequest {}))
            .await?
            .into_inner();
        Ok(response
            .profile
            .map(|profile| ProfileId::try_new(profile.profile_id))
            .transpose()?)
    }

    async fn terminal_lifecycle(&self) -> anyhow::Result<TerminalShellLifecycle> {
        let settings = self
            .connection()
            .await?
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

    async fn create_session(
        &self,
        project: &ProjectId,
        session: &SessionName,
    ) -> anyhow::Result<()> {
        self.connection()
            .await?
            .projects()
            .create_project_terminal_sessions(request(pb::CreateProjectTerminalSessionsRequest {
                project_id: project.to_string(),
                session_names: vec![session.to_string()],
                host: None,
            }))
            .await?;
        Ok(())
    }

    async fn create_remote_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> anyhow::Result<()> {
        self.connection()
            .await?
            .projects()
            .create_project_terminal_sessions(request(pb::CreateProjectTerminalSessionsRequest {
                project_id: project.to_string(),
                session_names: vec![session.to_string()],
                host: Some(host.to_string()),
            }))
            .await?;
        Ok(())
    }

    async fn delete_session(&self, session: &HostSession) -> anyhow::Result<()> {
        let deleted = self
            .connection()
            .await?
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
        self.connection()
            .await?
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
        self.connection()
            .await?
            .profile_terminal_tabs()
            .close_profile_terminal_tabs(request(pb::CloseProfileTerminalTabsRequest {
                profile_id: *profile.as_ref(),
                sessions: vec![pb::HostSessionName::from(session)],
            }))
            .await?;
        Ok(())
    }
}
