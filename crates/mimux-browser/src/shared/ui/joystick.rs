use leptos::{html, prelude::*};

use super::{
    analog_drive::{AnalogDriveOptions, AnalogOffsetPixels, use_analog_drive},
    cardinal_direction::CardinalDirection,
};

const HOUSING_RADIUS_PIXELS: f64 = 32.0;
const HANDLE_RADIUS_PIXELS: f64 = 22.0;
const HANDLE_OVERTRAVEL_PIXELS: f64 = 32.0;
const TRACK_HALF_PIXELS: f64 =
    HOUSING_RADIUS_PIXELS - HANDLE_RADIUS_PIXELS + HANDLE_OVERTRAVEL_PIXELS;
const DEAD_ZONE_PIXELS: f64 = 8.0;
const TICKS_PER_SECOND_MAXIMUM: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoystickAxes {
    Horizontal,
    Vertical,
    HorizontalAndVertical,
}

impl JoystickAxes {
    pub(super) fn includes_horizontal(self) -> bool {
        self != Self::Vertical
    }

    pub(super) fn includes_vertical(self) -> bool {
        self != Self::Horizontal
    }

    fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::HorizontalAndVertical => "both",
        }
    }

    fn role(self) -> &'static str {
        match self {
            Self::Horizontal | Self::Vertical => "slider",
            Self::HorizontalAndVertical => "group",
        }
    }

    fn aria_orientation(self) -> Option<&'static str> {
        match self {
            Self::Horizontal => Some("horizontal"),
            Self::Vertical => Some("vertical"),
            Self::HorizontalAndVertical => None,
        }
    }

    fn aria_keyshortcuts(self) -> &'static str {
        match self {
            Self::Horizontal => "ArrowLeft ArrowRight",
            Self::Vertical => "ArrowUp ArrowDown",
            Self::HorizontalAndVertical => "ArrowUp ArrowRight ArrowDown ArrowLeft",
        }
    }

    fn value_percentage(self, offset_pixels: AnalogOffsetPixels) -> Option<String> {
        match self {
            Self::Horizontal => Some(format!(
                "{:.0}",
                offset_pixels.horizontal / TRACK_HALF_PIXELS * 100.0
            )),
            Self::Vertical => Some(format!(
                "{:.0}",
                offset_pixels.vertical / TRACK_HALF_PIXELS * 100.0
            )),
            Self::HorizontalAndVertical => None,
        }
    }
}

#[component]
pub fn Joystick(
    children: Children,
    axes: JoystickAxes,
    #[prop(into)] aria_label: Signal<String>,
    on_drive_start: Callback<(), bool>,
    on_drive: Callback<CardinalDirection>,
    on_drive_end: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] initial_tick_on_engage: bool,
    #[prop(default = TICKS_PER_SECOND_MAXIMUM)] ticks_per_second_maximum: f64,
) -> impl IntoView {
    let interaction_surface = NodeRef::<html::Div>::new();
    let guarded_drive_start =
        Callback::new(move |()| !disabled.get_untracked() && on_drive_start.run(()));
    let drive = use_analog_drive(
        AnalogDriveOptions {
            axes,
            track_half_pixels: TRACK_HALF_PIXELS,
            dead_zone_pixels: DEAD_ZONE_PIXELS,
            ticks_per_second_maximum,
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
            class="ui-joystick"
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
                class="ui-joystick-knob"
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
    let vertical = axes.includes_vertical();
    view! {
        <span
            aria-hidden="true"
            data-direction="left"
            class="ui-joystick-marker"
            data-hidden=(!horizontal).to_string()
            data-active=move || active.get().to_string()
        ></span>
        <span
            aria-hidden="true"
            data-direction="right"
            class="ui-joystick-marker"
            data-hidden=(!horizontal).to_string()
            data-active=move || active.get().to_string()
        ></span>
        <span
            aria-hidden="true"
            data-direction="up"
            class="ui-joystick-marker"
            data-hidden=(!vertical).to_string()
            data-active=move || active.get().to_string()
        ></span>
        <span
            aria-hidden="true"
            data-direction="down"
            class="ui-joystick-marker"
            data-hidden=(!vertical).to_string()
            data-active=move || active.get().to_string()
        ></span>
    }
}
