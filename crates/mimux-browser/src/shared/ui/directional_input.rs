use leptos::{html, prelude::*};
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Up,
    Right,
    Down,
    Left,
}

impl Direction {
    pub(super) const fn data_value(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Right => "right",
            Self::Down => "down",
            Self::Left => "left",
        }
    }

    pub(super) const fn icon(self) -> icondata::Icon {
        match self {
            Self::Up => icondata::LuChevronUp,
            Self::Right => icondata::LuChevronRight,
            Self::Down => icondata::LuChevronDown,
            Self::Left => icondata::LuChevronLeft,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct DirectionalInputInteraction {
    active_direction: RwSignal<Option<Direction>>,
    repeat_delay_ms: u32,
    repeat_interval_ms: u32,
    disabled: Signal<bool>,
    on_direction_start: Callback<(), bool>,
    on_direction: Callback<Direction>,
    on_direction_end: Callback<()>,
}

impl DirectionalInputInteraction {
    pub(super) fn new(
        repeat_delay_ms: u32,
        repeat_interval_ms: u32,
        disabled: Signal<bool>,
        on_direction_start: Callback<(), bool>,
        on_direction: Callback<Direction>,
        on_direction_end: Callback<()>,
    ) -> Self {
        Self {
            active_direction: RwSignal::new(None),
            repeat_delay_ms,
            repeat_interval_ms,
            disabled,
            on_direction_start,
            on_direction,
            on_direction_end,
        }
    }

    pub(super) fn active_direction(self) -> Option<Direction> {
        self.active_direction.get()
    }

    fn can_start(self) -> bool {
        !self.disabled.get_untracked()
            && self.active_direction.get_untracked().is_none()
            && self.on_direction_start.run(())
    }

    fn should_repeat(self, direction: Direction) -> bool {
        self.active_direction.get_untracked() == Some(direction) && !self.disabled.get_untracked()
    }
}

#[component]
pub(super) fn DirectionalInputButton(
    direction: Direction,
    label: String,
    interaction: DirectionalInputInteraction,
    class: &'static str,
    children: Children,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let active_pointer_id = RwSignal::new(None::<i32>);
    let active = move || interaction.active_direction.get() == Some(direction);
    let disabled = move || {
        interaction.disabled.get()
            || interaction
                .active_direction
                .get()
                .is_some_and(|active_direction| active_direction != direction)
    };
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || {
            if interaction.should_repeat(direction) {
                interaction.on_direction.run(direction);
            }
        },
        u64::from(interaction.repeat_interval_ms.max(1)),
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } = use_timeout_fn(
        move |()| {
            if interaction.should_repeat(direction) {
                resume();
            }
        },
        f64::from(interaction.repeat_delay_ms),
    );

    let press = move |event: web_sys::PointerEvent| {
        event.prevent_default();
        if !interaction.can_start() {
            return;
        }

        interaction.active_direction.set(Some(direction));
        let pointer_id = event.pointer_id();
        active_pointer_id.set(Some(pointer_id));
        if let Some(button) = button.get_untracked() {
            let _ = button.set_pointer_capture(pointer_id);
        }
        interaction.on_direction.run(direction);
        start(());
    };
    let end_press = Callback::new(move |()| {
        let pointer_id = active_pointer_id.get_untracked();
        active_pointer_id.set(None);
        interaction.active_direction.set(None);
        stop();
        pause();
        interaction.on_direction_end.run(());
        if let (Some(button), Some(pointer_id)) = (button.get_untracked(), pointer_id)
            && button.has_pointer_capture(pointer_id)
        {
            let _ = button.release_pointer_capture(pointer_id);
        }
    });
    let release = move |event: web_sys::PointerEvent| {
        if active_pointer_id.get_untracked() != Some(event.pointer_id())
            || interaction.active_direction.get_untracked() != Some(direction)
        {
            return;
        }
        end_press.run(());
    };
    Effect::new(move |_| {
        if interaction.disabled.get()
            && active_pointer_id.get_untracked().is_some()
            && interaction.active_direction.get_untracked() == Some(direction)
        {
            end_press.run(());
        }
    });

    view! {
        <button
            node_ref=button
            type="button"
            class=class
            data-direction=direction.data_value()
            data-state=move || if active() { "active" } else { "idle" }
            aria-label=label
            disabled=disabled
            on:pointerdown=press
            on:pointerup=release
            on:pointercancel=release
            on:lostpointercapture=release
            on:mousedown=|event| event.prevent_default()
            on:click=move |event| {
                if event.detail() == 0 && interaction.can_start() {
                    interaction.on_direction.run(direction);
                    interaction.on_direction_end.run(());
                }
            }
        >
            {children()}
        </button>
    }
}
