use leptos::prelude::*;

use crate::{
    project_icon_catalog::PROJECT_ICON_OPTIONS,
    shared::ui::{
        button::{Button, ButtonVariant},
        field_label::FieldLabel,
        icon_picker::{IconPicker, IconPickerOption},
        key_combination_picker::{
            KeyCombination, KeyCombinationPicker, KeyCombinationPickerLabels,
        },
        text_input::{TextInput, TextInputSurface},
    },
};

#[component]
pub(super) fn PreviewSharedActionForm(
    action_label: RwSignal<String>,
    action_icon_id: RwSignal<String>,
    action_combination: RwSignal<Option<KeyCombination>>,
    on_cancel: Callback<()>,
    on_create: Callback<()>,
    test_id_prefix: &'static str,
) -> impl IntoView {
    let label_error = Signal::derive(move || {
        (action_label.get().len() > 64).then(|| "Action label is too long.".to_owned())
    });
    let create_disabled = Signal::derive(move || {
        let label = action_label.get();
        label.trim().is_empty() || label.len() > 64 || action_combination.get().is_none()
    });
    let icon_options = PROJECT_ICON_OPTIONS
        .iter()
        .map(|option| IconPickerOption::new(option.id, option.label, option.data))
        .collect::<Vec<_>>();
    let label_id = StoredValue::new(format!("{test_id_prefix}-action-label"));
    let icon_search_id = StoredValue::new(format!("{test_id_prefix}-icon-search"));
    let icon_option_prefix = StoredValue::new(format!("{test_id_prefix}-icon"));
    let key_combination_id = StoredValue::new(format!("{test_id_prefix}-key-combination"));

    view! {
        <div class="action-form-story">
            <div class="action-form-story-body">
                <p class="action-form-story-notice">
                    "This definition is shared. Editing it later changes every profile that uses it."
                </p>

                <div class="action-form-story-label-field">
                    <FieldLabel for_id=label_id.get_value() label="Action label" />
                    <TextInput
                        id=label_id.get_value()
                        value=action_label
                        on_input=Callback::new(move |value| action_label.set(value))
                        placeholder="Close pane"
                        aria_label="Action label"
                        surface=TextInputSurface::Raised
                        error=label_error
                        required=true
                    />
                </div>

                <div class="action-form-story-field">
                    <IconPicker
                        options=icon_options
                        selected_id=action_icon_id
                        on_change=Callback::new(move |icon_id| action_icon_id.set(icon_id))
                        search_test_id=icon_search_id.get_value()
                        option_test_id=Callback::new(move |icon_id: String| {
                            format!("{}:{icon_id}", icon_option_prefix.get_value())
                        })
                    />
                </div>

                <div class="action-form-story-field">
                    <p class="action-form-story-key-label">"Key combination"</p>
                    <KeyCombinationPicker
                        selected=action_combination.into()
                        on_change=Callback::new(move |combination| {
                            action_combination.set(Some(combination));
                        })
                        labels=KeyCombinationPickerLabels {
                            title: "Choose key combination".to_owned(),
                            description: "Select a key and an optional modifier. Letters and digits need Ctrl or Alt."
                                .to_owned(),
                            empty: "Choose a key".to_owned(),
                            keys: "Letters and digits".to_owned(),
                            special_keys: "Special keys".to_owned(),
                            function_keys: "Function keys".to_owned(),
                            modifiers: "Modifier".to_owned(),
                            control: "Ctrl".to_owned(),
                            alt: "Alt".to_owned(),
                            close: "Close".to_owned(),
                            apply: "Apply".to_owned(),
                        }
                        test_id=key_combination_id.get_value()
                    />
                    <p class="action-form-story-key-status" aria-live="polite">
                        {move || {
                            action_combination
                                .get()
                                .map_or_else(
                                    || "No key combination selected".to_owned(),
                                    |combination| {
                                        format!("Sends {}", combination.label("Ctrl", "Alt"))
                                    },
                                )
                        }}
                    </p>
                </div>
            </div>

            <div class="action-form-story-actions">
                <Button variant=ButtonVariant::Secondary on_click=on_cancel>
                    "Cancel"
                </Button>
                <Button disabled=create_disabled on_click=on_create>
                    "Create and place"
                </Button>
            </div>
        </div>
    }
}
