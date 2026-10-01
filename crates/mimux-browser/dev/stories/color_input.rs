use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{preview::ComponentPreview, shared::ui::color_input::ColorInput};

#[variant]
fn native_picker() -> AnyView {
    let color = RwSignal::new("#39a89f".to_owned());

    view! {
        <ComponentPreview>
            <div class="w-full max-w-xs p-4">
                <section class="rounded-2xl border border-line bg-surface/60 p-4">
                    <label for="color-input-story" class="text-sm font-semibold text-text">
                        "Custom color"
                    </label>
                    <div class="mt-2">
                        <ColorInput
                            id="color-input-story"
                            value=color
                            aria_label="Custom color"
                            on_input=Callback::new(move |value| color.set(value))
                        />
                    </div>
                    <output class="mt-2 block font-mono text-xs text-dim">
                        {move || color.get()}
                    </output>
                </section>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Native custom-color control with shared Mimux focus and disabled styling.
#[story(id = "color-input", name = "Color Input")]
const COLOR_INPUT: () = &[native_picker];
