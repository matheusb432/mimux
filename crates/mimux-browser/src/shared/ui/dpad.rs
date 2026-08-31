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

    const fn hitbox_clip_class(self) -> &'static str {
        match self {
            Self::Up => "[clip-path:polygon(0_0,100%_0,50%_100%)]",
            Self::Right => "[clip-path:polygon(0_50%,100%_0,100%_100%)]",
            Self::Down => "[clip-path:polygon(50%_0,100%_100%,0_100%)]",
            Self::Left => "[clip-path:polygon(0_0,100%_50%,0_100%)]",
        }
    }

    const fn active_icon_translation_class(self) -> &'static str {
        match self {
            Self::Up => "translate-y-0.5",
            Self::Right => "-translate-x-0.5",
            Self::Down => "-translate-y-0.5",
            Self::Left => "translate-x-0.5",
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

/// Renders a compact directional disc with contiguous wedge hit areas and hold repetition.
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
            data-design="faceted-disc"
            class="relative isolate h-24 w-24 touch-none select-none overflow-hidden rounded-full border border-line bg-surface shadow-popover outline-none focus-within:ring-2 focus-within:ring-accent focus-within:ring-offset-2 focus-within:ring-offset-bg"
            class:border-accent=move || interaction.active_direction.get().is_some()
            class:opacity-40=move || disabled.get()
            class:opacity-50=move || !disabled.get()
            on:pointerdown=|event| {
                event.prevent_default();
                event.stop_propagation();
            }
            on:click=|event| event.stop_propagation()
        >
            <DpadButton
                direction=DpadDirection::Up
                label=labels.direction(DpadDirection::Up)
                interaction
            />
            <DpadButton
                direction=DpadDirection::Right
                label=labels.direction(DpadDirection::Right)
                interaction
            />
            <DpadButton
                direction=DpadDirection::Down
                label=labels.direction(DpadDirection::Down)
                interaction
            />
            <DpadButton
                direction=DpadDirection::Left
                label=labels.direction(DpadDirection::Left)
                interaction
            />

            <span
                aria-hidden="true"
                class="pointer-events-none absolute left-1/2 top-1/2 z-10 h-px w-[142%] -translate-x-1/2 -translate-y-1/2 rotate-45 bg-line"
            ></span>
            <span
                aria-hidden="true"
                class="pointer-events-none absolute left-1/2 top-1/2 z-10 h-px w-[142%] -translate-x-1/2 -translate-y-1/2 -rotate-45 bg-line"
            ></span>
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
    let vertical = matches!(direction, DpadDirection::Up | DpadDirection::Down);
    let horizontal = matches!(direction, DpadDirection::Right | DpadDirection::Left);
    let active_icon_translation_class = direction.active_icon_translation_class();

    view! {
        <button
            node_ref=button
            type="button"
            data-dpad-direction=direction.data_value()
            data-state=move || if active() { "active" } else { "idle" }
            aria-label=label
            disabled=disabled
            class="absolute z-0 grid touch-none select-none place-items-center border-0 bg-surface p-0 text-accent outline-none duration-75 cursor-pointer hover:bg-surface2 hover:text-accent2 motion-safe:transition-colors motion-reduce:transition-none focus-visible:bg-surface2 focus-visible:text-accent2 disabled:pointer-events-none disabled:cursor-default"
            class:inset-x-0=vertical
            class:inset-y-0=horizontal
            class:top-0=direction == DpadDirection::Up
            class:right-0=direction == DpadDirection::Right
            class:bottom-0=direction == DpadDirection::Down
            class:left-0=direction == DpadDirection::Left
            class=("h-1/2", vertical)
            class=("w-1/2", horizontal)
            class=(direction.hitbox_clip_class(), true)
            class:bg-surface2=active
            class:text-accent2=active
            class:opacity-40=move || {
                !interaction.disabled.get()
                    && interaction
                        .active_direction
                        .get()
                        .is_some_and(|active_direction| active_direction != direction)
            }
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
            <span
                class="grid place-items-center motion-safe:transition-transform motion-reduce:transition-none"
                class:scale-90=active
                class=(active_icon_translation_class, active)
            >
                <LucideIcon icon=direction.icon() size=20 />
            </span>
        </button>
    }
}
