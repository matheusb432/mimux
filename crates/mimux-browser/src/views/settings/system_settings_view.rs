use leptos::prelude::*;
use leptos_i18n::{Locale as _, t_string};
use mimux_client::MimuxClient;
use mimux_i18n::{
    APPLICATION_LANGUAGE_OPTIONS, ApplicationLanguageContext, ApplicationLanguageSelection,
    use_i18n,
};
use mimux_models::{
    FileIconTheme, TerminalMultiplexer, TerminalShellLifecycle, TerminalTabTitleMode,
};
use mimux_ui_contracts::test_ids;

use super::system_settings_tour;
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        error::{log_error, log_warning},
        theme::{
            application_theme_context::ThemeContext,
            application_theme_palette::{ApplicationThemeId, BUILTINS},
        },
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            card::Card,
            eyebrow::Eyebrow,
            field_label::FieldLabel,
            list_item_text::ListItemText,
            loading_ping::LoadingPing,
            note::Note,
            radio_indicator::RadioIndicator,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            select::{Select, SelectOption},
            settings_row::{SettingsRow, SettingsRowPresentation},
            toggle::Toggle,
        },
    },
    views::settings::{
        network_saving_preference::NetworkSavingPreference,
        push_device::{self, PushDeviceError, PushDeviceState},
        system_settings::{
            SystemSettingsContext, set_autostart, set_file_icon_theme,
            set_terminal_shell_lifecycle, set_terminal_tab_title_mode,
        },
        workspace_rail_storage::WorkspaceRailPreference,
        workspace_resume_preference::WorkspaceResumePreference,
    },
};

const BROWSER_LANGUAGE_VALUE: &str = "browser";

mod file_sort_setting;

#[component]
fn ApplicationThemeSetting() -> impl IntoView {
    let i18n = use_i18n();
    let theme = expect_context::<ThemeContext>();
    let active = move || theme.name.get();
    let rows = BUILTINS
        .iter()
        .map(|option| {
            let (id, label) = (option.id, option.label);
            let selected = Signal::derive(move || active() == id);
            view! {
                <SettingsRow
                    role="radio"
                    aria_checked=selected
                    on_click=Callback::new(move |()| theme.set_name.set(id))
                >
                    // Resolve the preview against its own theme rather than the active theme.
                    <span data-theme=id.as_str() aria-hidden="true" class="settings-theme-preview">
                        <span class="settings-theme-preview-text">"Aa"</span>
                        <span class="settings-theme-preview-accent"></span>
                    </span>
                    <ListItemText>
                        <span>{label}</span>
                        <span>
                            {move || {
                                if id == ApplicationThemeId::Paper {
                                    t_string!(i18n, system_settings.theme_light)
                                } else {
                                    t_string!(i18n, system_settings.theme_dark)
                                }
                            }}
                        </span>
                    </ListItemText>
                    <RadioIndicator active=selected />
                </SettingsRow>
            }
        })
        .collect_view();

    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.appearance_theme)}</Eyebrow>
        <Card
            role="radiogroup"
            aria_label=Signal::derive(move || {
                t_string!(i18n, system_settings.application_theme).to_owned()
            })
        >
            {rows}
        </Card>
    }
}

