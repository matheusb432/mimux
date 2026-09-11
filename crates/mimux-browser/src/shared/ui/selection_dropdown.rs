use leptos::prelude::*;

use super::{disclosure::use_disclosure_with_initial, lucide_icon::LucideIcon};

/// Renders a disclosure around one group of selection controls.
#[component]
pub fn SelectionDropdown(
    children: ChildrenFn,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] selection_summary: Option<Signal<String>>,
    #[prop(optional)] open_initial: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] pending: Signal<bool>,
    #[prop(optional)] dismiss_on_change: bool,
    #[prop(optional, into)] aria_label: Option<Signal<String>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
) -> impl IntoView {
    let disclosure = use_disclosure_with_initial(open_initial);
    let focus_trigger_when_available = RwSignal::new(false);
    let unavailable = move || disabled.get() || pending.get();

    Effect::new(move |_| {
        if unavailable() {
            disclosure.close();
        } else if focus_trigger_when_available.get() {
            focus_trigger_when_available.set(false);
            disclosure.close_and_focus_trigger();
        }
    });

    view! {
        <div
            node_ref=disclosure.container_ref()
            class="relative min-w-0"
            on:change=move |_| {
                if dismiss_on_change {
                    disclosure.close();
                    focus_trigger_when_available.set(true);
                }
            }
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="ui-selection-dropdown-trigger"
                class:border-accent=move || disclosure.is_open()
                data-testid=trigger_test_id
                aria-label=move || aria_label.map(|label| label.get())
                aria-expanded=move || disclosure.is_open().to_string()
                aria-busy=move || pending.get().to_string()
                prop:disabled=unavailable
                on:click=move |_| disclosure.toggle()
            >
                <span class="min-w-0 flex-1">
                    <span class="ui-selection-dropdown-label">{move || label.get()}</span>
                    {selection_summary
                        .map(|selection_summary| {
                            view! {
                                <span class="ui-selection-dropdown-summary">
                                    {move || selection_summary.get()}
                                </span>
                            }
                        })}
                </span>
                <span
                    class="ui-selection-dropdown-chevron"
                    class:rotate-180=move || disclosure.is_open()
                    aria-hidden="true"
                >
                    <LucideIcon icon=icondata::LuChevronDown size=17 />
                </span>
            </button>
            <Show when=move || {
                disclosure.is_open() && !unavailable()
            }>
                {
                    let children = children.clone();
                    move || {
                        view! { <div class="ui-selection-dropdown-menu">{children()}</div> }
                    }
                }
            </Show>
        </div>
    }
}
