use leptos::prelude::*;
use mimux_models::rgb_color::RgbColor;

use crate::{
    shared::ui::{
        field_label::FieldLabel,
        icon_picker::{IconPicker, IconPickerOption},
        text_input::{TextInput, TextInputSurface},
    },
    views::projects::project_icon_catalog::PROJECT_ICON_OPTIONS,
};

#[component]
pub(crate) fn CommandPaletteItemFields(
    label: Signal<String>,
    icon_id: Signal<String>,
    #[prop(optional, into)] color: Signal<Option<RgbColor>>,
    on_label_input: Callback<String>,
    on_icon_change: Callback<String>,
    label_text: String,
    label_placeholder: String,
    label_input_id: String,
    icon_search_test_id: String,
    icon_option_test_id: Callback<String, String>,
    error: Signal<Option<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(default = true)] label_required: bool,
) -> impl IntoView {
    let icon_options = PROJECT_ICON_OPTIONS
        .iter()
        .map(|option| IconPickerOption::new(option.id, option.label, option.data))
        .collect::<Vec<_>>();
    view! {
        <div class="mt-4 flex flex-col gap-1.5">
            <FieldLabel for_id=label_input_id.clone() label=label_text.clone() />
            <TextInput
                id=label_input_id.clone()
                test_id=label_input_id
                value=label
                placeholder=label_placeholder
                aria_label=label_text
                surface=TextInputSurface::Raised
                error
                disabled
                required=label_required
                autofocus=true
                on_input=on_label_input
            />
        </div>

        <div class="mt-4">
            <IconPicker
                options=icon_options
                selected_id=icon_id
                selected_color=color
                on_change=on_icon_change
                search_test_id=icon_search_test_id
                option_test_id=icon_option_test_id
            />
        </div>
    }
}
