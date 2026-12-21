#[cfg(target_arch = "wasm32")]
use leptos::leptos_dom::helpers::request_animation_frame;
use leptos::{html, prelude::*};
#[cfg(target_arch = "wasm32")]
use leptos_use_event_listener::{UseEventListenerOptions, use_event_listener_with_options};

use super::{guided_tour::GuidedTourAnchor, reduced_motion::prefers_reduced_motion};

#[path = "tab_rail/drawer.rs"]
pub mod drawer;
#[path = "tab_rail/scrub.rs"]
pub(crate) mod scrub;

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
    /// Centers the active tab with empty end slots and responsive tab widths.
    Centered,
}

impl TabRailPresentation {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::TopLevel => "ui-tab-rail-top-level",
            Self::Embedded => "ui-tab-rail-embedded",
            Self::Centered => "ui-tab-rail-centered",
        }
    }
}

#[derive(Clone, Copy)]
struct TabRailLayout(TabRailPresentation);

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
/// The leading and trailing actions stay outside the scrolling track.
/// Other presentations keep `start_el` in the scrolling track.
#[component]
pub fn TabRail(
    children: Children,
    #[prop(optional, into)] start_el: ViewFnOnce,
    #[prop(optional)] presentation: TabRailPresentation,
    #[prop(optional)] drawer: Option<drawer::TabRailDrawer>,
    #[prop(optional)] leading: Option<ViewFn>,
    /// Sits at the end of the rail, in the space that balances `leading` in a centered rail.
    #[prop(optional)]
    trailing: Option<ViewFn>,
    /// Receives the index of the centered available tab when the user releases a preview drag.
    #[prop(optional)]
    on_centered_change: Option<Callback<usize>>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional)] tour_anchor: Option<GuidedTourAnchor>,
) -> impl IntoView {
    provide_context(TabRailLayout(presentation));
    let embedded = presentation == TabRailPresentation::Embedded;
    let interaction = (presentation == TabRailPresentation::Centered)
        .then(|| use_context::<scrub::TabRailScrub>().unwrap_or_else(scrub::TabRailScrub::new));
    let swipe_preview_enabled = interaction.map(|interaction| interaction.swipe_preview_enabled);
    let scrolling = interaction.map_or_else(NodeRef::new, |interaction| interaction.scrolling);
    if let Some(interaction) = interaction {
        provide_context(interaction);
        interaction.install(on_centered_change);
    }
    #[cfg(target_arch = "wasm32")]
    install_tab_rail_wheel_scroll(scrolling, interaction);
    let start_el = (presentation != TabRailPresentation::Centered)
        .then(|| view! { <div class="ui-tab-rail-start">{start_el.run()}</div> });
    let leading =
        leading.map(|leading| view! { <div class="ui-tab-rail-leading">{leading.run()}</div> });
    let trailing =
        trailing.map(|trailing| view! { <div class="ui-tab-rail-trailing">{trailing.run()}</div> });
    let scrolling_content = view! {
        <div
            node_ref=scrolling
            class="ui-tab-rail-scrolling"
            data-positioned=move || {
                interaction.and_then(|rail| rail.active_item.get()).map(|_| "true")
            }
            data-swipe-preview=move || {
                swipe_preview_enabled.is_some_and(|enabled| enabled.get()).to_string()
            }
        >
            {start_el}
            {children()}
        </div>
    };
    if let Some(drawer) = &drawer {
        drawer::install_drawer_gesture(scrolling, drawer.disclosure);
    }
    let disclosure_container = drawer
        .as_ref()
        .map(|drawer| drawer.disclosure.container_ref());
    let has_drawer = drawer.is_some();
    let drawer = drawer.map(|drawer| view! { <drawer::TabRailDrawerSurface drawer /> });
    let class = format!("ui-tab-rail {}", presentation.as_class());

    let view = if embedded {
        view! {
            <div
                data-testid=test_id
                data-tour=tour_anchor.map(GuidedTourAnchor::value)
                role="group"
                aria-label=aria_label
                class=class
                data-drawer=has_drawer.to_string()
            >
                {leading}
                {scrolling_content}
                {trailing}
                {drawer}
            </div>
        }
        .into_any()
    } else {
        view! {
            <nav
                data-testid=test_id
                data-tour=tour_anchor.map(GuidedTourAnchor::value)
                aria-label=aria_label
                class=class
                data-drawer=has_drawer.to_string()
            >
                {leading}
                {scrolling_content}
                {trailing}
                {drawer}
            </nav>
        }
        .into_any()
    };
    if let Some(container) = disclosure_container {
        view! {
            <div class="ui-tab-rail-disclosure" node_ref=container>
                {view}
            </div>
        }
        .into_any()
    } else {
        view
    }
}

