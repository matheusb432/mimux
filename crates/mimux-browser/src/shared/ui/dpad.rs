use leptos::prelude::*;

pub(crate) use super::directional_input::Direction;
use super::{
    directional_input::{DirectionalInputButton, DirectionalInputInteraction},
    lucide_icon::LucideIcon,
};

const DPAD_DIRECTION_ORDER: [Direction; 4] = [
    Direction::Up,
    Direction::Right,
    Direction::Down,
    Direction::Left,
];

/// Accessible labels for a [`Dpad`] and its direction buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DpadLabels {
    group: String,
    up: String,
    right: String,
    down: String,
    left: String,
}

impl DpadLabels {
    pub fn new(
        group: impl Into<String>,
        up: impl Into<String>,
        right: impl Into<String>,
        down: impl Into<String>,
        left: impl Into<String>,
    ) -> Self {
        Self {
            group: group.into(),
            up: up.into(),
            right: right.into(),
            down: down.into(),
            left: left.into(),
        }
    }

    fn direction(&self, direction: Direction) -> String {
        match direction {
            Direction::Up => self.up.clone(),
            Direction::Right => self.right.clone(),
            Direction::Down => self.down.clone(),
            Direction::Left => self.left.clone(),
        }
    }
}

/// Renders a compact directional disc with contiguous wedge hit areas and hold repetition.
#[component]
pub fn Dpad(
    labels: DpadLabels,
    repeat_delay_ms: u32,
    repeat_interval_ms: u32,
    on_direction_start: Callback<(), bool>,
    on_direction: Callback<Direction>,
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
