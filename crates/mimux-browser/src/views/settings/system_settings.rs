//! Global settings shared by every profile and browser client.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_models::{FileIconTheme, TerminalShellLifecycle, TerminalTabTitleMode};
use mimux_wire::{
    decode_file_icon_theme, decode_terminal_shell_lifecycle, decode_terminal_tab_title_mode,
    pb::{
        DisableAutostartRequest, EnableAutostartRequest, GetSystemSettingsRequest,
        SetFileIconThemeRequest, SetTerminalShellLifecycleRequest, SetTerminalTabTitleModeRequest,
        WatchSystemSettingsRequest, WatchSystemSettingsResponse,
    },
};

use crate::shared::{
    error::{log_error, log_warning},
    foreground::{ForegroundContext, ForegroundGeneration},
    grpc::RequestError,
    streaming::{
        Updates,
        held_feed::{FeedReceipt, HeldFeed},
    },
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 5_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SystemSettingsSnapshot {
    pub(crate) configured_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) autostart_enabled: bool,
    pub(crate) file_icon_theme: FileIconTheme,
    pub(crate) terminal_tab_title_mode: TerminalTabTitleMode,
}

#[derive(Clone, Copy)]
pub(crate) struct SystemSettingsContext {
    pub(crate) snapshot: Memo<Option<SystemSettingsSnapshot>>,
    pub(crate) load_failed: Memo<bool>,
    resource: LocalResource<(SettingsRead, Result<SystemSettingsSnapshot, RequestError>)>,
    state: RwSignal<SettingsState>,
    held: HeldFeed,
    terminal_tab_title_mode: Memo<TerminalTabTitleMode>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SettingsRead(u64);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct SettingsState {
    snapshot: Option<SystemSettingsSnapshot>,
    load_failed: bool,
    generation: u64,
    streaming: bool,
}

impl SettingsState {
    fn begin_read(&mut self) -> SettingsRead {
        self.generation = self.generation.wrapping_add(1);
        SettingsRead(self.generation)
    }

    fn finish_read(
        &mut self,
        read: SettingsRead,
        result: Result<SystemSettingsSnapshot, RequestError>,
    ) -> Result<(), RequestError> {
        if self.streaming || read.0 != self.generation {
            return Ok(());
        }
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.load_failed = false;
                Ok(())
            }
            Err(error) => {
                self.load_failed = true;
                Err(error)
            }
        }
    }

    fn receive(&mut self, snapshot: SystemSettingsSnapshot) {
        self.generation = self.generation.wrapping_add(1);
        self.streaming = true;
        self.snapshot = Some(snapshot);
        self.load_failed = false;
    }

    fn disconnect(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.streaming = false;
    }

    /// Trusts a reopened stream that answered that the settings held are still current.
    fn resume(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.streaming = true;
    }

    /// Stops trusting the stream without discarding a pending read, which a newer stream update
    /// still supersedes.
    fn stop_streaming(&mut self) {
        self.streaming = false;
    }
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

    /// Tabs show their names until the settings load.
    pub(crate) fn terminal_tab_title_mode(self) -> Memo<TerminalTabTitleMode> {
        self.terminal_tab_title_mode
    }

    pub(crate) fn refresh(self) {
        if !self.state.with_untracked(|state| state.streaming) {
            // The read replaces the settings the stream sent.
            self.held.forget();
            self.resource.refetch();
        }
    }

    fn disconnect(self) {
        self.state.update(SettingsState::disconnect);
        self.refresh();
    }

    fn stop_streaming(self) {
        self.state.update(SettingsState::stop_streaming);
    }
}

pub(crate) fn provide_system_settings(grpc_client: &MimuxClient) -> SystemSettingsContext {
    let state = RwSignal::new(SettingsState::default());
    let snapshot = Memo::new(move |_| state.with(|state| state.snapshot));
    let load_failed = Memo::new(move |_| state.with(|state| state.load_failed));
    let resource_client = grpc_client.clone();
    let resource = LocalResource::new(move || {
        let read = state.write().begin_read();
        let grpc_client = resource_client.clone();
        async move { (read, get_system_settings(&grpc_client).await) }
    });
    let context = SystemSettingsContext {
        snapshot,
        load_failed,
        resource,
        state,
        held: HeldFeed::new(),
        terminal_tab_title_mode: Memo::new(move |_| {
            snapshot
                .with(|settings| settings.map(|settings| settings.terminal_tab_title_mode))
                .unwrap_or_default()
        }),
    };
    Effect::new(move |_| {
        if let Some((read, result)) = resource.get()
            && let Some(Err(error)) = state.try_update(|state| state.finish_read(read, result))
        {
            log_error("loading global system settings", error);
        }
    });
    follow_settings_changes(grpc_client.clone(), context);
    provide_context(context);
    context
}