#[cfg(target_arch = "wasm32")]
fn install_tab_rail_wheel_scroll(
    scrolling: NodeRef<html::Div>,
    interaction: Option<scrub::TabRailScrub>,
) {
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
            if let Some(interaction) = interaction
                && interaction.swipe_preview_enabled()
            {
                interaction.wheel(scroll_delta_pixels);
                return;
            }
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
    /// Makes the action a toggle that shows whether its destination is open.
    #[prop(optional, into)]
    pressed: Option<Signal<bool>>,
    #[prop(optional)] tour_anchor: Option<GuidedTourAnchor>,
) -> impl IntoView {
    let class = format!(
        "{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-action {}",
        tone.as_class()
    );

    view! {
        <button
            type="button"
            data-testid=test_id
            data-tour=tour_anchor.map(GuidedTourAnchor::value)
            aria-pressed=move || pressed.map(|pressed| pressed.get().to_string())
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
/// Unavailable items remain tappable but are skipped by rail drags.
#[component]
pub fn TabRailItem(
    children: Children,
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] available: Signal<bool>,
    #[prop(optional, into)] fit_content: Signal<bool>,
    #[prop(optional)] custom_indicator: bool,
    #[prop(optional, into)] preview_target: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_name: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
) -> impl IntoView {
    let presentation =
        use_context::<TabRailLayout>().map_or(TabRailPresentation::TopLevel, |layout| layout.0);
    if presentation == TabRailPresentation::Centered
        && let Some(scrub) = use_context::<scrub::TabRailScrub>()
    {
        scrub.register_item(node_ref, available, preview_target);
    }
    #[cfg(target_arch = "wasm32")]
    install_active_tab_scroll(active, node_ref, presentation);

    view! {
        <div
            node_ref=node_ref
            data-testid=test_id
            data-tab-name=data_name
            class="ui-tab-rail-item"
            data-fit-content=move || fit_content.get().to_string()
            data-active=move || active.get().to_string()
            data-available=move || available.get().to_string()
        >
            {children()}
            {(!custom_indicator)
                .then(|| {
                    view! { <span aria-hidden="true" class="ui-tab-rail-pending-indicator"></span> }
                })}
            <span
                aria-hidden="true"
                class="ui-tab-rail-active-indicator"
                data-hidden=move || (custom_indicator || !active.get()).to_string()
            ></span>
        </div>
    }
}

#[cfg(target_arch = "wasm32")]
fn install_active_tab_scroll(
    active: Signal<bool>,
    item: NodeRef<html::Div>,
    presentation: TabRailPresentation,
) {
    let width = (presentation == TabRailPresentation::Centered)
        .then(|| leptos_use_element_size::use_element_size(item).width);
    let centered_active_item = (presentation == TabRailPresentation::Centered)
        .then(use_context::<scrub::TabRailScrub>)
        .flatten();
    let positioned = StoredValue::new(false);
    Effect::new(move |_| {
        if active.try_get() != Some(true) {
            positioned.set_value(false);
            return;
        }
        if positioned.get_value() {
            return;
        }
        let Some(node) = item.try_get().flatten() else {
            return;
        };
        // A hidden rail needs a resize notification. A visible one can be positioned
        // before its first paint, without waiting for the observer's first delivery.
        if let Some(width) = width
            && node.client_width() == 0
        {
            width.track();
            return;
        }
        positioned.set_value(true);
        if let Some(rail) = centered_active_item {
            let opening = rail.active_item.get_untracked().is_none();
            rail.active_item.set(Some(item));
            if rail.is_dragging() {
                return;
            }
            if opening {
                scroll_active_tab_into_view(item, TabScroll::Open);
                return;
            }
        }

        request_animation_frame(move || {
            if active.try_get_untracked() == Some(true)
                && !centered_active_item.is_some_and(scrub::TabRailScrub::is_dragging)
            {
                scroll_active_tab_into_view(item, TabScroll::Reveal);
            }
        });
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabScroll {
    Open,
    Reveal,
    Settle,
}

fn scroll_active_tab_into_view(item: NodeRef<html::Div>, scroll: TabScroll) {
    let Some(item) = item.try_get_untracked().flatten() else {
        return;
    };
    let Some(rail) = item.parent_element() else {
        return;
    };
    let rail_bounds = rail.get_bounding_client_rect();
    let item_bounds = item.get_bounding_client_rect();
    let Some(scroll_delta_pixels) = active_tab_scroll_delta_pixels(
        scroll,
        rail_bounds.left(),
        rail_bounds.right(),
        item_bounds.left(),
        item_bounds.right(),
    ) else {
        return;
    };

    let options = web_sys::ScrollToOptions::new();
    options.set_left(f64::from(rail.scroll_left()) + scroll_delta_pixels);
    options.set_behavior(if scroll == TabScroll::Open || prefers_reduced_motion() {
        web_sys::ScrollBehavior::Auto
    } else {
        web_sys::ScrollBehavior::Smooth
    });
    rail.scroll_to_with_scroll_to_options(&options);
}

fn active_tab_scroll_delta_pixels(
    scroll: TabScroll,
    rail_left_pixels: f64,
    rail_right_pixels: f64,
    tab_left_pixels: f64,
    tab_right_pixels: f64,
) -> Option<f64> {
    if scroll != TabScroll::Reveal {
        let delta =
            (tab_left_pixels + tab_right_pixels - rail_left_pixels - rail_right_pixels) / 2.0;
        (delta.abs() > 0.5).then_some(delta)
    } else if tab_left_pixels < rail_left_pixels {
        Some(tab_left_pixels - rail_left_pixels)
    } else if tab_right_pixels > rail_right_pixels {
        Some(tab_right_pixels - rail_right_pixels)
    } else {
        None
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
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional_no_strip)] on_long_press: Option<Callback<()>>,
) -> impl IntoView {
    let class = format!("{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-item-trigger");
    #[cfg(target_arch = "wasm32")]
    super::long_press::install(node_ref, on_long_press);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = on_long_press;

    view! {
        <button
            node_ref=node_ref
            type="button"
            aria-label=move || aria_label.get()
            aria-pressed=move || active.get().to_string()
            class=class
            data-active=move || active.get().to_string()
            data-available=move || available.get().to_string()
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
    #[prop(default = true.into(), into)] visible: Signal<bool>,
) -> impl IntoView {
    let class = format!("{TAB_RAIL_CONTROL_CLASS} ui-tab-rail-dismiss");

    view! {
        <button
            type="button"
            aria-label=aria_label
            aria-hidden=move || (!visible.get()).to_string()
            prop:disabled=move || !visible.get()
            data-visible=move || visible.get().to_string()
            class=class
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::{TabScroll, active_tab_scroll_delta_pixels};

    #[test]
    fn visible_active_tab_keeps_the_rail_stationary() {
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Reveal, 40.0, 440.0, 40.0, 140.0),
            None
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Reveal, 40.0, 440.0, 340.0, 440.0),
            None
        );
    }

    #[test]
    fn clipped_active_tab_moves_the_nearest_edge_into_view() {
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Reveal, 40.0, 440.0, 16.0, 116.0),
            Some(-24.0)
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Reveal, 40.0, 440.0, 370.0, 470.0),
            Some(30.0)
        );
    }

    #[test]
    fn opening_and_tapping_the_same_visible_slot_use_different_positions() {
        let delta = |scroll| active_tab_scroll_delta_pixels(scroll, 44.0, 368.0, 260.0, 368.0);
        assert_eq!(delta(TabScroll::Open), Some(108.0));
        assert_eq!(delta(TabScroll::Reveal), None);
        assert_eq!(delta(TabScroll::Settle), Some(108.0));
    }

    #[test]
    fn gesture_release_centers_the_destination() {
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Settle, 0.0, 390.0, 0.0, 130.0),
            Some(-130.0)
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Settle, 0.0, 390.0, 130.0, 260.0),
            None
        );
        assert_eq!(
            active_tab_scroll_delta_pixels(TabScroll::Settle, 0.0, 390.0, 260.0, 390.0),
            Some(130.0)
        );
    }
}
