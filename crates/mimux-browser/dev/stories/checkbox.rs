use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{preview::ComponentPreview, shared::ui::checkbox::Checkbox};

#[variant]
fn interactive() -> AnyView {
    let checked = RwSignal::new(false);

    view! {
        <ComponentPreview>
            <div class="form-story">
                <Checkbox
                    checked=checked.into()
                    on_change=Callback::new(move |next| checked.set(next))
                >
                    <span class="preview-choice-text">
                        <span class="preview-choice-title">"MUX"</span>
                        <span class="preview-choice-detail">"/home/user/projects/mimux"</span>
                    </span>
                </Checkbox>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn checked_disabled() -> AnyView {
    view! {
        <ComponentPreview>
            <div class="form-story">
                <Checkbox
                    checked=Signal::derive(|| true)
                    disabled=Signal::derive(|| true)
                    on_change=Callback::new(|_| {})
                >
                    <span class="preview-choice-text">
                        <span class="preview-choice-title">"LOM"</span>
                        <span class="preview-choice-detail">"Already added"</span>
                    </span>
                </Checkbox>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Controlled checkbox states using the shared project-choice rhythm.
#[story(id = "checkbox", name = "Checkbox")]
const CHECKBOX: () = &[interactive, checked_disabled];
