use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::TerminalShellLifecycle;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::system_settings::{
        SystemSettingsSnapshot, get_system_settings, set_autostart, set_terminal_shell_lifecycle,
    },
    shared::{
        error::log_error,
        grpc::RequestError,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            card::Card,
            eyebrow::Eyebrow,
            field_label::FieldLabel,
            note::Note,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            select::{Select, SelectOption},
            settings_row::SettingsRow,
        },
    },
};

#[derive(Clone, Copy)]
struct SystemSettingsState {
    snapshot: RwSignal<Option<SystemSettingsSnapshot>>,
    load_failed: RwSignal<bool>,
    resource: LocalResource<Result<SystemSettingsSnapshot, RequestError>>,
}

fn load_system_settings(grpc_client: &MimuxClient) -> SystemSettingsState {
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
    SystemSettingsState {
        snapshot,
        load_failed,
        resource,
    }
}

#[component]
fn AutostartSetting(state: SystemSettingsState) -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let save = Action::new_local(move |enabled: &bool| {
        let grpc_client = grpc_client.clone();
        let enabled = *enabled;
        async move { set_autostart(&grpc_client, enabled).await.map(|()| enabled) }
    });
    Effect::new(move |_| {
        let Some(result) = save.value().get() else {
            return;
        };
        match result {
            Ok(enabled) => {
                state.snapshot.update(|snapshot| {
                    if let Some(snapshot) = snapshot {
                        snapshot.autostart_enabled = enabled;
                    }
                });
                let message = if enabled {
                    t_string!(i18n, system_settings.autostart_enabled_saved)
                } else {
                    t_string!(i18n, system_settings.autostart_disabled_saved)
                };
                toasts.success(message);
            }
            Err(error) => {
                log_error("saving autostart", error);
                toasts.error(t_string!(i18n, system_settings.autostart_save_failed));
                state.resource.refetch();
            }
        }
    });
    let options = Memo::new(move |_| {
        vec![
            SelectOption::new(
                "disabled",
                t_string!(i18n, system_settings.autostart_disabled),
                false,
            ),
            SelectOption::new(
                "enabled",
                t_string!(i18n, system_settings.autostart_enabled),
                false,
            ),
        ]
    });
    let selected_value = Signal::derive(move || {
        if state
            .snapshot
            .get()
            .is_some_and(|settings| settings.autostart_enabled)
        {
            "enabled"
        } else {
            "disabled"
        }
        .to_owned()
    });
    let disabled = Signal::derive(move || state.snapshot.get().is_none() || save.pending().get());

    view! {
        <Eyebrow>{t_string!(i18n, system_settings.startup)}</Eyebrow>
        <Card>
            <SettingsRow>
                <FieldLabel
                    for_id="autostart"
                    label=t_string!(i18n, system_settings.autostart_label)
                    hint=t_string!(i18n, system_settings.autostart_hint)
                />
                <div class="w-36 flex-none">
                    <Select
                        id="autostart"
                        test_id=test_ids::AUTOSTART.value()
                        options=options.into()
                        selected_value
                        disabled
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.autostart_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let enabled = match value.as_str() {
                                "enabled" => true,
                                "disabled" => false,
                                _ => return,
                            };
                            save.dispatch_local(enabled);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
        <Note>{t_string!(i18n, system_settings.autostart_note)}</Note>
    }
}

#[component]
fn TerminalShellLifecycleSetting(state: SystemSettingsState) -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let save = Action::new_local(move |lifecycle: &TerminalShellLifecycle| {
        let grpc_client = grpc_client.clone();
        let lifecycle = *lifecycle;
        async move { set_terminal_shell_lifecycle(&grpc_client, lifecycle).await }
    });
    Effect::new(move |_| {
        let Some(result) = save.value().get() else {
            return;
        };
        match result {
            Ok(snapshot) => {
                state.snapshot.set(Some(snapshot));
                toasts.success(t_string!(i18n, system_settings.shell_lifecycle_saved));
            }
            Err(error) => {
                log_error("saving terminal shell lifecycle", error);
                toasts.error(t_string!(i18n, system_settings.shell_lifecycle_save_failed));
                state.resource.refetch();
            }
        }
    });
    let options = Memo::new(move |_| {
        vec![
            SelectOption::new(
                TerminalShellLifecycle::Shell.as_str(),
                t_string!(i18n, system_settings.shell_lifecycle_shell),
                false,
            ),
            SelectOption::new(
                TerminalShellLifecycle::Tmux.as_str(),
                t_string!(i18n, system_settings.shell_lifecycle_tmux),
                false,
            ),
        ]
    });
    let selected_value = Signal::derive(move || {
        state
            .snapshot
            .get()
            .map_or(TerminalShellLifecycle::Shell, |settings| {
                settings.configured_terminal_shell_lifecycle
            })
            .as_str()
            .to_owned()
    });
    let disabled = Signal::derive(move || state.snapshot.get().is_none() || save.pending().get());

    view! {
        <Eyebrow>{t_string!(i18n, system_settings.shell_lifecycle)}</Eyebrow>
        <Card>
            <SettingsRow>
                <FieldLabel
                    for_id="terminal-shell-lifecycle"
                    label=t_string!(i18n, system_settings.shell_lifecycle_label)
                    hint=t_string!(i18n, system_settings.shell_lifecycle_hint)
                />
                <div class="w-44 flex-none">
                    <Select
                        id="terminal-shell-lifecycle"
                        test_id=test_ids::TERMINAL_SHELL_LIFECYCLE.value()
                        options=options.into()
                        selected_value
                        disabled
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.shell_lifecycle_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let Ok(lifecycle) = TerminalShellLifecycle::try_from(value.as_str())
                            else {
                                return;
                            };
                            save.dispatch_local(lifecycle);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
    }
}

#[component]
fn SystemSettingsNote(state: SystemSettingsState) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        if state.load_failed.get() {
            view! { <Note>{t_string!(i18n, system_settings.load_failed)}</Note> }.into_any()
        } else if let Some(snapshot) = state.snapshot.get() {
            let message = if snapshot.configured_terminal_shell_lifecycle
                != snapshot.active_terminal_shell_lifecycle
            {
                t_string!(i18n, system_settings.shell_lifecycle_restart_pending)
            } else if snapshot.active_terminal_shell_lifecycle == TerminalShellLifecycle::Shell {
                t_string!(i18n, system_settings.shell_lifecycle_shell_active)
            } else {
                t_string!(i18n, system_settings.shell_lifecycle_restart_hint)
            };
            view! { <Note>{message}</Note> }.into_any()
        } else {
            view! { <Note>{t_string!(i18n, system_settings.loading)}</Note> }.into_any()
        }
    }
}

#[component]
pub(crate) fn SystemSettingsView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let grpc_client = expect_context::<MimuxClient>();
    let state = load_system_settings(&grpc_client);

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, system_settings.title)
                back_label=t_string!(i18n, common.settings)
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <AutostartSetting state />
                <TerminalShellLifecycleSetting state />
                <SystemSettingsNote state />
            </ScreenBody>
        </Screen>
    }
}
