use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{profile_picker_project_count, set_active_profile_error_message, use_i18n};
use mimux_models::{Profile, ProfileId};
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            disclosure::{use_disclosure_with_initial, use_presence},
            lucide_icon::LucideIcon,
            skeleton::Skeleton,
        },
    },
    views::profiles::{
        api::{
            query::{
                ActiveProfileMemo, ProfilesResource, active_profile_id, use_get_active_profile,
                use_list_profiles,
            },
            set_active_profile::use_set_active_profile,
        },
        create_profile_dialog::CreateProfileDialog,
        profile_appearance::{ProfileAppearanceMark, ProfileAppearancePresentation},
    },
};

const PROFILE_RADIO_GROUP_NAME: &str = "terminal-active-profile";

fn switcher_visible(profiles: &[Profile]) -> bool {
    !profiles.is_empty()
}

fn selected_profile_name(
    profiles_resource: ProfilesResource,
    selected_profile_id: Memo<Option<ProfileId>>,
) -> Memo<Option<String>> {
    Memo::new(move |_| {
        let selected_profile_id = selected_profile_id.get()?;
        profiles_resource.with(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| {
                    profiles
                        .iter()
                        .find(|profile| profile.id() == selected_profile_id)
                })
                .map(|profile| profile.name().to_string())
        })
    })
}

/// Switches the global active profile from the terminal picker app bar.
#[component]
pub(in crate::views::terminal) fn ProfileSwitcher() -> impl IntoView {
    let i18n = use_i18n();
    let profiles_resource = use_list_profiles();
    let active_profile_resource = use_get_active_profile();
    let pending_profile_id = RwSignal::new(None::<ProfileId>);
    let toasts = expect_context::<ToastContext>();
    let set_active_profile = use_set_active_profile(move |result| {
        pending_profile_id.set(None);
        if let Err(error) = result {
            toasts.error(report_request_error(
                "setting the active profile from the terminal picker failed",
                i18n.get_locale_untracked(),
                &error,
                set_active_profile_error_message,
            ));
        }
    });
    let pending = Signal::derive(move || pending_profile_id.get().is_some());
    let confirmed_profile_id = Memo::new(move |_| active_profile_id(active_profile_resource));
    let selected_profile_id = Memo::new(move |_| {
        pending_profile_id
            .get()
            .or_else(|| confirmed_profile_id.get())
    });
    let selected_profile_name = selected_profile_name(profiles_resource, confirmed_profile_id);
    let trigger_aria_label = Signal::derive(move || {
        selected_profile_name.get().map_or_else(
            || t_string!(i18n, terminal.choose_active_profile).to_owned(),
            |profile_name| {
                td_string!(
                    i18n.get_locale(),
                    terminal.switch_active_profile,
                    profile_name = profile_name.as_str()
                )
            },
        )
    });
    let visible = Signal::derive(move || {
        let profiles = profiles_resource.get();
        let active_profile = active_profile_resource.get();
        match (profiles, active_profile) {
            (Some(Ok(profiles)), Some(Ok(_))) => switcher_visible(&profiles),
            _ => false,
        }
    });
    let select_profile = Callback::new(move |profile_id: ProfileId| {
        if pending_profile_id.get_untracked().is_some()
            || confirmed_profile_id.get_untracked() == Some(profile_id)
        {
            return;
        }
        pending_profile_id.set(Some(profile_id));
        set_active_profile.dispatch_local(profile_id);
    });

    view! {
        <Show when=move || visible.get() fallback=ProfileSwitcherPlaceholder>
            <ProfileSwitcherDropdown
                profiles_resource
                active_profile_resource
                pending
                selected_profile_id
                trigger_aria_label
                on_select=select_profile
            />
        </Show>
    }
}

/// Holds the profile name's place while the profiles load.
#[component]
fn ProfileSwitcherPlaceholder() -> impl IntoView {
    view! {
        <div class="terminal-profile-switcher" aria-busy="true">
            <span class="ui-page-title-text terminal-profile-trigger">
                <Skeleton width="8rem" />
            </span>
        </div>
    }
}

