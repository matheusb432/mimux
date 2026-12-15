use std::pin::Pin;

use futures_util::{Stream, StreamExt as _, stream};
use mimux_application::system_settings::{
    get_system_settings::{self, GetSystemSettingsError},
    set_autostart::{self, SetAutostartError},
    set_file_icon_theme::{self, SetFileIconThemeError},
    set_keep_awake,
    set_terminal_shell_lifecycle::{self, SetTerminalShellLifecycleError},
    set_terminal_tab_title_mode::{self, SetTerminalTabTitleModeError},
};
use mimux_models::{SystemSettings, TerminalShellLifecycle};
use mimux_wire::{
    decode_file_icon_theme, decode_terminal_shell_lifecycle, decode_terminal_tab_title_mode,
    pb::{
        DisableAutostartRequest, DisableAutostartResponse, EnableAutostartRequest,
        EnableAutostartResponse, ErrorReason, GetSystemSettingsRequest, GetSystemSettingsResponse,
        SetFileIconThemeRequest, SetFileIconThemeResponse, SetKeepAwakeRequest,
        SetKeepAwakeResponse, SetTerminalShellLifecycleRequest, SetTerminalShellLifecycleResponse,
        SetTerminalTabTitleModeRequest, SetTerminalTabTitleModeResponse,
        WatchSystemSettingsResponse, system_settings_service_server::SystemSettingsService,
    },
};
use tokio::sync::broadcast::error::RecvError;
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status},
    state::{AppState, CommittedChange},
};

pub(crate) type SystemSettingsStream =
    Pin<Box<dyn Stream<Item = Result<WatchSystemSettingsResponse, Status>> + Send + 'static>>;

/// Sends the current settings, then the settings after each committed change.
pub(crate) async fn watch(state: &AppState) -> Result<SystemSettingsStream, Status> {
    let receiver = state.committed_changes.subscribe();
    let initial = load_settings(state).await?;
    let initial = stream::once(async move { Ok(initial) });
    let changes = stream::unfold(
        (receiver, state.clone()),
        |(mut receiver, state)| async move {
            loop {
                match receiver.recv().await {
                    Ok(CommittedChange::SystemSettings) | Err(RecvError::Lagged(_)) => {}
                    Ok(
                        CommittedChange::ProfileMembership(_)
                        | CommittedChange::ProfileSettings
                        | CommittedChange::ProjectCatalog
                        | CommittedChange::ProjectTerminalTabs
                        | CommittedChange::PushSubscriptions
                        | CommittedChange::TerminalConfiguration,
                    ) => continue,
                    Err(RecvError::Closed) => return None,
                }
                let update = load_settings(&state).await;
                return Some((update, (receiver, state)));
            }
        },
    );
    Ok(Box::pin(initial.chain(changes)))
}

async fn load_settings(state: &AppState) -> Result<WatchSystemSettingsResponse, Status> {
    let mut connection = acquire_database_connection(&state.database).await?;
    let settings =
        get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
            .await
            .map_err(|error| get_system_settings_status(&error))?;
    Ok(WatchSystemSettingsResponse {
        unchanged: false,
        settings: Some(encode_settings(
            settings,
            state.active_terminal_shell_lifecycle,
        )),
    })
}

fn encode_settings(
    settings: SystemSettings,
    active_terminal_shell_lifecycle: TerminalShellLifecycle,
) -> mimux_wire::pb::SystemSettings {
    mimux_wire::pb::SystemSettings {
        configured_terminal_shell_lifecycle: i32::from(
            mimux_wire::pb::TerminalShellLifecycle::from(settings.terminal_shell_lifecycle()),
        ),
        active_terminal_shell_lifecycle: i32::from(mimux_wire::pb::TerminalShellLifecycle::from(
            active_terminal_shell_lifecycle,
        )),
        autostart_enabled: settings.autostart_enabled(),
        keep_awake: i32::from(mimux_wire::pb::KeepAwake::from(
            settings.keep_awake().plugged_in,
        )),
        keep_awake_on_battery: i32::from(mimux_wire::pb::KeepAwake::from(
            settings.keep_awake().on_battery,
        )),
        file_icon_theme: i32::from(mimux_wire::pb::FileIconTheme::from(
            settings.file_icon_theme(),
        )),
        terminal_tab_title_mode: i32::from(mimux_wire::pb::TerminalTabTitleMode::from(
            settings.terminal_tab_title_mode(),
        )),
    }
}

#[derive(Clone)]
pub(super) struct SystemSettingsApi {
    state: AppState,
}

impl SystemSettingsApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    /// Announces a committed change before encoding the settings it produced.
    fn changed_settings(&self, settings: SystemSettings) -> mimux_wire::pb::SystemSettings {
        self.state
            .committed_changes
            .publish(CommittedChange::SystemSettings);
        encode_settings(settings, self.state.active_terminal_shell_lifecycle)
    }

    async fn set_autostart(&self, enabled: bool) -> Result<(), Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_autostart::execute(
            set_autostart::SetAutostart { enabled },
            &mut connection,
            &self.state.autostart,
        )
        .await
        .map_err(|error| set_autostart_status(&error))?;
        self.state
            .committed_changes
            .publish(CommittedChange::SystemSettings);
        Ok(())
    }
}

