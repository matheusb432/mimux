use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::select::{Select, SelectOption},
};

fn preview_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("mimux", "Mimux", false),
        SelectOption::new("loom", "Loom", false),
        SelectOption::new("pwf", "PWF", false),
        SelectOption::new("archived", "Archived project - unavailable", true),
    ]
}

fn selected_label(value: &str) -> &str {
    match value {
        "loom" => "Loom",
        "pwf" => "PWF",
        "archived" => "Archived project",
        _ => "Mimux",
    }
}

fn select_preview() -> AnyView {
    let selected_value = RwSignal::new("mimux".to_owned());
    let options = Signal::derive(preview_options);

    view! {
        <ComponentPreview>
            <div class="form-story">
                <section class="form-story-card">
                    <label class="select-story-label">
                        <span class="select-story-title">"Default project"</span>
                        <span class="select-story-description">
                            "Used when opening a new terminal."
                        </span>
                        <Select
                            options
                            selected_value=selected_value.into()
                            aria_label=Signal::derive(|| "Default project".to_owned())
                            on_change=Callback::new(move |value| selected_value.set(value))
                        />
                    </label>

                    <p class="select-story-status" aria-live="polite">
                        {move || format!("Selected: {}", selected_label(&selected_value.get()))}
                    </p>
                </section>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn interactive() -> AnyView {
    select_preview()
}

/// Canonical filled native single-choice selector.
#[story(id = "select", name = "Select")]
const SELECT: () = &[interactive];