#[component]
fn ApplicationLanguageSetting() -> impl IntoView {
    let i18n = use_i18n();
    let language = expect_context::<ApplicationLanguageContext>();
    let toasts = expect_context::<ToastContext>();
    let options = Memo::new(move |_| {
        let mut options = vec![SelectOption::new(
            BROWSER_LANGUAGE_VALUE,
            t_string!(i18n, system_settings.language_browser),
            false,
        )];
        options.extend(APPLICATION_LANGUAGE_OPTIONS.iter().map(|option| {
            SelectOption::new(option.locale().as_str(), option.native_name(), false)
        }));
        options
    });
    let selected_value = Signal::derive(move || {
        match language.selection() {
            ApplicationLanguageSelection::Browser => BROWSER_LANGUAGE_VALUE,
            ApplicationLanguageSelection::Explicit(locale) => locale.as_str(),
        }
        .to_owned()
    });

    view! {
        <Card>
            <SettingsRow>
                <div class="settings-language-field">
                    <FieldLabel
                        for_id="application-language"
                        label=Signal::derive(move || {
                            t_string!(i18n, system_settings.language_label).to_owned()
                        })
                    />
                    <Select
                        id="application-language"
                        test_id=test_ids::APPLICATION_LANGUAGE.value()
                        options=options.into()
                        selected_value
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.language_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let next_selection = if value == BROWSER_LANGUAGE_VALUE {
                                Some(ApplicationLanguageSelection::Browser)
                            } else {
                                APPLICATION_LANGUAGE_OPTIONS
                                    .iter()
                                    .find(|option| option.locale().as_str() == value)
                                    .map(|option| {
                                        ApplicationLanguageSelection::Explicit(option.locale())
                                    })
                            };
                            let Some(next_selection) = next_selection else {
                                return;
                            };
                            if let Err(error) = language.select(next_selection) {
                                log_warning("persisting application language", error);
                                let warning = t_string!(
                                    i18n,
                                    system_settings.language_persistence_failed
                                );
                                toasts.warning(warning);
                            }
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || language.selection() == ApplicationLanguageSelection::Browser>
            <Note>
                {move || {
                    let locale = i18n.get_locale();
                    let language_name = APPLICATION_LANGUAGE_OPTIONS
                        .iter()
                        .find(|option| option.locale() == locale)
                        .map_or_else(
                            || locale.as_str().to_owned(),
                            |option| option.native_name().to_owned(),
                        );
                    t_string!(
                        i18n,
                        system_settings.language_current,
                        language_name = language_name.as_str()
                    )
                        .to_owned()
                }}
            </Note>
        </Show>
        <Show when=move || language.persistence_unavailable()>
            <p class="settings-language-warning" role="status" aria-live="polite">
                {move || {
                    t_string!(i18n, system_settings.language_persistence_failed).to_owned()
                }}
            </p>
        </Show>
    }
}

#[component]
fn WorkspaceResumeSetting() -> impl IntoView {
    let i18n = use_i18n();
    let resume_preference = expect_context::<WorkspaceResumePreference>();
    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.startup)}</Eyebrow>
        <Card>
            <SettingsRow>
                <div class="settings-toggle-field">
                    <FieldLabel
                        for_id="resume-last-session-on-startup"
                        label=Signal::derive(move || {
                            t_string!(i18n, system_settings.resume_last_session_label).to_owned()
                        })
                        hint=Signal::derive(move || {
                            t_string!(i18n, system_settings.resume_last_session_hint).to_owned()
                        })
                    />
                    <Toggle
                        id="resume-last-session-on-startup"
                        checked=resume_preference.resume_last_session_on_startup
                        aria_label=t_string!(i18n, system_settings.resume_last_session_label)
                        test_id=test_ids::RESUME_LAST_SESSION_TOGGLE.value()
                        on_change=resume_preference.set_resume_last_session_on_startup
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || resume_preference.persistence_failed.get()>
            <Note>
                {move || t_string!(i18n, system_settings.resume_last_session_persistence_failed)}
            </Note>
        </Show>
    }
}

#[component]
fn NetworkSavingSetting() -> impl IntoView {
    let i18n = use_i18n();
    let preference = expect_context::<NetworkSavingPreference>();
    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.network)}</Eyebrow>
        <Card>
            <SettingsRow>
                <div class="settings-toggle-field">
                    <FieldLabel
                        for_id="network-saving"
                        label=Signal::derive(move || {
                            t_string!(i18n, system_settings.network_saving_label).to_owned()
                        })
                        hint=Signal::derive(move || {
                            t_string!(i18n, system_settings.network_saving_hint).to_owned()
                        })
                    />
                    <Toggle
                        id="network-saving"
                        checked=preference.enabled
                        aria_label=t_string!(i18n, system_settings.network_saving_label)
                        test_id=test_ids::NETWORK_SAVING_TOGGLE.value()
                        on_change=preference.set_enabled
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || preference.persistence_failed.get()>
            <Note>
                {move || t_string!(i18n, system_settings.network_saving_persistence_failed)}
            </Note>
        </Show>
    }
}

#[component]
fn AutostartSetting(state: SystemSettingsContext) -> impl IntoView {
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
                state.refresh();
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
                state.refresh();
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
        <Eyebrow>{move || t_string!(i18n, system_settings.startup)}</Eyebrow>
        <Card>
            <SettingsRow presentation=SettingsRowPresentation::Field>
                <FieldLabel
                    for_id="autostart"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.autostart_label).to_owned()
                    })
                    hint=Signal::derive(move || {
                        t_string!(i18n, system_settings.autostart_hint).to_owned()
                    })
                />
                <div class="settings-choice-field">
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
        <Note>{move || t_string!(i18n, system_settings.autostart_note)}</Note>
    }
}

