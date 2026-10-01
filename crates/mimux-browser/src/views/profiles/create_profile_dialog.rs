use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{
    create_profile_error_message, profile_create_added, profile_create_duplicate_name, use_i18n,
};
use mimux_models::{ProfileId, ProfileName, ProfileNameError};
use mimux_ui_contracts::test_ids;

mod name_input;

use name_input::{ProfileNameInputError, validate_profile_name};

use super::api::{create_profile::use_create_profile, query::use_list_profiles};
use crate::shared::{
    grpc::report_request_error,
    toast::toast_context::ToastContext,
    ui::{
        button::ButtonType,
        dialog::{DialogActions, DialogModal, DialogRoot, use_dialog_control},
        field_label::FieldLabel,
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
        text_input::{TextInput, TextInputSurface},
    },
};

#[component]
pub(crate) fn CreateProfileDialog(
    open: RwSignal<bool>,
    on_created: Callback<ProfileId>,
    /// Identifies the control that receives focus when the dialog closes.
    #[prop(into)]
    trigger_test_id: String,
) -> impl IntoView {
    let profile_name_input = RwSignal::new(String::new());
    view! {
        <DialogRoot open trigger_test_id>
            <AddProfileForm profile_name_input on_created />
        </DialogRoot>
    }
}

#[component]
fn AddProfileForm(
    profile_name_input: RwSignal<String>,
    on_created: Callback<ProfileId>,
) -> impl IntoView {
    let profiles_resource = use_list_profiles();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let dialog = use_dialog_control();
    let submitted_profile_name = RwSignal::new(None::<ProfileName>);
    let created_profile = StoredValue::new(None);
    let create_profile = use_create_profile(move |result| match result {
        Ok(profile_id) => {
            created_profile.set_value(Some(profile_id));
            if let Some(submitted_profile_name_value) = submitted_profile_name.get_untracked() {
                toasts.success(profile_create_added(
                    i18n.get_locale_untracked(),
                    submitted_profile_name_value.as_str(),
                ));
            }
            submitted_profile_name.set(None);
            profile_name_input.set(String::new());
            dialog.close();
        }
        Err(error) => {
            submitted_profile_name.set(None);
            toasts.error(report_request_error(
                "creating a profile failed",
                i18n.get_locale_untracked(),
                &error,
                create_profile_error_message,
            ));
        }
    });

    let attempted = RwSignal::new(false);
    Effect::new(move |previous| {
        let open = dialog.is_open();
        if open && previous != Some(true) {
            attempted.set(false);
        }
        open
    });
    let validation = move || {
        let profiles = profiles_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default();
        validate_profile_name(&profiles, &profile_name_input.get())
    };
    let error = Signal::derive(move || {
        if !attempted.get() {
            return None;
        }
        match validation() {
            Ok(_) => None,
            Err(ProfileNameInputError::Invalid(ProfileNameError::Blank)) => {
                Some(t_string!(i18n, profile_create.blank_name).to_owned())
            }
            Err(ProfileNameInputError::Duplicate(existing)) => Some(profile_create_duplicate_name(
                i18n.get_locale(),
                existing.as_str(),
            )),
        }
    });
    let submit = move || {
        if create_profile.pending().get_untracked() {
            return;
        }
        attempted.set(true);
        if let Ok(profile_name) = untrack(validation) {
            submitted_profile_name.set(Some(profile_name.clone()));
            create_profile.dispatch_local(profile_name);
        }
    };

    view! {
        <DialogModal
            close_label=t_string!(i18n, common.close)
            close_disabled=create_profile.pending()
            on_close=Callback::new(move |()| {
                profile_name_input.set(String::new());
                if let Some(profile_id) = created_profile.get_value() {
                    created_profile.set_value(None);
                    on_created.run(profile_id);
                }
            })
            title=t_string!(i18n, profile_create.title)
            description=t_string!(i18n, profile_create.description)
        >
            <form
                id="profile-create-form"
                novalidate
                on:submit=move |event| {
                    event.prevent_default();
                    submit();
                }
            >
                <div class="flex flex-col gap-1.5">
                    <FieldLabel for_id="profile-name" label=t_string!(i18n, profile_create.name) />
                    <TextInput
                        id="profile-name"
                        name="name"
                        value=profile_name_input
                        surface=TextInputSurface::Raised
                        required=true
                        error
                        on_input=Callback::new(move |value| profile_name_input.set(value))
                        test_id=test_ids::PROFILE_NAME_INPUT.value()
                        placeholder=t_string!(i18n, profile_create.name_placeholder)
                        aria_label=t_string!(i18n, profile_create.name_aria_label)
                        autofocus=true
                        disabled=create_profile.pending()
                    />
                </div>
            </form>
            <DialogActions slot:actions>
                <IconButton
                    variant=IconButtonVariant::Primary
                    aria_label_signal=Signal::derive(move || t_string!(i18n, profile_create.add))
                    test_id=test_ids::PROFILE_CREATE_SUBMIT.value()
                    aria_busy=create_profile.pending()
                    button_type=ButtonType::Submit
                    form_id="profile-create-form"
                >
                    <LucideIcon icon=icondata::LuPlus size=24 />
                </IconButton>
            </DialogActions>
        </DialogModal>
    }
}
