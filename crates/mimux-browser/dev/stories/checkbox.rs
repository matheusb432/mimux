use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{preview::ComponentPreview, shared::ui::checkbox::Checkbox};

#[variant]
fn interactive() -> AnyView {
    let checked = RwSignal::new(false);

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <Checkbox
                    checked=checked.into()
                    on_change=Callback::new(move |next| checked.set(next))
                >
                    <span class="min-w-0 flex-1">
                        <span class="block truncate text-sm font-semibold">"MUX"</span>
                        <span class="mt-0.5 block truncate text-xs text-faint">
                            "/home/user/projects/mimux"
                        </span>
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
            <div class="w-full max-w-sm p-4">
                <Checkbox
                    checked=Signal::derive(|| true)
                    disabled=Signal::derive(|| true)
                    on_change=Callback::new(|_| {})
                >
                    <span class="min-w-0 flex-1">
                        <span class="block truncate text-sm font-semibold">"LOM"</span>
                        <span class="mt-0.5 block truncate text-xs text-faint">
                            "Already added"
                        </span>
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
