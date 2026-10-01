use mimux_application::system_settings::{
    get_system_settings::{self, GetSystemSettingsError},
    set_autostart::{self, SetAutostartError},
    set_file_icon_theme::{self, SetFileIconThemeError},
    set_terminal_shell_lifecycle::{self, SetTerminalShellLifecycleError},
};
use mimux_models::SystemSettings;
use mimux_wire::{
    decode_file_icon_theme, decode_terminal_shell_lifecycle,
    pb::{
        DisableAutostartRequest, DisableAutostartResponse, EnableAutostartRequest,
        EnableAutostartResponse, ErrorReason, GetSystemSettingsRequest, GetSystemSettingsResponse,
        SetFileIconThemeRequest, SetFileIconThemeResponse, SetTerminalShellLifecycleRequest,
        SetTerminalShellLifecycleResponse, system_settings_service_server::SystemSettingsService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct SystemSettingsApi {
    state: AppState,
}

impl SystemSettingsApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    fn response_settings(&self, settings: SystemSettings) -> mimux_wire::pb::SystemSettings {
        mimux_wire::pb::SystemSettings {
            configured_terminal_shell_lifecycle: i32::from(
                mimux_wire::pb::TerminalShellLifecycle::from(settings.terminal_shell_lifecycle()),
            ),
            active_terminal_shell_lifecycle: i32::from(
                mimux_wire::pb::TerminalShellLifecycle::from(
                    self.state.active_terminal_shell_lifecycle,
                ),
            ),
            autostart_enabled: settings.autostart_enabled(),
            file_icon_theme: i32::from(mimux_wire::pb::FileIconTheme::from(
                settings.file_icon_theme(),
            )),
        }
    }

    async fn set_autostart(&self, enabled: bool) -> Result<(), Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_autostart::execute(
            set_autostart::SetAutostart { enabled },
            &mut connection,
            &self.state.autostart,
        )
        .await
        .map_err(|error| set_autostart_status(&error))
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
            settings: Some(self.response_settings(settings)),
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
            settings: Some(self.response_settings(settings)),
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
            settings: Some(self.response_settings(settings)),
        }))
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
