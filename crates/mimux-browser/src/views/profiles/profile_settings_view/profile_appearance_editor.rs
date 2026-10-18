use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{update_profile_appearance_error_message, use_i18n};
use mimux_models::{
    Profile, ProfileId,
    profiles::appearance::{ProfileAppearance, ProfileIcon},
    rgb_color::{RgbColor, preset_color::PresetColor},
};
use mimux_ui_contracts::test_ids;
use mimux_wire::pb::ErrorReason;

use crate::{
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            color_picker::{ColorPicker, ColorPickerMode},
            icon_button::{IconButton, IconButtonVariant},
            icon_picker::{IconPicker, IconPickerOption},
            loading_ping::LoadingPing,
            lucide_icon::LucideIcon,
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::profiles::{
        api::{
            query::{
                ProfilesResource, invalidate_profile_queries, use_get_profile, use_list_profiles,
            },
            update_profile_appearance::{UpdateProfileAppearance, use_update_profile_appearance},
        },
        profile_appearance::{ProfileAppearanceMark, profile_icon_option},
    },
};

#[derive(Clone, Copy)]
pub(super) struct ProfileAppearanceEditorState {
    saved: RwSignal<Option<ProfileAppearance>>,
    draft: RwSignal<Option<ProfileAppearance>>,
    save: Action<UpdateProfileAppearance, ()>,
    conflict: Memo<Option<String>>,
    error: RwSignal<Option<RequestError>>,
}

impl ProfileAppearanceEditorState {
    pub(super) fn new(profile_id: ProfileId) -> Self {
        let saved = RwSignal::new(None);
        let draft = RwSignal::new(None::<ProfileAppearance>);
        let error = RwSignal::new(None);
        let i18n = use_i18n();
        let toasts = expect_context::<ToastContext>();
        let save = use_update_profile_appearance(move |appearance, result| match result {
            Ok(()) => {
                let _ = saved.try_set(Some(appearance));
                let _ = error.try_set(None);
                toasts.success(t_string!(i18n, profile_appearance.saved));
            }
            Err(failure) => {
                let _ = error.try_set(Some(failure));
            }
        });
        let profiles = use_list_profiles();
        let conflict = Memo::new(move |_| {
            let draft = draft.get()?;
            profiles.with(|result| {
                result
                    .as_ref()?
                    .as_ref()
                    .ok()?
                    .iter()
                    .find(|profile| profile.id() != profile_id && profile.appearance() == draft)
                    .map(|profile| profile.name().to_string())
            })
        });
        let state = Self {
            saved,
            draft,
            save,
            conflict,
            error,
        };
        use_unsaved_changes(move || state.is_dirty());
        state
    }

    pub(super) fn reconcile(self, profile: &Profile) {
        if !untrack(move || self.is_dirty()) {
            self.saved.set(Some(profile.appearance()));
            self.draft.set(Some(profile.appearance()));
        }
    }

    pub(super) fn discard(self) {
        self.draft.set(self.saved.get_untracked());
    }

    pub(super) fn is_dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    fn change(self, change: impl FnOnce(ProfileAppearance) -> ProfileAppearance) {
        self.draft.update(|draft| *draft = draft.map(change));
        self.error.set(None);
    }
}

#[component]
pub(super) fn ProfileAppearanceEditor(
    profile_id: ProfileId,
    state: ProfileAppearanceEditorState,
) -> impl IntoView {
    let i18n = use_i18n();
    let profiles = use_list_profiles();
    view! {
        <div class="profile-appearance-heading">
            <div>
                <crate::shared::ui::eyebrow::Eyebrow>
                    {t_string!(i18n, profile_appearance.title)}
                </crate::shared::ui::eyebrow::Eyebrow>
                <p class="profile-appearance-hint">
                    {t_string!(i18n, profile_appearance.description)}
                </p>
                <Show when=move || state.is_dirty()>
                    <Badge tone=BadgeTone::Accent>
                        {t_string!(i18n, profile_detail.projects_unsaved)}
                    </Badge>
                </Show>
            </div>
            {move || {
                state.draft.get().map(|appearance| view! { <ProfileAppearanceMark appearance /> })
            }}
        </div>
        <fieldset disabled=move || state.save.pending().get() class="profile-appearance-fields">
            <ProfileAppearanceFields state />
        </fieldset>
        <ProfileAppearanceFeedback
            profile_id
            profiles
            state
            conflict=state.conflict
            pending=state.save.pending().into()
        />
    }
}

