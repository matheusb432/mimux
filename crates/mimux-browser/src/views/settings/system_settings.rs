//! Global settings shared by every profile and browser client.

use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::{FileIconTheme, TerminalShellLifecycle};
use mimux_wire::{
    decode_file_icon_theme, decode_terminal_shell_lifecycle,
    pb::{
        DisableAutostartRequest, EnableAutostartRequest, GetSystemSettingsRequest,
        SetFileIconThemeRequest, SetTerminalShellLifecycleRequest,
    },
};

use crate::shared::{error::log_error, grpc::RequestError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SystemSettingsSnapshot {
    pub(crate) configured_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) autostart_enabled: bool,
    pub(crate) file_icon_theme: FileIconTheme,
}

#[derive(Clone, Copy)]
pub(crate) struct SystemSettingsContext {
    pub(crate) snapshot: RwSignal<Option<SystemSettingsSnapshot>>,
    pub(crate) load_failed: RwSignal<bool>,
    pub(crate) resource: LocalResource<Result<SystemSettingsSnapshot, RequestError>>,
}

impl SystemSettingsContext {
    pub(crate) fn file_icon_theme(self) -> Signal<Option<FileIconTheme>> {
        Signal::derive(move || {
            self.snapshot
                .get()
                .map(|settings| settings.file_icon_theme)
                .or_else(|| self.load_failed.get().then_some(FileIconTheme::default()))
        })
    }
}

pub(crate) fn provide_system_settings(grpc_client: &MimuxClient) -> SystemSettingsContext {
    let snapshot = RwSignal::new(None);
    let load_failed = RwSignal::new(false);
    let grpc_client = grpc_client.clone();
    let resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        async move { get_system_settings(&grpc_client).await }
    });
    Effect::new(move |_| match resource.get() {
        Some(Ok(settings)) => {
            snapshot.set(Some(settings));
            load_failed.set(false);
        }
        Some(Err(error)) => {
            log_error("loading global system settings", error);
            load_failed.set(true);
        }
        None => {}
    });
    let context = SystemSettingsContext {
        snapshot,
        load_failed,
        resource,
    };
    provide_context(context);
    context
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
            terminal_shell_lifecycle: i32::from(mimux_wire::pb::TerminalShellLifecycle::from(
                terminal_shell_lifecycle,
            )),
        }))
        .await?
        .into_inner();
    decode_settings(response.settings)
}

pub(crate) async fn set_file_icon_theme(
    grpc_client: &MimuxClient,
    file_icon_theme: FileIconTheme,
) -> Result<SystemSettingsSnapshot, RequestError> {
    let response = grpc_client
        .system_settings()
        .set_file_icon_theme(request(SetFileIconThemeRequest {
            file_icon_theme: i32::from(mimux_wire::pb::FileIconTheme::from(file_icon_theme)),
        }))
        .await?
        .into_inner();
    decode_settings(response.settings)
}

fn decode_settings(
    settings: Option<mimux_wire::pb::SystemSettings>,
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
        file_icon_theme: decode_file_icon_theme(settings.file_icon_theme)
            .map_err(|_| RequestError::InvalidResponse)?,
    })
}
