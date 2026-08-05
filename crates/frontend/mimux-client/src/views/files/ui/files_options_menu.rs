//! Files options menu and disclosure behavior.

use leptos::prelude::*;
use mimux_models::ProfileName;
use mimux_ui_contracts::{element_ids, test_ids};

use super::super::{FileAccessScope, active_file_access_scope};
use crate::{
    app::use_app_navigation,
    entities::profiles::{SetProfileFileAccess, use_get_profiles, use_set_profile_file_access},
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{
            HeaderIconButton, ListItemText, ListItemTextPresentation, LucideIcon, RadioIndicator,
            SettingsRow, SettingsRowPresentation, use_disclosure,
        },
    },
};

#[component]
pub(in crate::views::files) fn FilesOptionsMenu() -> impl IntoView {
    let disclosure = use_disclosure();
    let app_navigation = use_app_navigation();
    let profiles_query = use_get_profiles();
    let active = Signal::derive(move || {
        profiles_query.with(|profiles_result| match profiles_result {
            Some(Ok(profiles)) => active_file_access_scope(Some(profiles)),
            None | Some(Err(_)) => None,
        })
    });
    let all_files_enabled = all_files_enabled(active);
    let pending_profile_name = RwSignal::new(None::<ProfileName>);
    let toasts = expect_context::<ToastContext>();
    let set_file_access = use_set_profile_file_access(move |result: Result<(), ClientApiError>| {
        let profile_name = pending_profile_name.try_get_untracked().flatten();
        let _ = pending_profile_name.try_set(None);
        match result {
            Ok(()) => {
                if let Some(profile_name) = profile_name {
                    toasts.success(format!(
                        "Updated file access for \"{}\"",
                        profile_name.as_str()
                    ));
                }
            }
            Err(error) => toasts.error(error.to_string()),
        }
    });
    let update_pending = set_file_access.pending();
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
                aria_label="Files options"
                aria_controls=element_ids::FILES_OPTIONS_MENU
                aria_expanded=Signal::derive(move || disclosure.is_open())
                on_click=Callback::new(move |()| disclosure.toggle())
            >
                <LucideIcon icon=icondata::LuEllipsisVertical size=22 />
            </HeaderIconButton>
            {move || {
                if disclosure.is_open() {
                    view! {
                        <div
                            id=element_ids::FILES_OPTIONS_MENU
                            data-testid=test_ids::FILES_OPTIONS_MENU.value()
                            class="absolute right-0 top-[calc(100%+6px)] z-(--z-popover) min-w-52 overflow-hidden rounded-lg border border-line bg-surface shadow-popover"
                        >
                            <FileAccessButton
                                set_file_access=set_file_access
                                pending_profile_name
                                active=active
                                all_files_enabled=all_files_enabled
                                update_pending=update_pending.into()
                                active_update_pending=active_update_pending
                            />
                            <SettingsRow
                                presentation=SettingsRowPresentation::CompactMenu
                                on_click=Callback::new(move |()| {
                                    disclosure.close();
                                    app_navigation.files.settings();
                                })
                            >
                                <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                                    <span>"Settings"</span>
                                </ListItemText>
                            </SettingsRow>
                        </div>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </div>
    }
}

fn all_files_enabled(active: Signal<Option<FileAccessScope>>) -> Signal<bool> {
    Signal::derive(move || {
        active.with(|scope| {
            scope
                .as_ref()
                .is_some_and(FileAccessScope::all_files_enabled)
        })
    })
}

#[component]
fn FileAccessButton(
    set_file_access: Action<SetProfileFileAccess, ()>,
    pending_profile_name: RwSignal<Option<ProfileName>>,
    active: Signal<Option<FileAccessScope>>,
    all_files_enabled: Signal<bool>,
    update_pending: Signal<bool>,
    active_update_pending: Signal<bool>,
) -> impl IntoView {
    let aria_label = Signal::derive(move || {
        Some(
            active
                .with(|active| {
                    active
                        .as_ref()
                        .map(|scope| format!("Allow all files for {}", scope.profile_name()))
                })
                .unwrap_or_else(|| "Allow all files".to_string()),
        )
    });

    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            aria_label=aria_label
            aria_pressed=all_files_enabled
            aria_busy=active_update_pending
            disabled=move || active.with(Option::is_none) || update_pending.get()
            on_click=Callback::new(move |()| {
                if let Some(scope) = active.get_untracked() {
                    let profile_name = scope.profile_name_owned();
                    pending_profile_name.set(Some(profile_name.clone()));
                    set_file_access
                        .dispatch_local(SetProfileFileAccess {
                            profile_name,
                            all_files_enabled: !scope.all_files_enabled(),
                        });
                }
            })
        >
            <ListItemText presentation=ListItemTextPresentation::CompactMenu>
                <span>"All files"</span>
                <span>
                    {move || {
                        active
                            .with(|active| {
                                active
                                    .as_ref()
                                    .map_or_else(
                                        || "No active profile".to_string(),
                                        |scope| scope.profile_name().to_string(),
                                    )
                            })
                    }}
                </span>
            </ListItemText>
            <RadioIndicator active=all_files_enabled />
        </SettingsRow>
    }
}