#[component]
fn FileIconThemeSetting(state: SystemSettingsContext) -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let save = Action::new_local(move |theme: &FileIconTheme| {
        let grpc_client = grpc_client.clone();
        let theme = *theme;
        async move { set_file_icon_theme(&grpc_client, theme).await }
    });
    Effect::new(move |_| {
        let Some(result) = save.value().get() else {
            return;
        };
        match result {
            Ok(_) => {
                state.refresh();
                toasts.success(t_string!(i18n, system_settings.file_icon_theme_saved));
            }
            Err(error) => {
                log_error("saving file icon theme", error);
                toasts.error(t_string!(i18n, system_settings.file_icon_theme_save_failed));
                state.refresh();
            }
        }
    });
    let options = Memo::new(move |_| {
        vec![
            SelectOption::new(
                FileIconTheme::CatppuccinLatte.as_str(),
                t_string!(i18n, system_settings.file_icon_theme_catppuccin_latte),
                false,
            ),
            SelectOption::new(
                FileIconTheme::CatppuccinMacchiato.as_str(),
                t_string!(i18n, system_settings.file_icon_theme_catppuccin_macchiato),
                false,
            ),
            SelectOption::new(
                FileIconTheme::Material.as_str(),
                t_string!(i18n, system_settings.file_icon_theme_material),
                false,
            ),
        ]
    });
    let selected_value = Signal::derive(move || {
        state
            .snapshot
            .get()
            .map_or(FileIconTheme::default(), |settings| {
                settings.file_icon_theme
            })
            .as_str()
            .to_owned()
    });
    let disabled = Signal::derive(move || state.snapshot.get().is_none() || save.pending().get());

    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.file_viewer)}</Eyebrow>
        <Card>
            <SettingsRow presentation=SettingsRowPresentation::Field>
                <FieldLabel
                    for_id="file-icon-theme"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_icon_theme_label).to_owned()
                    })
                    hint=Signal::derive(move || {
                        t_string!(i18n, system_settings.file_icon_theme_hint).to_owned()
                    })
                />
                <div class="settings-choice-field">
                    <Select
                        id="file-icon-theme"
                        test_id=test_ids::FILE_ICON_THEME.value()
                        options=options.into()
                        selected_value
                        disabled
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.file_icon_theme_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let Ok(theme) = FileIconTheme::try_from(value.as_str()) else {
                                return;
                            };
                            save.dispatch_local(theme);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
    }
}

#[component]
fn TerminalTabTitleModeSetting(state: SystemSettingsContext) -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let save = Action::new_local(move |mode: &TerminalTabTitleMode| {
        let grpc_client = grpc_client.clone();
        let mode = *mode;
        async move { set_terminal_tab_title_mode(&grpc_client, mode).await }
    });
    Effect::new(move |_| {
        let Some(result) = save.value().get() else {
            return;
        };
        match result {
            Ok(_) => {
                state.refresh();
                toasts.success(t_string!(i18n, system_settings.terminal_tab_title_saved));
            }
            Err(error) => {
                log_error("saving terminal tab title mode", error);
                toasts.error(t_string!(
                    i18n,
                    system_settings.terminal_tab_title_save_failed
                ));
                state.refresh();
            }
        }
    });
    let options = Memo::new(move |_| {
        TerminalTabTitleMode::ALL
            .map(|mode| {
                let label = match mode {
                    TerminalTabTitleMode::Name => {
                        t_string!(i18n, system_settings.terminal_tab_title_name)
                    }
                    TerminalTabTitleMode::Terminal => {
                        t_string!(i18n, system_settings.terminal_tab_title_terminal)
                    }
                    TerminalTabTitleMode::NameAndTerminal => {
                        t_string!(i18n, system_settings.terminal_tab_title_name_and_terminal)
                    }
                };
                SelectOption::new(mode.as_str(), label, false)
            })
            .to_vec()
    });
    let selected_value =
        Signal::derive(move || state.terminal_tab_title_mode().get().as_str().to_owned());
    let disabled = Signal::derive(move || state.snapshot.get().is_none() || save.pending().get());

    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.terminal_tabs)}</Eyebrow>
        <Card>
            <SettingsRow presentation=SettingsRowPresentation::Field>
                <FieldLabel
                    for_id="terminal-tab-title-mode"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.terminal_tab_title_label).to_owned()
                    })
                    hint=Signal::derive(move || {
                        t_string!(i18n, system_settings.terminal_tab_title_hint).to_owned()
                    })
                />
                <div class="settings-choice-field">
                    <Select
                        id="terminal-tab-title-mode"
                        test_id=test_ids::TERMINAL_TAB_TITLE_MODE.value()
                        options=options.into()
                        selected_value
                        disabled
                        aria_label=Signal::derive(move || {
                            t_string!(i18n, system_settings.terminal_tab_title_select).to_owned()
                        })
                        on_change=Callback::new(move |value: String| {
                            let Ok(mode) = TerminalTabTitleMode::try_from(value.as_str()) else {
                                return;
                            };
                            save.dispatch_local(mode);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
    }
}

