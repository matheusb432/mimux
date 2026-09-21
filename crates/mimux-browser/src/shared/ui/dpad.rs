use leptos::prelude::*;

use super::{
    cardinal_direction::{CardinalDirection, DirectionalInputLabels},
    directional_input::{DirectionalInputButton, DirectionalInputInteraction},
    lucide_icon::LucideIcon,
};

const DPAD_DIRECTION_ORDER: [CardinalDirection; 4] = [
    CardinalDirection::Up,
    CardinalDirection::Right,
    CardinalDirection::Down,
    CardinalDirection::Left,
];

/// Renders a compact directional disc with contiguous wedge hit areas and hold repetition.
#[component]
pub fn Dpad(
    labels: DirectionalInputLabels,
    repeat_delay_ms: u32,
    repeat_interval_ms: u32,
    on_direction_start: Callback<(), bool>,
    on_direction: Callback<CardinalDirection>,
    on_direction_end: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let interaction = DirectionalInputInteraction::new(
        repeat_delay_ms,
        repeat_interval_ms,
        disabled,
        on_direction_start,
        on_direction,
        on_direction_end,
    );

    view! {
        <div
            role="group"
            aria-label=labels.group
            aria-disabled=move || disabled.get().to_string()
            data-state=move || {
                if interaction.active_direction().is_some() { "active" } else { "idle" }
            }
            data-design="faceted-disc"
            class="ui-dpad"
            class:border-accent=move || interaction.active_direction().is_some()
            class:opacity-40=move || disabled.get()
            on:pointerdown=|event| {
                event.prevent_default();
                event.stop_propagation();
            }
            on:click=|event| event.stop_propagation()
        >
            {DPAD_DIRECTION_ORDER
                .into_iter()
                .map(|direction| {
                    view! {
                        <DirectionalInputButton
                            direction
                            label=labels.direction(direction)
                            interaction
                            class="ui-dpad-button"
                        >
                            <span class="ui-directional-input-icon">
                                <LucideIcon icon=direction.icon() size=20 />
                            </span>
                        </DirectionalInputButton>
                    }
                })
                .collect_view()}
            <span aria-hidden="true" class="ui-dpad-divider rotate-45"></span>
            <span aria-hidden="true" class="ui-dpad-divider -rotate-45"></span>
        </div>
    }
}
