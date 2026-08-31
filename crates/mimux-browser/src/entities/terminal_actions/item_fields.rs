use leptos::prelude::*;
use mimux_i18n::Locale;
use mimux_models::{CmdPaletteIcon, CmdPaletteItemLabel};

use crate::{
    entities::project_icon_catalog::PROJECT_ICON_OPTIONS,
    shared::ui::{
        field_label::FieldLabel,
        icon_picker::{IconPicker, IconPickerOption},
        text_input::{TextInput, TextInputSurface},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommandPaletteItemConfiguration {
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
}

impl CommandPaletteItemConfiguration {
    pub(crate) fn try_new(
        label: &str,
        icon_id: &str,
    ) -> Result<Self, CommandPaletteItemConfigurationError> {
        Ok(Self {
            label: CmdPaletteItemLabel::try_new(label)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidLabel)?,
            icon: CmdPaletteIcon::try_new(icon_id)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidIcon)?,
        })
    }

    pub(crate) fn into_parts(self) -> (CmdPaletteItemLabel, CmdPaletteIcon) {
        (self.label, self.icon)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandPaletteItemConfigurationError {
    InvalidLabel,
    InvalidIcon,
}

#[component]
pub(crate) fn CommandPaletteItemFields(
    label: RwSignal<String>,
    icon_id: RwSignal<String>,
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
            />
        </div>

        <div class="mt-4">
            <IconPicker
                options=icon_options
                selected_id=icon_id
                on_change=Callback::new(move |selected| icon_id.set(selected))
                search_test_id=icon_search_test_id
                option_test_id=icon_option_test_id
            />
        </div>
    }
}

pub(crate) fn item_label_error(
    locale: Locale,
    value: &str,
    invalid_message: impl FnOnce(Locale) -> String,
    too_long_message: impl FnOnce(Locale) -> String,
) -> Option<String> {
    if value.len() > 64 {
        return Some(too_long_message(locale));
    }
    if !value.trim().is_empty() && CmdPaletteItemLabel::try_new(value).is_err() {
        return Some(invalid_message(locale));
    }
    None
}