#[component]
fn TerminalShellLifecycleSetting(state: SystemSettingsContext) -> impl IntoView {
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
            Ok(_) => {
                state.refresh();
                toasts.success(t_string!(i18n, system_settings.shell_lifecycle_saved));
            }
            Err(error) => {
                log_error("saving terminal shell lifecycle", error);
                toasts.error(t_string!(i18n, system_settings.shell_lifecycle_save_failed));
                state.refresh();
            }
        }
    });
    let options = Memo::new(move |_| {
        TerminalShellLifecycle::ALL
            .map(|lifecycle| {
                let label = match lifecycle {
                    TerminalShellLifecycle::Shell => {
                        t_string!(i18n, system_settings.shell_lifecycle_shell)
                    }
                    TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux) => {
                        t_string!(i18n, system_settings.shell_lifecycle_tmux)
                    }
                    TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore) => {
                        t_string!(i18n, system_settings.shell_lifecycle_herdr_core)
                    }
                };
                SelectOption::new(lifecycle.as_str(), label, false)
            })
            .to_vec()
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
        <Eyebrow>{move || t_string!(i18n, system_settings.shell_lifecycle)}</Eyebrow>
        <Card attr:data-tour=system_settings_tour::SHELL_LIFECYCLE_ANCHOR.value()>
            <SettingsRow presentation=SettingsRowPresentation::Field>
                <FieldLabel
                    for_id="terminal-shell-lifecycle"
                    label=Signal::derive(move || {
                        t_string!(i18n, system_settings.shell_lifecycle_label).to_owned()
                    })
                    hint=Signal::derive(move || {
                        t_string!(i18n, system_settings.shell_lifecycle_hint).to_owned()
                    })
                />
                <div class="settings-choice-field">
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
fn SystemSettingsNote(state: SystemSettingsContext) -> impl IntoView {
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
            view! { <LoadingPing label=t_string!(i18n, system_settings.loading) /> }.into_any()
        }
    }
}

#[component]
fn PushDeviceSetting() -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let state = LocalResource::new(push_device::current_state);
    let change = Action::new_local(move |enabled: &bool| {
        let grpc_client = grpc_client.clone();
        let enabled = *enabled;
        async move {
            if enabled {
                push_device::enable(&grpc_client).await
            } else {
                push_device::disable(&grpc_client).await
            }
            .map(|()| enabled)
        }
    });
    Effect::new(move |_| {
        let Some(result) = change.value().get() else {
            return;
        };
        match result {
            Ok(enabled) => {
                let message = if enabled {
                    t_string!(i18n, system_settings.push_device_enabled_saved)
                } else {
                    t_string!(i18n, system_settings.push_device_disabled_saved)
                };
                toasts.success(message);
            }
            Err(PushDeviceError::PermissionDenied) => {
                toasts.warning(t_string!(i18n, system_settings.push_device_denied));
            }
            Err(PushDeviceError::Unsupported) => {
                toasts.warning(t_string!(i18n, system_settings.push_device_unsupported));
            }
            Err(error) => {
                log_error("changing device push notifications", error);
                toasts.error(t_string!(i18n, system_settings.push_device_save_failed));
            }
        }
        state.refetch();
    });
    let subscribed = Signal::derive(move || state.get() == Some(PushDeviceState::Subscribed));
    let unavailable_message = Signal::derive(move || match state.get() {
        Some(PushDeviceState::Unsupported) => {
            Some(t_string!(i18n, system_settings.push_device_unsupported).to_owned())
        }
        Some(PushDeviceState::PermissionDenied) => {
            Some(t_string!(i18n, system_settings.push_device_denied).to_owned())
        }
        _ => None,
    });
    let disabled = Signal::derive(move || {
        !matches!(
            state.get(),
            Some(PushDeviceState::Subscribed | PushDeviceState::Unsubscribed)
        ) || change.pending().get()
    });

    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.notifications)}</Eyebrow>
        <Card attr:data-tour=system_settings_tour::NOTIFICATIONS_ANCHOR.value()>
            <SettingsRow>
                <div class="settings-toggle-field">
                    <FieldLabel
                        for_id="push-device"
                        label=Signal::derive(move || {
                            t_string!(i18n, system_settings.push_device_label).to_owned()
                        })
                        hint=Signal::derive(move || {
                            t_string!(i18n, system_settings.push_device_hint).to_owned()
                        })
                    />
                    <Toggle
                        id="push-device"
                        checked=subscribed
                        disabled=disabled
                        aria_busy=change.pending()
                        aria_label=t_string!(i18n, system_settings.push_device_toggle)
                        test_id=test_ids::PUSH_DEVICE_TOGGLE.value()
                        on_change=Callback::new(move |enabled| {
                            change.dispatch_local(enabled);
                        })
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || unavailable_message.get().is_some()>
            <Note>{move || unavailable_message.get().unwrap_or_default()}</Note>
        </Show>
        <Note>{move || t_string!(i18n, system_settings.push_device_note)}</Note>
    }
}

