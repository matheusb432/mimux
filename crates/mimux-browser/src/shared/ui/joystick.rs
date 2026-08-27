use leptos::{html, prelude::*};

use super::analog_drive::{AnalogDriveOptions, AnalogOffsetPixels, use_analog_drive};

const HOUSING_RADIUS_PIXELS: f64 = 32.0;
const HANDLE_RADIUS_PIXELS: f64 = 22.0;
const HANDLE_OVERTRAVEL_PIXELS: f64 = 32.0;
const TRACK_HALF_PIXELS: f64 =
    HOUSING_RADIUS_PIXELS - HANDLE_RADIUS_PIXELS + HANDLE_OVERTRAVEL_PIXELS;
const DEAD_ZONE_PIXELS: f64 = 8.0;
const TICKS_PER_SECOND_MAXIMUM: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoystickAxes {
    Vertical,
    HorizontalAndVertical,
}

impl JoystickAxes {
    pub(super) fn includes_horizontal(self) -> bool {
        self == Self::HorizontalAndVertical
    }

    fn name(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::HorizontalAndVertical => "both",
        }
    }

    fn role(self) -> &'static str {
        match self {
            Self::Vertical => "slider",
            Self::HorizontalAndVertical => "group",
        }
    }

    fn aria_orientation(self) -> Option<&'static str> {
        match self {
            Self::Vertical => Some("vertical"),
            Self::HorizontalAndVertical => None,
        }
    }

    fn aria_keyshortcuts(self) -> &'static str {
        match self {
            Self::Vertical => "ArrowUp ArrowDown",
            Self::HorizontalAndVertical => "ArrowUp ArrowRight ArrowDown ArrowLeft",
        }
    }

    fn value_percentage(self, offset_pixels: AnalogOffsetPixels) -> Option<String> {
        match self {
            Self::Vertical => Some(format!(
                "{:.0}",
                offset_pixels.vertical / TRACK_HALF_PIXELS * 100.0
            )),
            Self::HorizontalAndVertical => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoystickDirection {
    Up,
    Right,
    Down,
    Left,
}

#[component]
pub fn Joystick(
    children: Children,
    axes: JoystickAxes,
    #[prop(into)] aria_label: Signal<String>,
    on_drive_start: Callback<(), bool>,
    on_drive: Callback<JoystickDirection>,
    on_drive_end: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] initial_tick_on_engage: bool,
) -> impl IntoView {
    let interaction_surface = NodeRef::<html::Div>::new();
    let guarded_drive_start =
        Callback::new(move |()| !disabled.get_untracked() && on_drive_start.run(()));
    let drive = use_analog_drive(
        AnalogDriveOptions {
            axes,
            track_half_pixels: TRACK_HALF_PIXELS,
            dead_zone_pixels: DEAD_ZONE_PIXELS,
            ticks_per_second_maximum: TICKS_PER_SECOND_MAXIMUM,
            initial_tick_on_engage,
        },
        interaction_surface,
        guarded_drive_start,
        on_drive,
        on_drive_end,
    );

    view! {
        <div
            node_ref=interaction_surface
            data-design="axis-gate"
            data-axis=axes.name()
            data-state=move || if drive.active.get() { "active" } else { "idle" }
            role=axes.role()
            aria-label=move || aria_label.get()
            aria-orientation=axes.aria_orientation()
            aria-keyshortcuts=axes.aria_keyshortcuts()
            aria-valuemin=(axes != JoystickAxes::HorizontalAndVertical).then_some("-100")
            aria-valuemax=(axes != JoystickAxes::HorizontalAndVertical).then_some("100")
            aria-valuenow=move || axes.value_percentage(drive.offset_pixels.get())
            aria-disabled=move || disabled.get().to_string()
            tabindex=move || if disabled.get() { "-1" } else { "0" }
            class="group relative grid h-16 w-16 touch-none select-none place-items-center overflow-visible rounded-full border border-line bg-surface cursor-grab focus:outline-none focus-visible:ring-2 focus-visible:ring-accent active:cursor-grabbing"
            class:border-accent=move || drive.active.get()
            class:opacity-40=move || disabled.get()
            class:opacity-70=move || !disabled.get()
            on:pointerdown=move |event| drive.on_pointer_down.run(event)
            on:pointermove=move |event| drive.on_pointer_move.run(event)
            on:pointerup=move |event| drive.on_pointer_up.run(event)
            on:pointercancel=move |event| drive.on_pointer_cancel.run(event)
            on:lostpointercapture=move |event| drive.on_pointer_capture_lost.run(event)
            on:keydown=move |event| drive.on_key_down.run(event)
        >
            <JoystickEndStops axes active=drive.active />
            <div
                aria-hidden="true"
                class="relative z-10 grid h-touch-target w-touch-target place-items-center rounded-full border border-line bg-bg text-accent motion-safe:transition-transform motion-reduce:transition-none"
                class:border-accent=move || drive.active.get()
                class=("duration-0", move || drive.active.get())
                class=("duration-100", move || !drive.active.get())
                style:transform=move || drive.offset_pixels.get().transform()
            >
                {children()}
            </div>
        </div>
    }
}

#[component]
fn JoystickEndStops(axes: JoystickAxes, active: RwSignal<bool>) -> impl IntoView {
    let horizontal = axes.includes_horizontal();
    view! {
        <span
            aria-hidden="true"
            data-direction="left"
            class="absolute left-0.5 h-1.5 w-1.5 rounded-full bg-faint"
            class=("hidden", !horizontal)
            class:bg-accent=move || active.get()
        ></span>
        <span
            aria-hidden="true"
            data-direction="right"
            class="absolute right-0.5 h-1.5 w-1.5 rounded-full bg-faint"
            class=("hidden", !horizontal)
            class:bg-accent=move || active.get()
        ></span>
        <span
            aria-hidden="true"
            data-direction="up"
            class="absolute top-0.5 h-1.5 w-1.5 rounded-full bg-faint"
            class:bg-accent=move || active.get()
        ></span>
        <span
            aria-hidden="true"
            data-direction="down"
            class="absolute bottom-0.5 h-1.5 w-1.5 rounded-full bg-faint"
            class:bg-accent=move || active.get()
        ></span>
    }
}