/// Applies changes saved by any client while the page is visible. Returning to the page reopens
/// the stream, whose first update covers changes made while it was hidden.
fn follow_settings_changes(grpc_client: MimuxClient, context: SystemSettingsContext) {
    let foreground = expect_context::<ForegroundContext>();
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        context.stop_streaming();
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            spawn_local(async move {
                let _ = Abortable::new(watch_settings(grpc_client, context), registration).await;
            });
        }
        generation
    });
    on_cleanup(move || abort_stream(abort_handle));
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn watch_settings(grpc_client: MimuxClient, context: SystemSettingsContext) {
    let mut backoff = crate::shared::streaming::reconnect_backoff::ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    let mut fallback_read_requested = false;
    loop {
        let updates = Updates::<WatchSystemSettingsResponse>::open(
            grpc_client.clone(),
            mimux_wire::pb::stream_open::Request::SystemSettings(WatchSystemSettingsRequest {
                held_fingerprint: context.held.request(&grpc_client),
            }),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                let opened_at = crate::shared::foreground::now_ms();
                consume_settings_updates(updates, context).await;
                context.disconnect();
                fallback_read_requested = true;
                Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning(
                    "opening system settings stream failed",
                    RequestError::from(error),
                );
                // A page without streams, such as one on plain LAN HTTP, reads once per return.
                if !fallback_read_requested {
                    context.refresh();
                    fallback_read_requested = true;
                }
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_settings_updates(
    mut updates: Updates<WatchSystemSettingsResponse>,
    context: SystemSettingsContext,
) {
    let gateway = updates.gateway().clone();
    loop {
        match updates.update().await {
            Ok(Some(update)) => {
                let unchanged = update.message.unchanged;
                let FeedReceipt::Apply(update) = context.held.receive(&gateway, update, unchanged)
                else {
                    context.state.update(SettingsState::resume);
                    continue;
                };
                match decode_settings(update.settings) {
                    Ok(settings) => context.state.update(|state| state.receive(settings)),
                    Err(error) => {
                        log_error("decoding system settings update failed", error);
                        return;
                    }
                }
            }
            Ok(None) => return,
            Err(error) => {
                log_warning("system settings stream failed", RequestError::from(error));
                return;
            }
        }
    }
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

pub(crate) async fn set_terminal_tab_title_mode(
    grpc_client: &MimuxClient,
    terminal_tab_title_mode: TerminalTabTitleMode,
) -> Result<SystemSettingsSnapshot, RequestError> {
    let response = grpc_client
        .system_settings()
        .set_terminal_tab_title_mode(request(SetTerminalTabTitleModeRequest {
            terminal_tab_title_mode: i32::from(mimux_wire::pb::TerminalTabTitleMode::from(
                terminal_tab_title_mode,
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
        terminal_tab_title_mode: decode_terminal_tab_title_mode(settings.terminal_tab_title_mode)
            .map_err(|_| RequestError::InvalidResponse)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(autostart_enabled: bool) -> SystemSettingsSnapshot {
        SystemSettingsSnapshot {
            configured_terminal_shell_lifecycle: TerminalShellLifecycle::Shell,
            active_terminal_shell_lifecycle: TerminalShellLifecycle::Shell,
            autostart_enabled,
            file_icon_theme: FileIconTheme::default(),
            terminal_tab_title_mode: TerminalTabTitleMode::default(),
        }
    }

    #[test]
    fn subscription_supersedes_delayed_http_success_and_failure() {
        for result in [Ok(snapshot(false)), Err(RequestError::Transport)] {
            let mut state = SettingsState::default();
            let initial = state.begin_read();
            state.receive(snapshot(true));

            assert_eq!(state.finish_read(initial, result), Ok(()));
            assert_eq!(state.snapshot, Some(snapshot(true)));
            assert!(!state.load_failed);
        }
    }

    #[test]
    fn disconnected_subscription_accepts_fresh_reads_only() {
        let mut state = SettingsState::default();
        let initial = state.begin_read();
        state.receive(snapshot(true));
        state.disconnect();

        assert_eq!(state.finish_read(initial, Ok(snapshot(false))), Ok(()));
        assert_eq!(state.snapshot, Some(snapshot(true)));
        let refresh = state.begin_read();
        assert_eq!(state.finish_read(refresh, Ok(snapshot(false))), Ok(()));
        assert_eq!(state.snapshot, Some(snapshot(false)));
    }

    #[test]
    fn stopping_the_stream_keeps_a_pending_read_until_an_update_supersedes_it() {
        let mut state = SettingsState::default();
        let launch = state.begin_read();
        state.stop_streaming();

        assert_eq!(state.finish_read(launch, Ok(snapshot(false))), Ok(()));
        assert_eq!(state.snapshot, Some(snapshot(false)));

        let delayed = state.begin_read();
        state.stop_streaming();
        state.receive(snapshot(true));
        assert_eq!(state.finish_read(delayed, Ok(snapshot(false))), Ok(()));
        assert_eq!(state.snapshot, Some(snapshot(true)));
    }

    #[test]
    fn latest_fallback_read_wins_and_reconnection_clears_failure() {
        let mut state = SettingsState::default();
        let older = state.begin_read();
        let latest = state.begin_read();
        assert_eq!(
            state.finish_read(latest, Err(RequestError::Transport)),
            Err(RequestError::Transport)
        );
        assert!(state.load_failed);
        assert_eq!(state.finish_read(older, Ok(snapshot(false))), Ok(()));
        assert_eq!(state.snapshot, None);
        state.receive(snapshot(true));
        assert!(!state.load_failed);
        assert_eq!(state.snapshot, Some(snapshot(true)));
    }
}
