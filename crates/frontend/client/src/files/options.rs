//! Files header options and disclosure behavior.

use leptos::{html, prelude::*};
use leptos_use::on_click_outside;

use super::active_file_access;
use crate::{
    app::{Route, open_settings},
    shared::ui::{HeaderIconButton, RadioIndicator},
    tab_profiles::TabProfilesCtx,
};

#[component]
pub(super) fn FilesOptionsMenu(
    nav: RwSignal<Route>,
    settings_return: RwSignal<Route>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let container = NodeRef::<html::Div>::new();
    let trigger = NodeRef::<html::Button>::new();
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let active = Signal::derive(move || {
        profiles
            .config
            .with(|config| active_file_access(config.as_ref()))
    });
    let all_files_enabled = Signal::derive(move || {
        active.with(|active| active.as_ref().is_some_and(|(_, value)| *value))
    });
    let update_pending =
        Signal::derive(move || profiles.file_access_update_profile.with(Option::is_some));
    let active_update_pending = Signal::derive(move || {
        let pending_profile = profiles.file_access_update_profile.get();
        active.with(|active| {
            active.as_ref().zip(pending_profile.as_ref()).is_some_and(
                |((active_profile, _), pending_profile)| active_profile == pending_profile,
            )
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
                <span class="text-[22px] leading-none">"\u{22EE}"</span>
            </HeaderIconButton>
            {move || {
                if open.get() {
                    view! {
                        <div
                            id="files-options-menu"
                            class="absolute right-0 top-[calc(100%+6px)] z-20 min-w-52 overflow-hidden rounded-lg border border-line bg-surface shadow-[0_12px_28px_rgba(0,0,0,0.35)]"
                        >
                            <FileAccessButton
                                profiles=profiles
                                active=active
                                all_files_enabled=all_files_enabled
                                update_pending=update_pending
                                active_update_pending=active_update_pending
                            />
                            <button
                                type="button"
                                class="block w-full bg-transparent border-0 text-left text-text [font:inherit] text-[13px] font-semibold py-2.5 px-3.5 cursor-pointer hover:bg-surface2"
                                on:click=move |_| {
                                    open.set(false);
                                    open_settings(nav, settings_return, Route::Files);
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

#[component]
fn FileAccessButton(
    profiles: TabProfilesCtx,
    active: Signal<Option<(String, bool)>>,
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
                        active.as_ref().map(|(name, _)| format!("Allow all files for {name}"))
                    })
                    .unwrap_or_else(|| "Allow all files".to_string())
            }
            aria-pressed=move || all_files_enabled.get().to_string()
            aria-busy=move || active_update_pending.get().to_string()
            disabled=move || active.with(Option::is_none) || update_pending.get()
            on:click=move |_| {
                if let Some((name, all_files_enabled)) = active.get_untracked() {
                    profiles.set_file_access.run((name, !all_files_enabled));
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
                                        |(name, _)| name.clone(),
                                    )
                            })
                    }}
                </span>
            </span>
            <RadioIndicator active=all_files_enabled />
        </button>
    }
}