#[component]
pub(super) fn ProfileAppearanceSave(
    profile_id: ProfileId,
    state: ProfileAppearanceEditorState,
) -> impl IntoView {
    let i18n = use_i18n();
    let profiles = use_list_profiles();
    let disabled = Signal::derive(move || {
        !state.is_dirty()
            || state.save.pending().get()
            || state.conflict.get().is_some()
            || !profiles.with(|result| matches!(result, Some(Ok(_))))
    });
    let submit = Callback::new(move |()| {
        if disabled.get_untracked() {
            return;
        }
        if let (Some(appearance), Some(appearance_observed)) =
            (state.draft.get_untracked(), state.saved.get_untracked())
        {
            state.error.set(None);
            state.save.dispatch_local(UpdateProfileAppearance {
                profile_id,
                appearance,
                appearance_observed,
            });
        }
    });
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            aria_label=t_string!(i18n, common.save)
            test_id=test_ids::PROFILE_APPEARANCE_SAVE.value()
            disabled
            aria_busy=state.save.pending()
            on_click=submit
        >
            <LucideIcon icon=icondata::LuSave size=18 />
        </IconButton>
    }
}

#[component]
fn ProfileAppearanceFeedback(
    profile_id: ProfileId,
    profiles: ProfilesResource,
    state: ProfileAppearanceEditorState,
    conflict: Memo<Option<String>>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile = use_get_profile(profile_id);
    let message = Memo::new(move |_| {
        if let Some(profile_name) = conflict.get() {
            return Some(td_string!(
                i18n.get_locale(),
                profile_appearance.in_use,
                profile_name = profile_name.as_str()
            ));
        }
        state.error.with(|error| {
            error.as_ref().map(|error| {
                report_request_error(
                    "saving profile appearance failed",
                    i18n.get_locale(),
                    error,
                    update_profile_appearance_error_message,
                )
            })
        })
    });
    view! {
        <Show when=move || profiles.with(Option::is_none)>
            <LoadingPing label=t_string!(i18n, profile_detail.loading) />
        </Show>
        <Show when=move || profiles.with(|result| matches!(result, Some(Err(_))))>
            <p role="alert" class="profile-appearance-error">
                {move || t_string!(i18n, errors.api.list_profiles.unexpected)}
            </p>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                on_click=Callback::new(move |()| invalidate_profile_queries())
            >
                {move || t_string!(i18n, common.retry)}
            </Button>
        </Show>
        <p
            role="status"
            class="profile-appearance-error"
            data-testid=test_ids::PROFILE_APPEARANCE_ERROR.value()
        >
            {move || message.get()}
        </p>
        <Show when=move || {
            state
                .error
                .with(|error| {
                    error
                        .as_ref()
                        .is_some_and(|error| {
                            error.has_api_reason(ErrorReason::ProfileAppearanceConflict)
                        })
                })
        }>
            <Button
                variant=ButtonVariant::Ghost
                disabled=pending
                size=ButtonSize::Compact
                on_click=Callback::new(move |()| {
                    if let Some(Ok(profile)) = profile.get_untracked() {
                        state.draft.set(Some(profile.appearance()));
                        state.saved.set(Some(profile.appearance()));
                        state.error.set(None);
                    }
                })
            >
                {move || t_string!(i18n, profile_appearance.reload)}
            </Button>
        </Show>
    }
}

#[component]
fn ProfileAppearanceFields(state: ProfileAppearanceEditorState) -> impl IntoView {
    let i18n = use_i18n();
    let options = ProfileIcon::all()
        .map(|icon| {
            let option = profile_icon_option(icon);
            IconPickerOption::new(option.id, option.label, option.data)
        })
        .collect();
    view! {
        <div class="profile-appearance-layout">
            <div class="profile-appearance-column">
                <IconPicker
                    options
                    selected_id=Signal::derive(move || {
                        state
                            .draft
                            .get()
                            .map(|draft| draft.icon().as_str().to_owned())
                            .unwrap_or_default()
                    })
                    selected_color=Signal::derive(move || {
                        state.draft.get().map(|draft| draft.color().rgb())
                    })
                    search_test_id=test_ids::PROFILE_ICON_SEARCH.value()
                    option_test_id=Callback::new(|icon: String| test_ids::profile_icon_option(
                        &icon,
                    ))
                    on_change=Callback::new(move |icon: String| {
                        if let Ok(icon) = ProfileIcon::try_new(&icon) {
                            state.change(|draft| ProfileAppearance::new(icon, draft.color()));
                        }
                    })
                />
            </div>
            <div class="profile-appearance-column">
                <ColorPicker
                    mode=ColorPickerMode::Presets
                    value=Signal::derive(move || state.draft.get().map(|draft| draft.color().rgb()))
                    input_id="profile-preset-color".to_owned()
                    input_test_id=test_ids::PROFILE_COLOR_INPUT.value().to_owned()
                    aria_label=t_string!(i18n, project_appearance.color_group).to_owned()
                    custom_color_label=t_string!(i18n, project_appearance.custom_color_input)
                        .to_owned()
                    on_change=Callback::new(move |color: RgbColor| {
                        if let Ok(color) = PresetColor::try_from(color) {
                            state.change(|draft| ProfileAppearance::new(draft.icon(), color));
                        }
                    })
                />
            </div>
        </div>
    }
}