#[tonic::async_trait]
impl SystemSettingsService for SystemSettingsApi {
    async fn get_system_settings(
        &self,
        _request: Request<GetSystemSettingsRequest>,
    ) -> Result<Response<GetSystemSettingsResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let settings =
            get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
                .await
                .map_err(|error| get_system_settings_status(&error))?;
        Ok(Response::new(GetSystemSettingsResponse {
            settings: Some(encode_settings(
                settings,
                self.state.active_terminal_shell_lifecycle,
            )),
        }))
    }

    async fn set_terminal_shell_lifecycle(
        &self,
        request: Request<SetTerminalShellLifecycleRequest>,
    ) -> Result<Response<SetTerminalShellLifecycleResponse>, Status> {
        let terminal_shell_lifecycle =
            decode_terminal_shell_lifecycle(request.into_inner().terminal_shell_lifecycle)
                .map_err(|_| invalid_argument("terminal_shell_lifecycle"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let settings = set_terminal_shell_lifecycle::execute(
            set_terminal_shell_lifecycle::SetTerminalShellLifecycle {
                terminal_shell_lifecycle,
            },
            &mut connection,
        )
        .await
        .map_err(|error| set_terminal_shell_lifecycle_status(&error))?;
        Ok(Response::new(SetTerminalShellLifecycleResponse {
            settings: Some(self.changed_settings(settings)),
        }))
    }

    async fn set_file_icon_theme(
        &self,
        request: Request<SetFileIconThemeRequest>,
    ) -> Result<Response<SetFileIconThemeResponse>, Status> {
        let file_icon_theme = decode_file_icon_theme(request.into_inner().file_icon_theme)
            .map_err(|_| invalid_argument("file_icon_theme"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let settings = set_file_icon_theme::execute(
            set_file_icon_theme::SetFileIconTheme { file_icon_theme },
            &mut connection,
        )
        .await
        .map_err(|error| set_file_icon_theme_status(&error))?;
        Ok(Response::new(SetFileIconThemeResponse {
            settings: Some(self.changed_settings(settings)),
        }))
    }

    async fn set_terminal_tab_title_mode(
        &self,
        request: Request<SetTerminalTabTitleModeRequest>,
    ) -> Result<Response<SetTerminalTabTitleModeResponse>, Status> {
        let terminal_tab_title_mode =
            decode_terminal_tab_title_mode(request.into_inner().terminal_tab_title_mode)
                .map_err(|_| invalid_argument("terminal_tab_title_mode"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let settings = set_terminal_tab_title_mode::execute(
            set_terminal_tab_title_mode::SetTerminalTabTitleMode {
                terminal_tab_title_mode,
            },
            &mut connection,
        )
        .await
        .map_err(|error| set_terminal_tab_title_mode_status(&error))?;
        Ok(Response::new(SetTerminalTabTitleModeResponse {
            settings: Some(self.changed_settings(settings)),
        }))
    }

    async fn set_keep_awake(
        &self,
        request: Request<SetKeepAwakeRequest>,
    ) -> Result<Response<SetKeepAwakeResponse>, Status> {
        let (source, mode) = request
            .into_inner()
            .decode_setting()
            .map_err(|_| invalid_argument("keep_awake"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_keep_awake::execute(
            set_keep_awake::SetKeepAwake { source, mode },
            &mut connection,
        )
        .await
        .map_err(|error| unexpected_settings_status("saving sleep setting failed", &error))?;
        self.state
            .committed_changes
            .publish(CommittedChange::SystemSettings);
        Ok(Response::new(SetKeepAwakeResponse {}))
    }

    async fn enable_autostart(
        &self,
        _request: Request<EnableAutostartRequest>,
    ) -> Result<Response<EnableAutostartResponse>, Status> {
        self.set_autostart(true).await?;
        Ok(Response::new(EnableAutostartResponse {}))
    }

    async fn disable_autostart(
        &self,
        _request: Request<DisableAutostartRequest>,
    ) -> Result<Response<DisableAutostartResponse>, Status> {
        self.set_autostart(false).await?;
        Ok(Response::new(DisableAutostartResponse {}))
    }
}

fn get_system_settings_status(error: &GetSystemSettingsError) -> Status {
    unexpected_settings_status("reading system settings failed", error)
}

fn set_terminal_shell_lifecycle_status(error: &SetTerminalShellLifecycleError) -> Status {
    match error {
        SetTerminalShellLifecycleError::UnsupportedHost { .. } => logged_status(
            "saving terminal shell lifecycle failed",
            error,
            Code::FailedPrecondition,
            "the terminal multiplexer is unavailable on this host",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
        SetTerminalShellLifecycleError::Unexpected(_) => {
            unexpected_settings_status("saving terminal shell lifecycle failed", error)
        }
    }
}

fn set_file_icon_theme_status(error: &SetFileIconThemeError) -> Status {
    unexpected_settings_status("saving file icon theme failed", error)
}

fn set_terminal_tab_title_mode_status(error: &SetTerminalTabTitleModeError) -> Status {
    unexpected_settings_status("saving terminal tab title mode failed", error)
}

fn set_autostart_status(error: &SetAutostartError) -> Status {
    match error {
        SetAutostartError::Unavailable(_) => logged_status(
            "changing native autostart failed",
            error,
            Code::Unavailable,
            "native autostart is unavailable",
            error_detail(ErrorReason::AutostartUnavailable),
        ),
        SetAutostartError::Unexpected(_) | SetAutostartError::Inconsistent { .. } => {
            unexpected_settings_status("saving autostart failed", error)
        }
    }
}

fn unexpected_settings_status(context: &str, error: &impl std::fmt::Display) -> Status {
    logged_status(
        context,
        error,
        Code::Internal,
        "system settings are unavailable",
        error_detail(ErrorReason::Unexpected),
    )
}
