//! Files options menu and disclosure behavior.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, set_profile_file_filter_error_message, use_i18n};
use mimux_models::{ProfileFileFilter, ProfileName};
use mimux_ui_contracts::{element_ids, test_ids};

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            dialog::{DialogModal, DialogRoot},
            disclosure::{use_disclosure_with_initial, use_presence},
            header_icon_button::HeaderIconButton,
            list_item_text::{ListItemText, ListItemTextPresentation},
            lucide_icon::LucideIcon,
            radio_indicator::RadioIndicator,
            settings_row::{SettingsRow, SettingsRowPresentation},
        },
    },
    views::{
        files::{
            files_view_state::{
                ActiveProfileFileFilter, FilesViewState, active_profile_file_filter,
            },
            ui::file_sort_dialog::FileSortDialog,
        },
        profiles::{
            api::{
                query::use_get_active_profile,
                set_profile_file_filter::{SetProfileFileFilter, use_set_profile_file_filter},
            },
            profile_appearance::ProfileAppearanceMark,
        },
    },
};

fn report_set_file_filter_result(
    result: Result<(), crate::shared::grpc::RequestError>,
    profile_name: Option<ProfileName>,
    toasts: ToastContext,
    locale: Locale,
) {
    match result {
        Ok(()) => {
            if let Some(profile_name) = profile_name {
                toasts.success(td_string!(
                    locale,
                    files_options.file_filter_updated,
                    profile_name = profile_name.as_str()
                ));
            }
        }
        Err(error) => toasts.error(report_request_error(
            "updating the profile file filter from Files failed",
            locale,
            &error,
            set_profile_file_filter_error_message,
        )),
    }
}

#[component]
pub(in crate::views::files) fn FilesOptionsMenu(
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let menu_open = move || disclosure.is_open();
    let menu_present = use_presence(menu_open);
    let help_open = RwSignal::new(false);
    let sort_open = RwSignal::new(false);
    let close_options = Callback::new(move |()| disclosure.close_and_focus_trigger());
    close_when_disabled(disabled, move || disclosure.close());
    let app_navigation = use_app_navigation();
    let active_profile_query = use_get_active_profile();
    let active = Signal::derive(move || {
        active_profile_query.with(|profile_result| match profile_result {
            Some(Ok(profile)) => active_profile_file_filter(profile.as_ref()),
            None | Some(Err(_)) => None,
        })
    });
    let appearance = Signal::derive(move || {
        active_profile_query.with(|result| {
            result
                .as_ref()?
                .as_ref()
                .ok()?
                .as_ref()
                .map(mimux_models::Profile::appearance)
        })
    });
    let all_files_selected = all_files_selected(active);
    let pending_profile_name = RwSignal::new(None::<ProfileName>);
    let toasts = expect_context::<ToastContext>();
    let set_file_filter = use_set_profile_file_filter(move |result| {
        let profile_name = pending_profile_name.try_get_untracked().flatten();
        let _ = pending_profile_name.try_set(None);
        report_set_file_filter_result(result, profile_name, toasts, i18n.get_locale_untracked());
    });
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
            class="files-options"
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
            <Show when=move || menu_present.get()>
                <div
                    inert=move || !menu_open()
                    id=element_ids::FILES_OPTIONS_MENU
                    data-testid=test_ids::FILES_OPTIONS_MENU.value()
                    class="files-options-menu"
                >
                    <FileFilterButton
                        appearance
                        set_file_filter=set_file_filter
                        pending_profile_name
                        active=active
                        all_files_selected=all_files_selected
                        update_pending=update_pending.into()
                        active_update_pending=active_update_pending
                        on_select=Callback::new(move |()| disclosure.close())
                    />
                    <HiddenFilesButton on_select=close_options />
                    <FilesSortMenuItem open=sort_open on_select=close_options />
                    <FilesHelpMenuItem on_select=Callback::new(move |()| {
                        close_options.run(());
                        help_open.set(true);
                    }) />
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
        <FilesHelpDialog open=help_open />
        <FileSortDialog open=sort_open on_close=Some(close_options) />
    }
}

#[component]
fn FilesSortMenuItem(open: RwSignal<bool>, on_select: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            on_click=Callback::new(move |()| {
                on_select.run(());
                open.set(true);
            })
        >
            <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                <span>{move || t_string!(i18n, system_settings.file_sort_label)}</span>
            </ListItemText>
        </SettingsRow>
    }
}

#[component]
fn FilesHelpMenuItem(on_select: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <SettingsRow presentation=SettingsRowPresentation::CompactMenu on_click=on_select>
            <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                <span>{move || t_string!(i18n, files.about)}</span>
            </ListItemText>
        </SettingsRow>
    }
}

#[component]
fn FilesHelpDialog(open: RwSignal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <DialogRoot open>
            <DialogModal
                title=t_string!(i18n, files.about)
                description=t_string!(i18n, files.help)
                close_label=t_string!(i18n, common.close)
            >
                <span></span>
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn HiddenFilesButton(on_select: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let show_hidden_files = Signal::derive(move || files_state.show_hidden_files());
    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            aria_pressed=show_hidden_files
            on_click=Callback::new(move |()| {
                files_state.toggle_hidden_files();
                on_select.run(());
            })
        >
            <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                <span>{move || t_string!(i18n, files_options.show_hidden_files)}</span>
            </ListItemText>
            <RadioIndicator active=show_hidden_files />
        </SettingsRow>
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
    appearance: Signal<Option<mimux_models::profiles::appearance::ProfileAppearance>>,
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
                    let profile_id = scope.profile_id();
                    pending_profile_name.set(Some(profile_name.clone()));
                    let file_filter = match scope.file_filter() {
                        ProfileFileFilter::ProfileProjects => ProfileFileFilter::AllFiles,
                        ProfileFileFilter::AllFiles => ProfileFileFilter::ProfileProjects,
                    };
                    on_select.run(());
                    set_file_filter
                        .dispatch_local(SetProfileFileFilter {
                            profile_id,
                            file_filter,
                        });
                }
            })
        >
            {move || {
                appearance.get().map(|appearance| view! { <ProfileAppearanceMark appearance /> })
            }}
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
