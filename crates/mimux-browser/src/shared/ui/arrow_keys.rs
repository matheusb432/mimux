use leptos::prelude::*;

pub(crate) use super::directional_input::Direction;
use super::{
    directional_input::{DirectionalInputButton, DirectionalInputInteraction},
    lucide_icon::LucideIcon,
};

const VIM_DIRECTION_ORDER: [Direction; 4] = [
    Direction::Left,
    Direction::Down,
    Direction::Up,
    Direction::Right,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArrowKeysLabels {
    group: String,
    up: String,
    right: String,
    down: String,
    left: String,
}

impl ArrowKeysLabels {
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

/// Renders four repeatable arrow keys in left, down, up, right order.
#[component]
pub fn ArrowKeys(
    labels: ArrowKeysLabels,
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
            class="ui-arrow-keys"
            class:opacity-40=move || disabled.get()
            on:pointerdown=|event| {
                event.prevent_default();
                event.stop_propagation();
            }
            on:click=|event| event.stop_propagation()
        >
            {VIM_DIRECTION_ORDER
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
            {VIM_DIRECTION_ORDER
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
    fn arrow_keys_follow_vim_direction_order() {
        assert_eq!(
            VIM_DIRECTION_ORDER,
            [
                Direction::Left,
                Direction::Down,
                Direction::Up,
                Direction::Right,
            ]
        );
    }
}
