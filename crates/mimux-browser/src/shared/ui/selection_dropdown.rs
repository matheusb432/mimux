use leptos::prelude::*;

use super::{disclosure::use_disclosure_with_initial, lucide_icon::LucideIcon};

/// Selects the trigger and panel geometry of a [`SelectionDropdown`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectionDropdownPresentation {
    /// Renders a full-width field with primary and secondary labels.
    #[default]
    Field,
    /// Renders a compact app-bar trigger with a viewport-width panel.
    AppBar,
}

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
    #[prop(optional)] presentation: SelectionDropdownPresentation,
    #[prop(optional, into)] aria_label: Option<Signal<String>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
) -> impl IntoView {
    let disclosure = use_disclosure_with_initial(open_initial);
    let field = presentation == SelectionDropdownPresentation::Field;
    let app_bar = presentation == SelectionDropdownPresentation::AppBar;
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
            class="min-w-0"
            class:relative=field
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
                class="flex items-center rounded-xl border border-line bg-surface text-left text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
                class:min-h-touch-target=field
                class:w-full=field
                class:gap-3=field
                class:px-3=field
                class:py-2=field
                class:h-11=app_bar
                class:max-w-32=app_bar
                class=("gap-1.5", app_bar)
                class=("px-2.5", app_bar)
                class:border-accent=move || disclosure.is_open()
                data-testid=trigger_test_id
                aria-label=move || aria_label.map(|label| label.get())
                aria-expanded=move || disclosure.is_open().to_string()
                aria-busy=move || pending.get().to_string()
                prop:disabled=unavailable
                on:click=move |_| disclosure.toggle()
            >
                <span class="min-w-0 flex-1">
                    <span class="block truncate text-sm font-semibold">{move || label.get()}</span>
                    {selection_summary
                        .map(|selection_summary| {
                            view! {
                                <span class="mt-0.5 block truncate text-caption text-dim">
                                    {move || selection_summary.get()}
                                </span>
                            }
                        })}
                </span>
                <span
                    class="flex-none text-faint motion-safe:transition-transform"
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
                        view! {
                            <div
                                class="mt-1.5 max-h-72 overflow-auto rounded-xl border border-line bg-surface shadow-popover"
                                class:absolute=app_bar
                                class:inset-x-3=app_bar
                                class:top-full=app_bar
                                class=("z-(--z-popover)", app_bar)
                            >
                                {children()}
                            </div>
                        }
                    }
                }
            </Show>
        </div>
    }
}
