use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        checkbox::Checkbox, icon_dropdown::IconDropdown, radio::Radio,
        selection_list::SelectionList,
    },
};

#[component]
fn PreviewCheckboxChoice(
    label: &'static str,
    detail: &'static str,
    checked: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <Checkbox checked=checked.into() on_change=Callback::new(move |next| checked.set(next))>
            <span class="preview-choice-text">
                <span class="preview-choice-title">{label}</span>
                <span class="preview-choice-detail">{detail}</span>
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
            <span class="preview-choice-text">
                <span class="preview-choice-title">{label}</span>
                <span class="preview-choice-detail">{detail}</span>
            </span>
        </Radio>
    }
}

#[variant]
fn project_choices() -> AnyView {
    let loom_checked = RwSignal::new(false);
    let mimux_checked = RwSignal::new(true);
    let pwf_checked = RwSignal::new(false);
    view! {
        <ComponentPreview>
            <div class="selection-story">
                <SelectionList>
                    <div class="selection-story-choices">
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
                </SelectionList>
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
            <div class="form-story">
                <div class="selection-story-header">
                    <span class="selection-story-title">"Terminal"</span>
                    <IconDropdown
                        icon=icondata::LuUserRound
                        aria_label=trigger_aria_label
                        open_initial=true
                        dismiss_on_change=true
                    >
                        <div
                            class="selection-story-choices"
                            role="radiogroup"
                            aria-label="Profiles"
                        >
                            <PreviewProfileChoice label="work" detail="2 projects" selected />
                            <PreviewProfileChoice label="personal" detail="0 projects" selected />
                        </div>
                    </IconDropdown>
                </div>
                <div class="selection-story-content"></div>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Selection list with multi-select content.
#[story(id = "selection-list", name = "Selection List")]
const SELECTION_LIST: () = &[project_choices];

/// Icon-only disclosure with single-select content.
#[story(id = "icon-dropdown", name = "Icon Dropdown")]
const ICON_DROPDOWN: () = &[profile_choices];
