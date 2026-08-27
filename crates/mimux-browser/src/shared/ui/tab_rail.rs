#[cfg(target_arch = "wasm32")]
use leptos::leptos_dom::helpers::request_animation_frame;
use leptos::{html, prelude::*};

/// Shared interaction styling for controls rendered in a [`TabRail`].
pub const TAB_RAIL_CONTROL_CLASS: &str = "border-0 bg-transparent cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent";

/// Selects where a [`TabRail`] participates in the surrounding layout.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TabRailPresentation {
    /// Occupies a safe-area-aware top-level rail.
    #[default]
    TopLevel,
    /// Fits inside another surface without safe-area padding.
    Embedded,
}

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
    #[prop(optional)] presentation: TabRailPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let top_level = presentation == TabRailPresentation::TopLevel;
    let embedded = presentation == TabRailPresentation::Embedded;
    let fixed_start_el = fixed_start_el.run();
    let scrolling_content = if embedded {
        view! {
            <div
                data-testid=test_id
                role="group"
                aria-label=aria_label
                class="flex min-w-0 flex-1 items-stretch overflow-x-auto touch-pan-x"
            >
                {children()}
            </div>
        }
        .into_any()
    } else {
        view! {
            <nav
                data-testid=test_id
                aria-label=aria_label
                class="flex min-w-0 flex-1 items-stretch overflow-x-auto touch-pan-x"
            >
                {children()}
            </nav>
        }
        .into_any()
    };

    view! {
        <div
            class="flex flex-none items-stretch border-b border-line px-1 select-none"
            class:h-terminal-tab-rail=top_level
            class:bg-bg2=top_level
            class:pt-safe-area-top=top_level
            class:h-touch-target=embedded
            class:bg-transparent=embedded
        >
            <div class="flex flex-none items-stretch">{fixed_start_el}</div>
            {scrolling_content}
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
    let class = format!(
        "{TAB_RAIL_CONTROL_CLASS} grid h-touch-target w-touch-target flex-none touch-manipulation place-items-center disabled:cursor-default disabled:opacity-35"
    );

    view! {
        <button
            type="button"
            data-testid=test_id
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            class=class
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

/// Owns the responsive footprint, active indicator, and rail visibility of one compact tab.
#[component]
pub fn TabRailItem(
    children: Children,
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] available: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_name: Option<String>,
) -> impl IntoView {
    let item = NodeRef::<html::Div>::new();
    #[cfg(target_arch = "wasm32")]
    install_active_tab_scroll(active, item);

    view! {
        <div
            node_ref=item
            data-testid=test_id
            data-tab-name=data_name
            class="relative flex min-w-25 max-w-49 flex-1 items-stretch"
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

#[cfg(target_arch = "wasm32")]
fn install_active_tab_scroll(active: Signal<bool>, item: NodeRef<html::Div>) {
    Effect::new(move |_| {
        if !active.get() {
            return;
        }

        request_animation_frame(move || {
            if active.try_get_untracked() != Some(true) {
                return;
            }
            scroll_active_tab_into_view(item);
        });
    });
}

#[cfg(target_arch = "wasm32")]
fn scroll_active_tab_into_view(item: NodeRef<html::Div>) {
    let Some(item) = item.get_untracked() else {
        return;
    };
    let Some(rail) = item.parent_element() else {
        return;
    };
    let rail_bounds = rail.get_bounding_client_rect();
    let item_bounds = item.get_bounding_client_rect();
    let Some(scroll_delta_pixels) = active_tab_scroll_delta_pixels(
        rail_bounds.left(),
        rail_bounds.right(),
        item_bounds.left(),
        item_bounds.right(),
    ) else {
        return;
    };

    let options = web_sys::ScrollToOptions::new();
    options.set_left(f64::from(rail.scroll_left()) + scroll_delta_pixels);
    options.set_behavior(if prefers_reduced_motion() {
        web_sys::ScrollBehavior::Auto
    } else {
        web_sys::ScrollBehavior::Smooth
    });
    rail.scroll_to_with_scroll_to_options(&options);
}

#[cfg(any(target_arch = "wasm32", test))]
fn active_tab_scroll_delta_pixels(
    rail_left_pixels: f64,
    rail_right_pixels: f64,
    tab_left_pixels: f64,
    tab_right_pixels: f64,
) -> Option<f64> {
    if tab_left_pixels < rail_left_pixels {
        Some(tab_left_pixels - rail_left_pixels)
    } else if tab_right_pixels > rail_right_pixels {
        Some(tab_right_pixels - rail_right_pixels)
    } else {
        None
    }
}

#[cfg(target_arch = "wasm32")]
fn prefers_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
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
    let class = format!(
        "{TAB_RAIL_CONTROL_CLASS} flex min-w-0 flex-1 items-center gap-1.5 px-2 text-caption font-semibold"
    );

    view! {
        <button
            type="button"
            aria-label=move || aria_label.get()
            aria-pressed=move || active.get().to_string()
            class=class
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
    let class = format!(
        "{TAB_RAIL_CONTROL_CLASS} grid h-touch-target w-7 flex-none place-items-center text-faint leading-none hover:text-text"
    );

    view! {
        <button type="button" aria-label=aria_label class=class on:click=move |_| on_click.run(())>
            {children()}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::active_tab_scroll_delta_pixels;

    #[test]
    fn visible_active_tab_keeps_the_rail_stationary() {
        assert_eq!(
            active_tab_scroll_delta_pixels(40.0, 440.0, 40.0, 140.0),
            None
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(40.0, 440.0, 340.0, 440.0),
            None
        );
    }

    #[test]
    fn clipped_active_tab_moves_the_nearest_edge_into_view() {
        assert_eq!(
            active_tab_scroll_delta_pixels(40.0, 440.0, 16.0, 116.0),
            Some(-24.0)
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(40.0, 440.0, 370.0, 470.0),
            Some(30.0)
        );
    }
}
