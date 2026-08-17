//! Files options menu and disclosure behavior.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, set_profile_file_filter_error_message, use_i18n};
use mimux_models::{ProfileFileFilter, ProfileName};
use mimux_ui_contracts::{element_ids, test_ids};

use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::api::{
        query::use_get_profiles,
        set_profile_file_filter::{
            SetProfileFileFilter, SetProfileFileFilterRequestError, use_set_profile_file_filter,
        },
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        toast::toast_context::ToastContext,
        ui::{
            disclosure::use_disclosure,
            header_icon_button::HeaderIconButton,
            list_item_text::{ListItemText, ListItemTextPresentation},
            lucide_icon::LucideIcon,
            radio_indicator::RadioIndicator,
            settings_row::{SettingsRow, SettingsRowPresentation},
        },
    },
    views::files::files_view_state::{ActiveProfileFileFilter, active_profile_file_filter},
};

#[component]
pub(in crate::views::files) fn FilesOptionsMenu(
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure();
    close_when_disabled(disabled, move || disclosure.close());
    let app_navigation = use_app_navigation();
    let profiles_query = use_get_profiles();
    let active = Signal::derive(move || {
        profiles_query.with(|profiles_result| match profiles_result {
            Some(Ok(profiles)) => active_profile_file_filter(Some(profiles)),
            None | Some(Err(_)) => None,
        })
    });
    let all_files_selected = all_files_selected(active);
    let pending_profile_name = RwSignal::new(None::<ProfileName>);
    let toasts = expect_context::<ToastContext>();
    let set_file_filter = use_set_profile_file_filter(
        move |result: Result<(), SetProfileFileFilterRequestError>| {
            let profile_name = pending_profile_name.try_get_untracked().flatten();
            let _ = pending_profile_name.try_set(None);
            match result {
                Ok(()) => {
                    if let Some(profile_name) = profile_name {
                        toasts.success(td_string!(
                            i18n.get_locale_untracked(),
                            files_options.file_filter_updated,
                            profile_name = profile_name.as_str()
                        ));
                    }
                }
                Err(error) => {
                    log_request_error("updating the profile file filter from Files failed", &error);
                    toasts.error(set_profile_file_filter_request_error_message(
                        i18n.get_locale_untracked(),
                        &error,
                    ));
                }
            }
        },
    );
    let update_pending = set_file_filter.pending();
    let active_update_pending = Signal::derive(move || {
        let pending_profile_name = pending_profile_name.get();
        active.with(|scope| {
            scope
                .as_ref()
                .zip(pending_profile_name.as_ref())
                .is_some_and(|(scope, pending)| scope.profile_name() == pending.as_str())
        })
    });
    view! {
        <div
            node_ref=disclosure.container_ref()
            class="relative"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <HeaderIconButton
                node_ref=disclosure.trigger_ref()
                aria_label=t_string!(i18n, files_options.options)
                aria_controls=element_ids::FILES_OPTIONS_MENU
                aria_expanded=Signal::derive(move || disclosure.is_open())
                disabled
                on_click=Callback::new(move |()| disclosure.toggle())
            >
                <LucideIcon icon=icondata::LuEllipsisVertical size=22 />
            </HeaderIconButton>
            <Show when=move || disclosure.is_open()>
                <div
                    id=element_ids::FILES_OPTIONS_MENU
                    data-testid=test_ids::FILES_OPTIONS_MENU.value()
                    class="absolute right-0 top-full mt-1.5 z-(--z-popover) min-w-52 overflow-hidden rounded-lg border border-line bg-surface shadow-popover"
                >
                    <FileFilterButton
                        set_file_filter=set_file_filter
                        pending_profile_name
                        active=active
                        all_files_selected=all_files_selected
                        update_pending=update_pending.into()
                        active_update_pending=active_update_pending
                        on_select=Callback::new(move |()| disclosure.close())
                    />
                    <SettingsRow
                        presentation=SettingsRowPresentation::CompactMenu
                        on_click=Callback::new(move |()| {
                            disclosure.close();
                            app_navigation.files.settings();
                        })
                    >
                        <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                            <span>{move || t_string!(i18n, common.settings)}</span>
                        </ListItemText>
                    </SettingsRow>
                </div>
            </Show>
        </div>
    }
}

fn close_when_disabled(disabled: Signal<bool>, close: impl Fn() + 'static) {
    Effect::new(move |_| {
        if disabled.get() {
            close();
        }
    });
}

fn all_files_selected(active: Signal<Option<ActiveProfileFileFilter>>) -> Signal<bool> {
    Signal::derive(move || {
        active.with(|scope| {
            scope
                .as_ref()
                .is_some_and(|active| active.file_filter() == ProfileFileFilter::AllFiles)
        })
    })
}

#[component]
fn FileFilterButton(
    set_file_filter: Action<SetProfileFileFilter, ()>,
    pending_profile_name: RwSignal<Option<ProfileName>>,
    active: Signal<Option<ActiveProfileFileFilter>>,
    all_files_selected: Signal<bool>,
    update_pending: Signal<bool>,
    active_update_pending: Signal<bool>,
    on_select: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let aria_label = Signal::derive(move || {
        Some(
            active
                .with(|active| {
                    active.as_ref().map(|scope| {
                        td_string!(
                            i18n.get_locale(),
                            files_options.show_all_files_for,
                            profile_name = scope.profile_name()
                        )
                    })
                })
                .unwrap_or_else(|| t_string!(i18n, files_options.show_all_files).to_owned()),
        )
    });

    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            aria_label=aria_label
            aria_pressed=all_files_selected
            aria_busy=active_update_pending
            disabled=move || active.with(Option::is_none) || update_pending.get()
            on_click=Callback::new(move |()| {
                if let Some(scope) = active.get_untracked() {
                    let profile_name = scope.profile_name_owned();
                    pending_profile_name.set(Some(profile_name.clone()));
                    let file_filter = match scope.file_filter() {
                        ProfileFileFilter::ProfileProjects => ProfileFileFilter::AllFiles,
                        ProfileFileFilter::AllFiles => ProfileFileFilter::ProfileProjects,
                    };
                    on_select.run(());
                    set_file_filter
                        .dispatch_local(SetProfileFileFilter {
                            profile_name,
                            file_filter,
                        });
                }
            })
        >
            <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                <span>{move || t_string!(i18n, files_options.all_files)}</span>
                <span>
                    {move || {
                        active
                            .with(|active| {
                                active
                                    .as_ref()
                                    .map_or_else(
                                        || {
                                            t_string!(i18n, files_options.no_active_profile).to_owned()
                                        },
                                        |scope| scope.profile_name().to_string(),
                                    )
                            })
                    }}
                </span>
            </ListItemText>
            <RadioIndicator active=all_files_selected />
        </SettingsRow>
    }
}

fn set_profile_file_filter_request_error_message(
    locale: Locale,
    error: &SetProfileFileFilterRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => set_profile_file_filter_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let message = match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request)
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout),
        ClientApiError::Transport => td_string!(locale, errors.client.transport),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response)
        }
    };
    message.to_owned()
}
