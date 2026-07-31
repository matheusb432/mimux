use leptos::prelude::*;

use super::{FieldLabel, LucideIcon};

/// Renders a row button that navigates to another screen.
#[component]
pub fn LinkRow(
    #[prop(into)] label: String,
    #[prop(into)] hint: String,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5"
            on:click=move |_| on_click.run(())
        >
            <FieldLabel label=label hint=hint />
            <span class="text-faint">
                <LucideIcon icon=icondata::LuChevronRight size=18 />
            </span>
        </button>
    }
}
