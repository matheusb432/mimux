use leptos::prelude::*;

use super::{
    cardinal_direction::{CardinalDirection, DirectionalInputLabels},
    directional_input::{DirectionalInputButton, DirectionalInputInteraction},
    lucide_icon::LucideIcon,
};

const ARROW_KEY_DIRECTION_ORDER: [CardinalDirection; 4] = [
    CardinalDirection::Left,
    CardinalDirection::Up,
    CardinalDirection::Down,
    CardinalDirection::Right,
];

/// Renders four repeatable arrow keys in left, up, down, right order.
#[component]
pub fn ArrowKeys(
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
            class="ui-arrow-keys"
            class:opacity-40=move || disabled.get()
            on:pointerdown=|event| {
                event.prevent_default();
                event.stop_propagation();
            }
            on:click=|event| event.stop_propagation()
        >
            {ARROW_KEY_DIRECTION_ORDER
                .into_iter()
                .map(|direction| {
                    view! {
                        <DirectionalInputButton
                            direction
                            label=labels.direction(direction)
                            interaction
                            class="ui-arrow-key"
                        >
                            <span class="ui-directional-input-icon">
                                <LucideIcon icon=direction.icon() size=18 />
                            </span>
                        </DirectionalInputButton>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// Renders the arrow-key rail without interactive descendants for use inside another control.
#[component]
pub fn ArrowKeysPreview() -> impl IntoView {
    view! {
        <span class="ui-arrow-keys" data-presentation="preview" aria-hidden="true">
            {ARROW_KEY_DIRECTION_ORDER
                .into_iter()
                .map(|direction| {
                    view! {
                        <span class="ui-arrow-key" data-direction=direction.data_value()>
                            <span class="ui-directional-input-icon">
                                <LucideIcon icon=direction.icon() size=18 />
                            </span>
                        </span>
                    }
                })
                .collect_view()}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_follow_directional_layout_order() {
        assert_eq!(
            ARROW_KEY_DIRECTION_ORDER,
            [
                CardinalDirection::Left,
                CardinalDirection::Up,
                CardinalDirection::Down,
                CardinalDirection::Right,
            ]
        );
    }
}
