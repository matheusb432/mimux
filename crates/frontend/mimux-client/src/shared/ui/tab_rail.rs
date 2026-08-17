use leptos::{html, prelude::*};

/// Selects the semantic color of a [`TabRailAction`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TabRailActionTone {
    /// Uses the standard secondary text color.
    #[default]
    Neutral,
    /// Uses the application accent color.
    Accent,
}

/// Renders a compact, horizontally scrollable tab rail.
#[component]
pub fn TabRail(
    children: Children,
    #[prop(optional, into)] fixed_start_el: ViewFnOnce,
    #[prop(optional)] node_ref: NodeRef<html::Nav>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let fixed_start_el = fixed_start_el.run();
    view! {
        <div class="flex h-terminal-tab-rail flex-none items-stretch border-b border-line bg-bg2 px-1 pt-safe-area-top select-none">
            <div class="flex flex-none items-stretch">{fixed_start_el}</div>
            <nav
                node_ref=node_ref
                data-testid=test_id
                aria-label=aria_label
                class="flex min-w-0 flex-1 items-stretch overflow-x-auto touch-pan-x"
            >
                {children()}
            </nav>
        </div>
    }
}

/// Renders a leading or trailing icon action inside a [`TabRail`].
#[component]
pub fn TabRailAction(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
    #[prop(optional)] tone: TabRailActionTone,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let neutral = tone == TabRailActionTone::Neutral;
    let accent = tone == TabRailActionTone::Accent;

    view! {
        <button
            type="button"
            data-testid=test_id
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            class="grid h-touch-target w-touch-target flex-none touch-manipulation place-items-center border-0 bg-transparent cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-default disabled:opacity-35"
            class:text-dim=neutral
            class=("hover:text-text", neutral)
            class=("disabled:hover:text-dim", neutral)
            class:text-accent=accent
            class=("hover:text-accent2", accent)
            class=("disabled:hover:text-accent", accent)
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

/// Owns the responsive footprint and active indicator of one compact tab.
#[component]
pub fn TabRailItem(
    children: Children,
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] available: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_name: Option<String>,
) -> impl IntoView {
    view! {
        <div
            data-testid=test_id
            data-tab-name=data_name
            class="relative flex min-w-24 max-w-48 items-stretch"
            class=("flex-[1.35_1_0]", move || active.get())
            class:flex-1=move || !active.get()
            class:opacity-60=move || !available.get()
        >
            {children()}
            <span
                aria-hidden="true"
                class="absolute inset-x-0 bottom-0 h-0.5 bg-accent"
                class:hidden=move || !active.get()
            ></span>
        </div>
    }
}

/// Renders the primary activation surface inside a [`TabRailItem`].
#[component]
pub fn TabRailItemTrigger(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: Signal<String>,
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] available: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            aria-label=move || aria_label.get()
            class="flex min-w-0 flex-1 items-center gap-1.5 border-0 bg-transparent px-2 text-caption font-semibold cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            class:text-accent=move || active.get()
            class:text-dim=move || available.get() && !active.get()
            class:text-faint=move || !available.get()
            class=("hover:text-text", move || available.get() && !active.get())
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

/// Keeps a compact tab label ellipsized inside its available rail width.
#[component]
pub fn TabRailLabel(children: Children) -> impl IntoView {
    view! { <span class="min-w-0 flex-1 truncate text-left">{children()}</span> }
}

/// Renders the dismiss action at the inline end of a compact tab.
#[component]
pub fn TabRailDismissButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
) -> impl IntoView {
    view! {
        <button
            type="button"
            aria-label=aria_label
            class="grid h-touch-target w-7 flex-none place-items-center border-0 bg-transparent text-faint cursor-pointer leading-none hover:text-text focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
