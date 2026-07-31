//! Files options menu and disclosure behavior.

use leptos::{html, prelude::*};
use leptos_use::on_click_outside;
use models::ProfileName;

use super::super::{FileAccessScope, FilesNavigation, active_file_access_scope};
use crate::{
    entities::profiles::{SetProfileFileAccess, use_get_profiles, use_set_profile_file_access},
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{HeaderIconButton, LucideIcon, RadioIndicator},
    },
};

#[component]
pub(in crate::pages::files) fn FilesOptionsMenu() -> impl IntoView {
    let open = RwSignal::new(false);
    let container = NodeRef::<html::Div>::new();
    let trigger = NodeRef::<html::Button>::new();
    let navigation = use_context::<FilesNavigation>().expect("FilesNavigation ctx");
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
    let _ = on_click_outside(container, move |_| open.set(false));

    view! {
        <div
            node_ref=container
            class="relative"
            on:keydown=move |event| {
                if event.key() == "Escape" && open.get_untracked() {
                    event.prevent_default();
                    event.stop_propagation();
                    open.set(false);
                    if let Some(trigger) = trigger.get() {
                        let _ = trigger.focus();
                    }
                }
            }
        >
            <HeaderIconButton
                node_ref=trigger
                aria_label="Files options"
                aria_controls="files-options-menu"
                aria_expanded=Signal::derive(move || open.get())
                on_click=Callback::new(move |()| open.update(|is_open| *is_open = !*is_open))
            >
                <LucideIcon icon=icondata::LuEllipsisVertical size=22 />
            </HeaderIconButton>
            {move || {
                if open.get() {
                    view! {
                        <div
                            id="files-options-menu"
                            class="absolute right-0 top-[calc(100%+6px)] z-20 min-w-52 overflow-hidden rounded-lg border border-line bg-surface shadow-[0_12px_28px_rgba(0,0,0,0.35)]"
                        >
                            <FileAccessButton
                                set_file_access=set_file_access
                                pending_profile_name
                                active=active
                                all_files_enabled=all_files_enabled
                                update_pending=update_pending.into()
                                active_update_pending=active_update_pending
                            />
                            <button
                                type="button"
                                class="block w-full bg-transparent border-0 text-left text-text [font:inherit] text-[13px] font-semibold py-2.5 px-3.5 cursor-pointer hover:bg-surface2"
                                on:click=move |_| {
                                    open.set(false);
                                    navigation.open_settings();
                                }
                            >
                                "Settings"
                            </button>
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
    view! {
        <button
            type="button"
            class="flex w-full items-center gap-3 bg-transparent border-0 border-b border-line text-left text-text [font:inherit] py-2.5 px-3.5 cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
            aria-label=move || {
                active
                    .with(|active| {
                        active
                            .as_ref()
                            .map(|scope| {
                                format!("Allow all files for {}", scope.profile_name())
                            })
                    })
                    .unwrap_or_else(|| "Allow all files".to_string())
            }
            aria-pressed=move || all_files_enabled.get().to_string()
            aria-busy=move || active_update_pending.get().to_string()
            disabled=move || active.with(Option::is_none) || update_pending.get()
            on:click=move |_| {
                if let Some(scope) = active.get_untracked() {
                    let profile_name = scope.profile_name_owned();
                    pending_profile_name.set(Some(profile_name.clone()));
                    set_file_access
                        .dispatch_local(SetProfileFileAccess {
                            profile_name,
                            all_files_enabled: !scope.all_files_enabled(),
                        });
                }
            }
        >
            <span class="flex-1 flex flex-col gap-0.5 text-[14.5px] font-semibold">
                "All files"
                <span class="text-[11px] font-normal text-faint">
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
            </span>
            <RadioIndicator active=all_files_enabled />
        </button>
    }
}
