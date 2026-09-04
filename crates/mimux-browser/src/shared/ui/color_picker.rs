use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::rgb_color::RgbColor;

use super::{
    color_input::ColorInput,
    eyebrow::Overline,
    selectable_tile::{SelectableTile, SelectableTilePresentation},
};
use crate::shared::toast::toast_context::ToastContext;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ColorOption {
    color: RgbColor,
    name: ColorName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColorName {
    MimuxOrange,
    Pink,
    Red,
    Amber,
    Lime,
    Green,
    Teal,
    Cyan,
    Blue,
    Violet,
}

const COLOR_OPTIONS: [ColorOption; 10] = [
    ColorOption {
        color: RgbColor::from_rgb(0xf4, 0x77, 0x00),
        name: ColorName::MimuxOrange,
    },
    ColorOption {
        color: RgbColor::from_rgb(0xef, 0x72, 0xa8),
        name: ColorName::Pink,
    },
    ColorOption {
        color: RgbColor::from_rgb(0xef, 0x62, 0x5c),
        name: ColorName::Red,
    },
    ColorOption {
        color: RgbColor::from_rgb(0xe6, 0xa2, 0x3c),
        name: ColorName::Amber,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x9a, 0xc5, 0x3f),
        name: ColorName::Lime,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x49, 0xae, 0x68),
        name: ColorName::Green,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x39, 0xa8, 0x9f),
        name: ColorName::Teal,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x47, 0xb7, 0xcf),
        name: ColorName::Cyan,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x62, 0x8e, 0xe8),
        name: ColorName::Blue,
    },
    ColorOption {
        color: RgbColor::from_rgb(0x9a, 0x7b, 0xe8),
        name: ColorName::Violet,
    },
];

#[component]
pub fn ColorPicker(
    value: Signal<Option<RgbColor>>,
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
            |color| !COLOR_OPTIONS.iter().any(|option| option.color == color),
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
        <p class="text-xs leading-relaxed text-faint">
            {move || t_string!(i18n, color_picker.color_description)}
        </p>
        <div role="group" aria-label=aria_label>
            <label
                for=label_input_id
                class="mt-2 block rounded-xl border bg-surface p-2"
                class:border-accent=move || custom_selected.get()
                class:border-line=move || !custom_selected.get()
                class=("bg-accent/10", move || custom_selected.get())
            >
                <span class="mb-2 flex items-center justify-between gap-3 px-1">
                    <span class="text-xs font-semibold text-dim">
                        {move || t_string!(i18n, color_picker.custom_color)}
                    </span>
                    <span class="font-mono text-xs text-faint">
                        {move || {
                            effective_color.get().map(|color| color.to_string()).unwrap_or_default()
                        }}
                    </span>
                </span>
                <ColorInput
                    id=input_id
                    value=input_value
                    aria_label=custom_color_label
                    test_id=input_test_id
                    on_input=Callback::new(move |value| {
                        match RgbColor::try_new(value) {
                            Ok(color) => on_change.run(color),
                            Err(_) => toasts.error(t_string!(i18n, color_picker.invalid_color)),
                        }
                    })
                />
            </label>
            <div class="mt-2 grid grid-cols-5 gap-2">
                {COLOR_OPTIONS
                    .into_iter()
                    .map(|option| {
                        let color = option.color;
                        let label = color_name(i18n.get_locale(), option.name);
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
                                <span class="max-w-full truncate px-1 text-xs font-semibold text-dim">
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

fn color_name(locale: Locale, name: ColorName) -> String {
    let label = match name {
        ColorName::MimuxOrange => {
            td_string!(locale, color_picker.color_mimux_orange)
        }
        ColorName::Pink => td_string!(locale, color_picker.color_pink),
        ColorName::Red => td_string!(locale, color_picker.color_red),
        ColorName::Amber => td_string!(locale, color_picker.color_amber),
        ColorName::Lime => td_string!(locale, color_picker.color_lime),
        ColorName::Green => td_string!(locale, color_picker.color_green),
        ColorName::Teal => td_string!(locale, color_picker.color_teal),
        ColorName::Cyan => td_string!(locale, color_picker.color_cyan),
        ColorName::Blue => td_string!(locale, color_picker.color_blue),
        ColorName::Violet => td_string!(locale, color_picker.color_violet),
    };
    label.to_owned()
}
