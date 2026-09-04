use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    checkbox::Checkbox, icon_dropdown::IconDropdown, preview::ComponentPreview, radio::Radio,
    selection_dropdown::SelectionDropdown,
};

#[component]
fn PreviewCheckboxChoice(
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

#[component]
fn PreviewProfileChoice(
    label: &'static str,
    detail: &'static str,
    selected: RwSignal<&'static str>,
) -> impl IntoView {
    let checked = Signal::derive(move || selected.get() == label);

    view! {
        <Radio
            name="preview-active-profile"
            value=label
            checked
            aria_label=label
            on_change=Callback::new(move |()| selected.set(label))
        >
            <span class="min-w-0 flex-1">
                <span class="block truncate text-sm font-semibold">{label}</span>
                <span class="mt-0.5 block truncate text-xs text-faint">{detail}</span>
            </span>
        </Radio>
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
                <SelectionDropdown label="Projects" selection_summary open_initial=true>
                    <div class="flex flex-col gap-1.5 p-2.5">
                        <PreviewCheckboxChoice
                            label="LOM"
                            detail="/home/user/projects/loom"
                            checked=loom_checked
                        />
                        <PreviewCheckboxChoice
                            label="MUX"
                            detail="/home/user/projects/mimux"
                            checked=mimux_checked
                        />
                        <PreviewCheckboxChoice
                            label="PWF"
                            detail="/home/user/projects/pwf"
                            checked=pwf_checked
                        />
                    </div>
                </SelectionDropdown>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn profile_choices() -> AnyView {
    let selected = RwSignal::new("personal");
    let trigger_aria_label =
        Signal::derive(move || format!("Switch active profile, current: {}", selected.get()));

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <div class="relative flex items-center gap-3 border-b border-line pb-2">
                    <span class="min-w-0 flex-1 truncate text-base font-bold">"Terminal"</span>
                    <IconDropdown
                        icon=icondata::LuUserRound
                        aria_label=trigger_aria_label
                        open_initial=true
                        dismiss_on_change=true
                    >
                        <div
                            class="flex flex-col gap-1.5 p-2.5"
                            role="radiogroup"
                            aria-label="Profiles"
                        >
                            <PreviewProfileChoice label="work" detail="2 projects" selected />
                            <PreviewProfileChoice label="personal" detail="0 projects" selected />
                        </div>
                    </IconDropdown>
                </div>
                <div class="h-52"></div>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Selection disclosure with multi-select content.
#[story(id = "selection-dropdown", name = "Selection Dropdown")]
const SELECTION_DROPDOWN: () = &[project_choices];

/// Icon-only disclosure with single-select content.
#[story(id = "icon-dropdown", name = "Icon Dropdown")]
const ICON_DROPDOWN: () = &[profile_choices];
