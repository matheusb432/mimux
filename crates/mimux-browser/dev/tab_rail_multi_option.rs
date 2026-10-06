use leptos::prelude::*;

use crate::shared::ui::{
    lucide_icon::LucideIcon,
    select::{Select, SelectOption, SelectPresentation},
};

/// Renders a native selector as the primary surface of one tab.
#[component]
pub fn TabRailMultiOption(
    children: Children,
    options: Signal<Vec<String>>,
    selected_index: Signal<usize>,
    #[prop(into)] selected_label: Signal<String>,
    #[prop(into)] aria_label: Signal<String>,
    on_select: Callback<usize>,
    #[prop(optional, into)] test_id: MaybeProp<String>,
) -> impl IntoView {
    let select_options = Signal::derive(move || {
        options
            .get()
            .into_iter()
            .enumerate()
            .map(|(index, label)| SelectOption::new(index.to_string(), label, false))
            .collect()
    });
    let selected_value = Signal::derive(move || selected_index.get().to_string());
    let disabled = Signal::derive(move || options.with(|options| options.len() < 2));

    view! {
        <div class="ui-tab-rail-multi-option">
            <span class="preview-multi-option-content" aria-hidden="true">
                {children()}
                <span class="preview-multi-option-label">{move || selected_label.get()}</span>
                <span class="preview-multi-option-icon">
                    <LucideIcon icon=icondata::LuChevronsDown size=11 />
                </span>
            </span>
            <Select
                options=select_options
                selected_value
                aria_label
                test_id=test_id
                presentation=SelectPresentation::Overlay
                disabled
                on_change=Callback::new(move |value: String| {
                    let Ok(next_index) = value.parse::<usize>() else {
                        return;
                    };
                    if options.with(|options| next_index < options.len()) {
                        on_select.run(next_index);
                    }
                })
            />
        </div>
    }
}
