//! Global settings shared by every profile and browser client.

use mimux_client::{MimuxClient, request};
use mimux_models::TerminalShellLifecycle;
use mimux_wire::{
    decode_terminal_shell_lifecycle,
    v1::{
        DisableAutostartRequest, EnableAutostartRequest, GetSystemSettingsRequest,
        SetTerminalShellLifecycleRequest,
    },
};

use crate::shared::grpc::RequestError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SystemSettingsSnapshot {
    pub(crate) configured_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) autostart_enabled: bool,
}

pub(crate) async fn set_autostart(
    grpc_client: &MimuxClient,
    enabled: bool,
) -> Result<(), RequestError> {
    let mut client = grpc_client.system_settings();
    if enabled {
        client
            .enable_autostart(request(EnableAutostartRequest {}))
            .await?;
    } else {
        client
            .disable_autostart(request(DisableAutostartRequest {}))
            .await?;
    }
    Ok(())
}

pub(crate) async fn get_system_settings(
    grpc_client: &MimuxClient,
) -> Result<SystemSettingsSnapshot, RequestError> {
    let response = grpc_client
        .system_settings()
        .get_system_settings(request(GetSystemSettingsRequest {}))
        .await?
        .into_inner();
    decode_settings(response.settings)
}

pub(crate) async fn set_terminal_shell_lifecycle(
    grpc_client: &MimuxClient,
    terminal_shell_lifecycle: TerminalShellLifecycle,
) -> Result<SystemSettingsSnapshot, RequestError> {
    let response = grpc_client
        .system_settings()
        .set_terminal_shell_lifecycle(request(SetTerminalShellLifecycleRequest {
            terminal_shell_lifecycle: i32::from(mimux_wire::v1::TerminalShellLifecycle::from(
                terminal_shell_lifecycle,
            )),
        }))
        .await?
        .into_inner();
    decode_settings(response.settings)
}

fn decode_settings(
    settings: Option<mimux_wire::v1::SystemSettings>,
) -> Result<SystemSettingsSnapshot, RequestError> {
    let settings = settings.ok_or(RequestError::InvalidResponse)?;
    Ok(SystemSettingsSnapshot {
        configured_terminal_shell_lifecycle: decode_terminal_shell_lifecycle(
            settings.configured_terminal_shell_lifecycle,
        )
        .map_err(|_| RequestError::InvalidResponse)?,
        active_terminal_shell_lifecycle: decode_terminal_shell_lifecycle(
            settings.active_terminal_shell_lifecycle,
        )
        .map_err(|_| RequestError::InvalidResponse)?,
        autostart_enabled: settings.autostart_enabled,
    })
}