#[component]
fn WorkspaceRailSetting() -> impl IntoView {
    let i18n = use_i18n();
    let preference = expect_context::<WorkspaceRailPreference>();

    view! {
        <Eyebrow>{move || t_string!(i18n, system_settings.workspace_navigation)}</Eyebrow>
        <Card attr:data-tour=system_settings_tour::WORKSPACE_ANCHOR.value()>
            <SettingsRow>
                <div class="settings-toggle-field">
                    <FieldLabel
                        for_id="workspace-rail-preview"
                        label=Signal::derive(move || {
                            t_string!(i18n, system_settings.workspace_rail_preview_label).to_owned()
                        })
                        hint=Signal::derive(move || {
                            t_string!(i18n, system_settings.workspace_rail_preview_hint).to_owned()
                        })
                    />
                    <Toggle
                        id="workspace-rail-preview"
                        checked=preference.swipe_preview_enabled
                        aria_label=t_string!(i18n, system_settings.workspace_rail_preview_label)
                        test_id=test_ids::WORKSPACE_RAIL_PREVIEW_TOGGLE.value()
                        on_change=preference.set_swipe_preview_enabled
                    />
                </div>
            </SettingsRow>
        </Card>
        <Show when=move || preference.persistence_failed.get()>
            <Note>
                {move || t_string!(i18n, system_settings.workspace_rail_preview_persistence_failed)}
            </Note>
        </Show>
    }
}

#[component]
pub(crate) fn SystemSettingsView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let state = expect_context::<SystemSettingsContext>();

    view! {
        <Screen>
            <AppBar
                title=Signal::derive(move || t_string!(i18n, system_settings.title).to_owned())
                back_label=Signal::derive(move || t_string!(i18n, common.settings).to_owned())
                on_back=Callback::new(move |()| app_navigation.settings.application())
                guide=system_settings_tour::SYSTEM_SETTINGS_TOUR
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <section aria-labelledby="device-settings-heading" class="settings-device-section">
                    <h2
                        id="device-settings-heading"
                        class="settings-device-heading"
                        data-tour=system_settings_tour::DEVICE_ANCHOR.value()
                    >
                        {move || t_string!(i18n, system_settings.scope_device)}
                    </h2>
                    <Note>{move || t_string!(i18n, system_settings.scope_device_hint)}</Note>
                    <ApplicationThemeSetting />
                    <ApplicationLanguageSetting />
                    <WorkspaceRailSetting />
                    <WorkspaceResumeSetting />
                    <NetworkSavingSetting />
                    <PushDeviceSetting />
                    <Eyebrow>{move || t_string!(i18n, system_settings.file_viewer)}</Eyebrow>
                    <file_sort_setting::FileSortSetting />
                </section>
                <section
                    aria-labelledby="computer-settings-heading"
                    class="settings-server-section"
                >
                    <h2
                        id="computer-settings-heading"
                        class="settings-server-heading"
                        data-tour=system_settings_tour::COMPUTER_ANCHOR.value()
                    >
                        {move || t_string!(i18n, system_settings.scope_computer)}
                    </h2>
                    <Note>{move || t_string!(i18n, system_settings.scope_computer_hint)}</Note>
                    <AutostartSetting state />
                    <FileIconThemeSetting state />
                    <TerminalTabTitleModeSetting state />
                    <TerminalShellLifecycleSetting state />
                    <SystemSettingsNote state />
                </section>
            </ScreenBody>
        </Screen>
    }
}
