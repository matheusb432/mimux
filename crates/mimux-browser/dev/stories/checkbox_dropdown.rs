use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{checkbox::Checkbox, checkbox_dropdown::CheckboxDropdown, preview::ComponentPreview};

#[component]
fn PreviewChoice(
    label: &'static str,
    detail: &'static str,
    checked: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <Checkbox checked=checked.into() on_change=Callback::new(move |next| checked.set(next))>
            <span class="min-w-0 flex-1">
                <span class="block truncate text-sm font-semibold">{label}</span>
                <span class="mt-0.5 block truncate text-xs text-faint">{detail}</span>
            </span>
        </Checkbox>
    }
}

#[variant]
fn project_choices() -> AnyView {
    let loom_checked = RwSignal::new(false);
    let mimux_checked = RwSignal::new(true);
    let pwf_checked = RwSignal::new(false);
    let selection_summary = Signal::derive(move || {
        let count = [loom_checked, mimux_checked, pwf_checked]
            .into_iter()
            .filter(|checked| checked.get())
            .count();
        format!("{count} of 3 selected")
    });

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <CheckboxDropdown label="Projects" selection_summary open_initial=true>
                    <div class="flex flex-col gap-1.5 p-2.5">
                        <PreviewChoice
                            label="LOM"
                            detail="/home/user/projects/loom"
                            checked=loom_checked
                        />
                        <PreviewChoice
                            label="MUX"
                            detail="/home/user/projects/mimux"
                            checked=mimux_checked
                        />
                        <PreviewChoice
                            label="PWF"
                            detail="/home/user/projects/pwf"
                            checked=pwf_checked
                        />
                    </div>
                </CheckboxDropdown>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Inline multi-selection disclosure composed from shared checkboxes.
#[story(id = "checkbox-dropdown", name = "Checkbox Dropdown")]
const CHECKBOX_DROPDOWN: () = &[project_choices];
