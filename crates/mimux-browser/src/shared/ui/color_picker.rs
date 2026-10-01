use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::rgb_color::{RgbColor, preset_color::PresetColor};

use super::{
    color_input::ColorInput,
    eyebrow::Overline,
    selectable_tile::{SelectableTile, SelectableTilePresentation},
};
use crate::shared::toast::toast_context::ToastContext;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum ColorPickerMode {
    #[default]
    Custom,
    Presets,
}

#[component]
pub fn ColorPicker(
    value: Signal<Option<RgbColor>>,
    #[prop(optional)] mode: ColorPickerMode,
    #[prop(optional, into)] fallback: Signal<Option<RgbColor>>,
    on_change: Callback<RgbColor>,
    input_id: String,
    input_test_id: String,
    aria_label: String,
    custom_color_label: String,
) -> impl IntoView {
    let label_input_id = input_id.clone();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let custom_selected = Signal::derive(move || {
        value.get().map_or_else(
            || fallback.get().is_some(),
            |color| !PresetColor::ALL.iter().any(|option| option.rgb() == color),
        )
    });
    let effective_color = Signal::derive(move || value.get().or_else(|| fallback.get()));
    let input_value = Signal::derive(move || {
        effective_color
            .get()
            .unwrap_or(RgbColor::from_rgb(0xf4, 0x77, 0x00))
            .to_string()
    });

    view! {
        <p class="mb-2 mt-4">
            <Overline>{move || t_string!(i18n, color_picker.color)}</Overline>
        </p>
        <Show when=move || mode == ColorPickerMode::Custom>
            <p class="text-xs leading-relaxed text-faint">
                {move || t_string!(i18n, color_picker.color_description)}
            </p>
        </Show>
        <div role="group" aria-label=aria_label>
            <Show when=move || mode == ColorPickerMode::Custom>
                <label
                    for=label_input_id.clone()
                    class="ui-color-picker-surface"
                    class:border-accent=move || custom_selected.get()
                    class:border-line=move || !custom_selected.get()
                    class=("bg-accent/10", move || custom_selected.get())
                >
                    <span class="ui-color-picker-header">
                        <span class="text-xs font-semibold text-dim">
                            {move || t_string!(i18n, color_picker.custom_color)}
                        </span>
                        <span class="font-mono text-xs text-faint">
                            {move || {
                                effective_color
                                    .get()
                                    .map(|color| color.to_string())
                                    .unwrap_or_default()
                            }}
                        </span>
                    </span>
                    <ColorInput
                        id=input_id.clone()
                        value=input_value
                        aria_label=custom_color_label.clone()
                        test_id=input_test_id.clone()
                        on_input=Callback::new(move |value| {
                            match RgbColor::try_new(value) {
                                Ok(color) => on_change.run(color),
                                Err(_) => toasts.error(t_string!(i18n, color_picker.invalid_color)),
                            }
                        })
                    />
                </label>
            </Show>
            <div class="mt-2 grid grid-cols-4 gap-2 sm:grid-cols-5">
                {PresetColor::ALL
                    .into_iter()
                    .map(|option| {
                        let color = option.rgb();
                        let label = color_name(i18n.get_locale(), option);
                        view! {
                            <SelectableTile
                                presentation=SelectableTilePresentation::Color
                                aria_label=label.clone()
                                selected=Signal::derive(move || value.get() == Some(color))
                                on_click=Callback::new(move |()| on_change.run(color))
                            >
                                <span
                                    class="h-5 w-5 rounded-full border-2 border-text/30"
                                    style=("background-color", color.to_string())
                                    aria-hidden="true"
                                ></span>
                                <span class="max-w-full px-1 text-center text-xs font-semibold leading-snug text-dim">
                                    {label}
                                </span>
                            </SelectableTile>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

fn color_name(locale: Locale, name: PresetColor) -> String {
    let label = match name {
        PresetColor::MimuxOrange => {
            td_string!(locale, color_picker.color_mimux_orange)
        }
        PresetColor::Pink => td_string!(locale, color_picker.color_pink),
        PresetColor::Red => td_string!(locale, color_picker.color_red),
        PresetColor::Amber => td_string!(locale, color_picker.color_amber),
        PresetColor::Lime => td_string!(locale, color_picker.color_lime),
        PresetColor::Green => td_string!(locale, color_picker.color_green),
        PresetColor::Teal => td_string!(locale, color_picker.color_teal),
        PresetColor::Cyan => td_string!(locale, color_picker.color_cyan),
        PresetColor::Blue => td_string!(locale, color_picker.color_blue),
        PresetColor::Violet => td_string!(locale, color_picker.color_violet),
    };
    label.to_owned()
}
