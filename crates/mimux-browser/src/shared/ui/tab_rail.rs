#[cfg(target_arch = "wasm32")]
use leptos::leptos_dom::helpers::request_animation_frame;
use leptos::{html, prelude::*};
#[cfg(target_arch = "wasm32")]
use leptos_use::{UseEventListenerOptions, use_event_listener_with_options};

#[cfg(target_arch = "wasm32")]
const TAB_RAIL_WHEEL_LINE_HEIGHT_PIXELS: f64 = 16.0;

/// Shared interaction styling for controls rendered in a [`TabRail`].
pub const TAB_RAIL_CONTROL_CLASS: &str = "ui-tab-rail-control";

/// Selects where a [`TabRail`] participates in the surrounding layout.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TabRailPresentation {
    /// Occupies a safe-area-aware top-level rail.
    #[default]
    TopLevel,
    /// Fits inside another surface without safe-area padding.
    Embedded,
}

impl TabRailPresentation {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::TopLevel => "ui-tab-rail-top-level",
            Self::Embedded => "ui-tab-rail-embedded",
        }
    }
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

impl TabRailActionTone {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::Neutral => "ui-tab-rail-action-neutral",
            Self::Accent => "ui-tab-rail-action-accent",
        }
    }
}

/// Renders a compact, horizontally scrollable tab rail.
///
/// `start_el` scrolls with the tabs in every display mode.
#[component]
pub fn TabRail(
    children: Children,
    #[prop(optional, into)] start_el: ViewFnOnce,
    #[prop(optional)] presentation: TabRailPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let embedded = presentation == TabRailPresentation::Embedded;
    let scrolling = NodeRef::<html::Div>::new();
    #[cfg(target_arch = "wasm32")]
    install_tab_rail_wheel_scroll(scrolling);
    let start_el = view! { <div class="flex flex-none items-stretch">{start_el.run()}</div> };
    let scrolling_content = view! {
        <div node_ref=scrolling class="ui-tab-rail-scrolling">
            {start_el}
            {children()}
        </div>
    };
    let class = format!("ui-tab-rail {}", presentation.as_class());

    if embedded {
        view! {
            <div data-testid=test_id role="group" aria-label=aria_label class=class>
                {scrolling_content}
            </div>
        }
        .into_any()
    } else {
        view! {
            <nav data-testid=test_id aria-label=aria_label class=class>
                {scrolling_content}
            </nav>
        }
        .into_any()
    }
}

#[cfg(target_arch = "wasm32")]
fn install_tab_rail_wheel_scroll(scrolling: NodeRef<html::Div>) {
    let _remove_wheel_listener = use_event_listener_with_options(
        scrolling,
        leptos::ev::wheel,
        move |event| {
            let Some(scrolling) = scrolling.get_untracked() else {
                return;
            };
            let scroll_left_pixels = f64::from(scrolling.scroll_left());
            let scroll_left_pixels_max = f64::from(
                scrolling
                    .scroll_width()
                    .saturating_sub(scrolling.client_width()),
            );
            let scroll_delta_pixels = tab_rail_wheel_delta_pixels(
                event.delta_x(),
                event.delta_y(),
                event.delta_mode(),
                f64::from(scrolling.client_width()),
            );
            if !tab_rail_consumes_wheel_scroll(
                scroll_left_pixels,
                scroll_left_pixels_max,
                scroll_delta_pixels,
            ) {
                return;
            }

            event.prevent_default();
            let options = web_sys::ScrollToOptions::new();
            options.set_left(scroll_delta_pixels);
            options.set_behavior(web_sys::ScrollBehavior::Auto);
            scrolling.scroll_by_with_scroll_to_options(&options);
        },
        UseEventListenerOptions::default().passive(false),
    );
}

#[cfg(target_arch = "wasm32")]
fn tab_rail_wheel_delta_pixels(
    delta_x: f64,
    delta_y: f64,
    delta_mode: u32,
    viewport_width_pixels: f64,
) -> f64 {
    let dominant_delta = if delta_x.abs() > delta_y.abs() {
        delta_x
    } else {
        delta_y
    };
    match delta_mode {
        web_sys::WheelEvent::DOM_DELTA_LINE => dominant_delta * TAB_RAIL_WHEEL_LINE_HEIGHT_PIXELS,
        web_sys::WheelEvent::DOM_DELTA_PAGE => dominant_delta * viewport_width_pixels,
        _ => dominant_delta,
    }
}

#[cfg(target_arch = "wasm32")]
fn tab_rail_consumes_wheel_scroll(
    scroll_left_pixels: f64,
    scroll_left_pixels_max: f64,
    scroll_delta_pixels: f64,
) -> bool {
    (scroll_delta_pixels < 0.0 && scroll_left_pixels > 0.0)
        || (scroll_delta_pixels > 0.0 && scroll_left_pixels < scroll_left_pixels_max)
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
    let class = format!(
        "{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-action {}",
        tone.as_class()
    );

    view! {
        <button
            type="button"
            data-testid=test_id
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            class=class
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

/// Owns the responsive footprint, active indicator, and rail visibility of one compact tab.
///
/// `fit_content` lets the tab grow to its content instead of sharing the rail width, for
/// tabs whose content cannot truncate.
#[component]
pub fn TabRailItem(
    children: Children,
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] available: Signal<bool>,
    #[prop(optional, into)] fit_content: Signal<bool>,
    #[prop(optional)] custom_indicator: bool,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_name: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
) -> impl IntoView {
    #[cfg(target_arch = "wasm32")]
    install_active_tab_scroll(active, node_ref);

    view! {
        <div
            node_ref=node_ref
            data-testid=test_id
            data-tab-name=data_name
            class="ui-tab-rail-item"
            class:opacity-60=move || !available.get()
            class:min-w-fit=move || fit_content.get()
        >
            {children()}
            <span
                aria-hidden="true"
                class="ui-tab-rail-active-indicator"
                class:hidden=move || custom_indicator || !active.get()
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
    #[prop(optional)] node_ref: NodeRef<html::Button>,
) -> impl IntoView {
    let class = format!("{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-item-trigger");

    view! {
        <button
            node_ref=node_ref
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
    view! { <span class="ui-tab-rail-label">{children()}</span> }
}

/// Renders the dismiss action at the inline end of a compact tab.
#[component]
pub fn TabRailDismissButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
) -> impl IntoView {
    let class = format!("{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-dismiss");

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