#[component]
fn ProfileSwitcherDropdown(
    profiles_resource: ProfilesResource,
    active_profile_resource: ActiveProfileMemo,
    pending: Signal<bool>,
    selected_profile_id: Memo<Option<ProfileId>>,
    trigger_aria_label: Signal<String>,
    on_select: Callback<ProfileId>,
) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let menu_open = move || disclosure.is_open();
    let menu_present = use_presence(menu_open);
    let create_open = RwSignal::new(false);
    let navigation = use_app_navigation();
    let title = Signal::derive(move || {
        active_profile_resource
            .get()
            .and_then(Result::ok)
            .flatten()
            .map_or_else(
                || t_string!(i18n, workspace.projects).to_owned(),
                |profile| profile.name().to_string(),
            )
    });
    let select = Callback::new(move |profile_id| {
        disclosure.close_and_focus_trigger();
        on_select.run(profile_id);
    });
    view! {
        <div
            class="terminal-profile-switcher"
            node_ref=disclosure.container_ref()
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <h1 class="ui-page-title-text" aria-label=move || title.get()>
                <button
                    node_ref=disclosure.trigger_ref()
                    type="button"
                    class="terminal-profile-trigger"
                    data-tour=super::super::home_tour::PROFILE_ANCHOR.value()
                    data-testid=test_ids::TERMINAL_PROFILE_SWITCHER.value()
                    aria-label=move || trigger_aria_label.get()
                    aria-expanded=move || disclosure.is_open().to_string()
                    aria-busy=move || pending.get().to_string()
                    aria-disabled=move || pending.get().to_string()
                    on:click=move |_| {
                        if !pending.get_untracked() {
                            disclosure.toggle();
                        }
                    }
                >
                    <span class="terminal-profile-title">{move || title.get()}</span>
                    <LucideIcon icon=icondata::LuChevronDown size=18 />
                </button>
            </h1>
            <Show when=move || menu_present.get()>
                <div inert=move || !menu_open() class="ui-icon-dropdown-menu terminal-profile-menu">
                    <div role="radiogroup" aria-label=move || t_string!(i18n, profile_picker.title)>
                        <For
                            each=move || {
                                profiles_resource.get().and_then(Result::ok).unwrap_or_default()
                            }
                            key=|profile| (profile.id(), profile.appearance())
                            let:profile
                        >
                            <ProfileSwitcherOption
                                profile
                                selected_profile_id=selected_profile_id.into()
                                pending
                                on_select=select
                            />
                        </For>
                    </div>
                    <button
                        type="button"
                        class="terminal-profile-option terminal-profile-manage"
                        data-testid=test_ids::PROFILE_CREATE_TRIGGER.value()
                        on:click=move |_| {
                            disclosure.close();
                            create_open.set(true);
                        }
                    >
                        <LucideIcon icon=icondata::LuPlus size=20 />
                        <span>{t_string!(i18n, profile_create.title)}</span>
                    </button>
                </div>
            </Show>
            <CreateProfileDialog
                open=create_open
                trigger_test_id=test_ids::TERMINAL_PROFILE_SWITCHER.value()
                on_created=Callback::new(move |id| navigation.settings.profile(id))
            />
        </div>
    }
}

#[component]
fn ProfileSwitcherOption(
    profile: Profile,
    selected_profile_id: Signal<Option<ProfileId>>,
    pending: Signal<bool>,
    on_select: Callback<ProfileId>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile_id = profile.id();
    let appearance = profile.appearance();
    let profile_name = profile.name().to_string();
    let profile_name_label = profile_name.clone();
    let project_count_value = profile.projects().len();
    let project_count = profile_picker_project_count(i18n.get_locale(), project_count_value);
    let checked = Signal::derive(move || selected_profile_id.get() == Some(profile_id));

    view! {
        <label
            class="terminal-profile-option"
            data-selected=move || checked.get().to_string()
            data-project-count=project_count_value.to_string()
        >
            <input
                type="radio"
                name=PROFILE_RADIO_GROUP_NAME
                value=profile_id.to_string()
                class="terminal-profile-radio"
                aria-label=profile_name_label
                prop:checked=move || checked.get()
                prop:disabled=move || pending.get()
                on:change=move |event| {
                    if event_target_checked(&event) {
                        on_select.run(profile_id);
                    }
                }
            />
            <ProfileAppearanceMark appearance presentation=ProfileAppearancePresentation::Glyph />
            <span class="terminal-profile-description">
                <span class="terminal-profile-name">{profile_name}</span>
                <span class="terminal-profile-project-count">{project_count}</span>
            </span>
            <span
                class="terminal-profile-check"
                data-selected=move || checked.get().to_string()
                aria-hidden="true"
            >
                <LucideIcon icon=icondata::LuCheck size=18 />
            </span>
        </label>
    }
}
