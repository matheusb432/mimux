use leptos::{html, prelude::*};
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};

use super::lucide_icon::LucideIcon;

/// One cardinal direction emitted by a [`Dpad`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpadDirection {
    Up,
    Right,
    Down,
    Left,
}

impl DpadDirection {
    const fn data_value(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Right => "right",
            Self::Down => "down",
            Self::Left => "left",
        }
    }

    const fn icon(self) -> icondata::Icon {
        match self {
            Self::Up => icondata::LuChevronUp,
            Self::Right => icondata::LuChevronRight,
            Self::Down => icondata::LuChevronDown,
            Self::Left => icondata::LuChevronLeft,
        }
    }
}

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

    fn direction(&self, direction: DpadDirection) -> String {
        match direction {
            DpadDirection::Up => self.up.clone(),
            DpadDirection::Right => self.right.clone(),
            DpadDirection::Down => self.down.clone(),
            DpadDirection::Left => self.left.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct DpadInteraction {
    active_direction: RwSignal<Option<DpadDirection>>,
    repeat_delay_ms: u32,
    repeat_interval_ms: u32,
    disabled: Signal<bool>,
    on_direction_start: Callback<(), bool>,
    on_direction: Callback<DpadDirection>,
    on_direction_end: Callback<()>,
}

/// Renders a precision-first four-button directional pad with press-and-hold repetition.
#[component]
pub fn Dpad(
    labels: DpadLabels,
    repeat_delay_ms: u32,
    repeat_interval_ms: u32,
    on_direction_start: Callback<(), bool>,
    on_direction: Callback<DpadDirection>,
    on_direction_end: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let interaction = DpadInteraction {
        active_direction: RwSignal::new(None),
        repeat_delay_ms,
        repeat_interval_ms,
        disabled,
        on_direction_start,
        on_direction,
        on_direction_end,
    };

    view! {
        <div
            role="group"
            aria-label=labels.group
            aria-disabled=move || disabled.get().to_string()
            data-state=move || {
                if interaction.active_direction.get().is_some() { "active" } else { "idle" }
            }
            class="grid h-32 w-32 grid-cols-3 grid-rows-3 place-items-center gap-2"
            class:opacity-40=move || disabled.get()
            class:opacity-70=move || !disabled.get()
        >
            <div class="col-start-2 row-start-1">
                <DpadButton
                    direction=DpadDirection::Up
                    label=labels.direction(DpadDirection::Up)
                    interaction
                />
            </div>
            <div class="col-start-1 row-start-2">
                <DpadButton
                    direction=DpadDirection::Left
                    label=labels.direction(DpadDirection::Left)
                    interaction
                />
            </div>
            <div class="col-start-3 row-start-2">
                <DpadButton
                    direction=DpadDirection::Right
                    label=labels.direction(DpadDirection::Right)
                    interaction
                />
            </div>
            <div class="col-start-2 row-start-3">
                <DpadButton
                    direction=DpadDirection::Down
                    label=labels.direction(DpadDirection::Down)
                    interaction
                />
            </div>
        </div>
    }
}

#[component]
fn DpadButton(
    direction: DpadDirection,
    label: String,
    interaction: DpadInteraction,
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
            if interaction.active_direction.get_untracked() == Some(direction)
                && !interaction.disabled.get_untracked()
            {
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
            if interaction.active_direction.get_untracked() == Some(direction)
                && !interaction.disabled.get_untracked()
            {
                resume();
            }
        },
        f64::from(interaction.repeat_delay_ms),
    );

    let press = move |event: web_sys::PointerEvent| {
        event.prevent_default();
        if interaction.disabled.get_untracked()
            || interaction.active_direction.get_untracked().is_some()
            || !interaction.on_direction_start.run(())
        {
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
            data-dpad-direction=direction.data_value()
            data-state=move || if active() { "active" } else { "idle" }
            aria-label=label
            disabled=disabled
            class="grid h-touch-target w-touch-target touch-none select-none place-items-center rounded-full border border-line bg-bg/80 text-accent outline-none duration-75 cursor-pointer hover:border-accent hover:bg-surface/60 motion-safe:transition-transform motion-safe:active:scale-95 motion-reduce:transition-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-bg disabled:pointer-events-none"
            class:border-accent=active
            class:opacity-40=move || {
                !interaction.disabled.get()
                    && interaction
                        .active_direction
                        .get()
                        .is_some_and(|active_direction| active_direction != direction)
            }
            class=("scale-95", active)
            on:pointerdown=press
            on:pointerup=release
            on:pointercancel=release
            on:lostpointercapture=release
            on:mousedown=|event| event.prevent_default()
            on:click=move |event| {
                if event.detail() == 0 && !interaction.disabled.get_untracked()
                    && interaction.active_direction.get_untracked().is_none()
                    && interaction.on_direction_start.run(())
                {
                    interaction.on_direction.run(direction);
                    interaction.on_direction_end.run(());
                }
            }
        >
            <LucideIcon icon=direction.icon() size=20 />
        </button>
    }
}
