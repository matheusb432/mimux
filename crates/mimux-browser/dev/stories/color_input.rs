use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{preview::ComponentPreview, shared::ui::color_input::ColorInput};

#[variant]
fn spectrum_picker() -> AnyView {
    let color = RwSignal::new("#39a89f".to_owned());

    view! {
        <ComponentPreview>
            <div class="color-story">
                <section class="form-story-card">
                    <label for="color-input-story" class="color-story-label">
                        "Custom color"
                    </label>
                    <div class="color-story-input">
                        <ColorInput
                            id="color-input-story"
                            value=color
                            aria_label="Custom color"
                            on_input=Callback::new(move |value| color.set(value))
                        />
                    </div>
                    <output class="color-story-status">{move || color.get()}</output>
                </section>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Custom spectrum dialog with sliders and hexadecimal entry.
#[story(id = "color-input", name = "Color Input")]
const COLOR_INPUT: () = &[spectrum_picker];
