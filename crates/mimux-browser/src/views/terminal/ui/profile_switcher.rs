use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{profile_overview_project_count, set_active_profile_error_message, use_i18n};
use mimux_models::{Profile, ProfileId};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            icon_button::IconButtonShape, icon_dropdown::IconDropdown,
            list_item_text::ListItemText, radio::Radio,
        },
    },
    views::profiles::{
        api::{
            query::{
                ActiveProfileResource, ProfilesResource, active_profile_id, use_get_active_profile,
                use_list_profiles,
            },
            set_active_profile::use_set_active_profile,
        },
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
        <Show when=move || visible.get()>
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

#[component]
fn ProfileSwitcherDropdown(
    profiles_resource: ProfilesResource,
    active_profile_resource: ActiveProfileResource,
    pending: Signal<bool>,
    selected_profile_id: Memo<Option<ProfileId>>,
    trigger_aria_label: Signal<String>,
    on_select: Callback<ProfileId>,
) -> impl IntoView {
    let i18n = use_i18n();
    let appearance = Memo::new(move |_| {
        active_profile_resource.with(|result| {
            result
                .as_ref()?
                .as_ref()
                .ok()?
                .as_ref()
                .map(Profile::appearance)
        })
    });
    view! {
        <IconDropdown
            icon=icondata::LuUserRound
            trigger_shape=IconButtonShape::RoundedSquare
            trigger_color=Signal::derive(move || {
                appearance.get().map(|appearance| appearance.color().rgb())
            })
            trigger_icon=ViewFn::from(move || {
                move || {
                    appearance
                        .get()
                        .map_or_else(
                            || {
                                view! {
                                    <crate::shared::ui::lucide_icon::LucideIcon
                                        icon=icondata::LuUserRound
                                        size=24
                                    />
                                }
                                    .into_any()
                            },
                            |appearance| {
                                view! {
                                    <ProfileAppearanceMark
                                        appearance
                                        presentation=ProfileAppearancePresentation::Glyph
                                    />
                                }
                                    .into_any()
                            },
                        )
                }
            })
            aria_label=trigger_aria_label
            trigger_test_id=test_ids::TERMINAL_PROFILE_SWITCHER.value()
            dismiss_on_change=true
            pending
        >
            <div
                class="flex flex-col gap-1.5 p-2.5"
                role="radiogroup"
                aria-label=move || t_string!(i18n, profile_overview.title)
            >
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
                        on_select
                    />
                </For>
            </div>
        </IconDropdown>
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
    let project_count = profile_overview_project_count(i18n.get_locale(), profile.projects().len());
    let checked = Signal::derive(move || selected_profile_id.get() == Some(profile_id));

    view! {
        <Radio
            name=PROFILE_RADIO_GROUP_NAME
            value=profile_id.to_string()
            checked
            disabled=pending
            aria_label=profile_name_label
            on_change=Callback::new(move |()| on_select.run(profile_id))
        >
            <ProfileAppearanceMark appearance />
            <ListItemText>
                <span>{profile_name}</span>
                <span>{project_count}</span>
            </ListItemText>
        </Radio>
    }
}
