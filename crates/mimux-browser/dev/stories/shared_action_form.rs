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
        <div class="flex min-h-0 flex-1 flex-col">
            <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
                <p class="rounded-xl border border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim">
                    "This definition is shared. Editing it later changes every profile that uses it."
                </p>

                <div class="mt-4 flex flex-col gap-1.5">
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

                <div class="mt-4">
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

                <div class="mt-4">
                    <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                        "Key combination"
                    </p>
                    <KeyCombinationPicker
                        selected=action_combination.into()
                        on_change=Callback::new(move |combination| {
                            action_combination.set(Some(combination));
                        })
                        labels=KeyCombinationPickerLabels {
                            title: "Choose key combination".to_owned(),
                            description: "Select one alphanumeric key and either Ctrl or Alt."
                                .to_owned(),
                            empty: "Choose Ctrl or Alt and a key".to_owned(),
                            keys: "Key".to_owned(),
                            modifiers: "Modifier".to_owned(),
                            control: "Ctrl".to_owned(),
                            alt: "Alt".to_owned(),
                            close: "Close".to_owned(),
                            apply: "Apply".to_owned(),
                        }
                        test_id=key_combination_id.get_value()
                    />
                    <p class="mx-1 mt-2 font-mono text-xs text-accent" aria-live="polite">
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

            <div class="grid shrink-0 grid-cols-2 gap-2 border-t border-line bg-surface px-3 py-3">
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
