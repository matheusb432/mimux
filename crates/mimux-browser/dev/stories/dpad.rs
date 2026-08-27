use holt_book::{story, variant};
use leptos::prelude::*;
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};

use crate::{
    dpad::{self, Dpad, DpadLabels},
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
};

const DIRECTION_REPEAT_DELAY_MS: u32 = 150;
const DIRECTION_REPEAT_INTERVAL_MS: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DpadDirection {
    Up,
    Right,
    Down,
    Left,
}

impl DpadDirection {
    const fn label(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Right => "Right",
            Self::Down => "Down",
            Self::Left => "Left",
        }
    }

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

#[derive(Clone, Copy)]
enum DpadButtonPresentation {
    SplitAxis,
    Orbit,
}

impl DpadButtonPresentation {
    const fn button_class(self) -> &'static str {
        match self {
            Self::SplitAxis => {
                "relative grid h-14 w-20 touch-none select-none place-items-center rounded-2xl border border-line bg-surface text-text shadow-popover outline-none duration-75 hover:border-accent hover:text-accent motion-safe:transition-transform motion-reduce:transition-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-bg disabled:pointer-events-none disabled:opacity-40"
            }
            Self::Orbit => {
                "relative grid h-16 w-16 touch-none select-none place-items-center rounded-full border-2 border-line bg-surface text-text shadow-popover outline-none duration-75 hover:border-accent hover:text-accent motion-safe:transition-transform motion-reduce:transition-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-bg disabled:pointer-events-none disabled:opacity-40"
            }
        }
    }

    const fn active_transform_class(self, direction: DpadDirection) -> &'static str {
        match self {
            Self::SplitAxis => match direction {
                DpadDirection::Up => "-translate-y-1 scale-95",
                DpadDirection::Right => "translate-x-1 scale-95",
                DpadDirection::Down => "translate-y-1 scale-95",
                DpadDirection::Left => "-translate-x-1 scale-95",
            },
            Self::Orbit => "scale-90",
        }
    }

    const fn icon_size(self) -> u8 {
        match self {
            Self::SplitAxis => 24,
            Self::Orbit => 30,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct DpadTelemetry {
    emission_count: u32,
    last_direction: Option<DpadDirection>,
}

#[derive(Clone, Copy)]
struct DpadPreviewSignals {
    active_direction: RwSignal<Option<DpadDirection>>,
    repeat_active: RwSignal<bool>,
    telemetry: RwSignal<DpadTelemetry>,
    on_input: Callback<DpadDirection>,
}

fn create_dpad_preview_signals() -> DpadPreviewSignals {
    let active_direction = RwSignal::new(None);
    let repeat_active = RwSignal::new(false);
    let telemetry = RwSignal::new(DpadTelemetry::default());
    let on_input = Callback::new(move |direction| {
        telemetry.update(|telemetry| {
            telemetry.emission_count = telemetry.emission_count.saturating_add(1);
            telemetry.last_direction = Some(direction);
        });
    });

    DpadPreviewSignals {
        active_direction,
        repeat_active,
        telemetry,
        on_input,
    }
}

#[component]
fn DirectionButton(
    direction: DpadDirection,
    presentation: DpadButtonPresentation,
    signals: DpadPreviewSignals,
) -> impl IntoView {
    let active_pointer_id = RwSignal::new(None::<i32>);
    let active = move || signals.active_direction.get() == Some(direction);
    let disabled = move || {
        signals
            .active_direction
            .get()
            .is_some_and(|active_direction| active_direction != direction)
    };
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || signals.on_input.run(direction),
        u64::from(DIRECTION_REPEAT_INTERVAL_MS),
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } = use_timeout_fn(
        move |()| {
            if signals.active_direction.get_untracked() == Some(direction) {
                signals.repeat_active.set(true);
                resume();
            }
        },
        f64::from(DIRECTION_REPEAT_DELAY_MS),
    );

    let press = move |event: web_sys::PointerEvent| {
        event.prevent_default();
        if signals.active_direction.get_untracked().is_some() {
            return;
        }

        signals.active_direction.set(Some(direction));
        signals.repeat_active.set(false);
        active_pointer_id.set(Some(event.pointer_id()));
        signals.on_input.run(direction);
        start(());
    };
    let release = move |event: web_sys::PointerEvent| {
        if active_pointer_id.get_untracked() != Some(event.pointer_id())
            || signals.active_direction.get_untracked() != Some(direction)
        {
            return;
        }

        active_pointer_id.set(None);
        signals.active_direction.set(None);
        signals.repeat_active.set(false);
        stop();
        pause();
    };
    let active_transform_class = presentation.active_transform_class(direction);

    view! {
        <button
            type="button"
            data-dpad-direction=direction.data_value()
            data-state=move || if active() { "active" } else { "idle" }
            aria-label=format!("Move {}", direction.label().to_lowercase())
            disabled=disabled
            class=presentation.button_class()
            class:border-accent=active
            class:bg-surface2=active
            class:text-accent=active
            class=(active_transform_class, active)
            on:pointerdown=press
            on:pointerup=release.clone()
            on:pointercancel=release.clone()
            on:pointerleave=release
            on:click=move |event| {
                if event.detail() == 0 {
                    signals.on_input.run(direction);
                }
            }
        >
            <span
                aria-hidden="true"
                class="absolute inset-2 rounded-[inherit] border border-transparent"
                class:border-accent=active
                class:opacity-60=active
            ></span>
            <span class="relative z-10">
                <LucideIcon icon=direction.icon() size=presentation.icon_size() />
            </span>
        </button>
    }
}

#[component]
fn PreviewFrame(
    title: &'static str,
    description: &'static str,
    design: &'static str,
    signals: DpadPreviewSignals,
    children: Children,
) -> impl IntoView {
    view! {
        <ComponentPreview>
            <section
                data-dpad-design=design
                class="flex min-h-112 w-full flex-col bg-bg2 px-5 pb-5 pt-4"
            >
                <header class="flex items-start justify-between gap-4">
                    <div>
                        <h2 class="text-sm font-semibold tracking-wide text-text">{title}</h2>
                        <p class="mt-1 text-xs text-faint">{description}</p>
                    </div>
                    <span class="rounded-full border border-line bg-surface px-2 py-1 font-mono text-micro tracking-overline text-dim">
                        "D-PAD"
                    </span>
                </header>

                <div class="grid min-h-72 flex-1 place-items-center py-4">{children()}</div>

                <footer class="rounded-xl border border-line bg-bg px-3 py-2.5">
                    <div class="flex items-center justify-between gap-3 font-mono text-micro uppercase tracking-overline">
                        <span class="text-faint">"Input"</span>
                        <span data-dpad-status class="text-accent">
                            {move || {
                                match signals.active_direction.get() {
                                    Some(direction) if signals.repeat_active.get() => {
                                        format!("Hold {}", direction.label())
                                    }
                                    Some(direction) => format!("Press {}", direction.label()),
                                    None => {
                                        signals
                                            .telemetry
                                            .get()
                                            .last_direction
                                            .map_or_else(
                                                || "Ready".to_owned(),
                                                |direction| format!("Last {}", direction.label()),
                                            )
                                    }
                                }
                            }}
                        </span>
                        <span data-dpad-emission-count class="tabular-nums text-dim">
                            {move || { format!("{:03}", signals.telemetry.get().emission_count) }}
                        </span>
                    </div>
                    <p class="mt-1.5 text-caption text-dim">
                        "Tap sends once. Hold repeats after 150 ms. One direction locks at a time."
                    </p>
                </footer>
            </section>
        </ComponentPreview>
    }
}

#[component]
fn OutlineCross(signals: DpadPreviewSignals) -> impl IntoView {
    let on_direction = Callback::new(move |direction| {
        let direction = match direction {
            dpad::DpadDirection::Up => DpadDirection::Up,
            dpad::DpadDirection::Right => DpadDirection::Right,
            dpad::DpadDirection::Down => DpadDirection::Down,
            dpad::DpadDirection::Left => DpadDirection::Left,
        };
        signals
            .repeat_active
            .set(signals.active_direction.get_untracked() == Some(direction));
        signals.active_direction.set(Some(direction));
        signals.on_input.run(direction);
    });

    view! {
        <Dpad
            labels=DpadLabels::new(
                "Outline cross directional pad",
                "Move up",
                "Move right",
                "Move down",
                "Move left",
            )
            repeat_delay_ms=DIRECTION_REPEAT_DELAY_MS
            repeat_interval_ms=DIRECTION_REPEAT_INTERVAL_MS
            on_direction_start=Callback::new(move |()| {
                signals.active_direction.get_untracked().is_none()
            })
            on_direction
            on_direction_end=Callback::new(move |()| {
                signals.active_direction.set(None);
                signals.repeat_active.set(false);
            })
        />
    }
}

#[component]
fn SplitAxes(signals: DpadPreviewSignals) -> impl IntoView {
    view! {
        <div class="flex w-full items-center justify-center gap-4">
            <div
                role="group"
                aria-label="Vertical directions"
                class="flex flex-col items-center gap-3 rounded-3xl border border-line bg-bg p-3 shadow-popover"
            >
                <span class="font-mono text-micro tracking-overline text-faint">"VERTICAL"</span>
                <DirectionButton
                    direction=DpadDirection::Up
                    presentation=DpadButtonPresentation::SplitAxis
                    signals
                />
                <div aria-hidden="true" class="h-px w-10 bg-line"></div>
                <DirectionButton
                    direction=DpadDirection::Down
                    presentation=DpadButtonPresentation::SplitAxis
                    signals
                />
            </div>

            <div
                role="group"
                aria-label="Horizontal directions"
                class="flex flex-col items-center gap-4 rounded-3xl border border-line bg-bg p-3 shadow-popover"
            >
                <span class="font-mono text-micro tracking-overline text-faint">"HORIZONTAL"</span>
                <div class="flex items-center gap-4">
                    <DirectionButton
                        direction=DpadDirection::Left
                        presentation=DpadButtonPresentation::SplitAxis
                        signals
                    />
                    <DirectionButton
                        direction=DpadDirection::Right
                        presentation=DpadButtonPresentation::SplitAxis
                        signals
                    />
                </div>
                <div aria-hidden="true" class="flex w-full items-center gap-2">
                    <span class="h-px flex-1 bg-line"></span>
                    <span class="h-2 w-2 rounded-full bg-accent opacity-60"></span>
                    <span class="h-px flex-1 bg-line"></span>
                </div>
            </div>
        </div>
    }
}

#[component]
fn OrbitPods(signals: DpadPreviewSignals) -> impl IntoView {
    view! {
        <div
            role="group"
            aria-label="Orbit pod directional pad"
            class="relative h-60 w-60 rounded-full border border-line bg-bg shadow-popover"
        >
            <div
                aria-hidden="true"
                class="absolute inset-5 rounded-full border border-dashed border-line"
            ></div>
            <div class="absolute left-1/2 top-2 -translate-x-1/2">
                <DirectionButton
                    direction=DpadDirection::Up
                    presentation=DpadButtonPresentation::Orbit
                    signals
                />
            </div>
            <div class="absolute right-2 top-1/2 -translate-y-1/2">
                <DirectionButton
                    direction=DpadDirection::Right
                    presentation=DpadButtonPresentation::Orbit
                    signals
                />
            </div>
            <div class="absolute bottom-2 left-1/2 -translate-x-1/2">
                <DirectionButton
                    direction=DpadDirection::Down
                    presentation=DpadButtonPresentation::Orbit
                    signals
                />
            </div>
            <div class="absolute left-2 top-1/2 -translate-y-1/2">
                <DirectionButton
                    direction=DpadDirection::Left
                    presentation=DpadButtonPresentation::Orbit
                    signals
                />
            </div>

            <div class="absolute left-1/2 top-1/2 grid h-20 w-20 -translate-x-1/2 -translate-y-1/2 place-items-center rounded-full border border-line bg-surface text-center">
                <span
                    aria-hidden="true"
                    class="absolute inset-1 rounded-full border border-accent opacity-0"
                    class:opacity-40=move || signals.active_direction.get().is_some()
                    class=("motion-safe:animate-ping", move || signals.repeat_active.get())
                ></span>
                <span class="relative font-mono text-micro uppercase tracking-overline text-accent">
                    {move || {
                        signals.active_direction.get().map_or("Ready", DpadDirection::label)
                    }}
                </span>
            </div>
        </div>
    }
}

#[variant]
fn outline_cross() -> AnyView {
    let signals = create_dpad_preview_signals();
    view! {
        <PreviewFrame
            title="Outline cross"
            description="Flat separated targets with a generous central dead zone."
            design="outline-cross"
            signals
        >
            <OutlineCross signals />
        </PreviewFrame>
    }
    .into_any()
}

#[variant]
fn split_axes() -> AnyView {
    let signals = create_dpad_preview_signals();
    view! {
        <PreviewFrame
            title="Split axes"
            description="Vertical and horizontal movement use distinct rails."
            design="split-axes"
            signals
        >
            <SplitAxes signals />
        </PreviewFrame>
    }
    .into_any()
}

#[variant]
fn orbit_pods() -> AnyView {
    let signals = create_dpad_preview_signals();
    view! {
        <PreviewFrame
            title="Orbit pods"
            description="Round gamepad targets with radial hold feedback."
            design="orbit-pods"
            signals
        >
            <OrbitPods signals />
        </PreviewFrame>
    }
    .into_any()
}

/// Interactive precision-first directional pad studies.
#[story(id = "dpad-designs", name = "D-pad Designs")]
const DPAD_DESIGNS: () = &[outline_cross, split_axes, orbit_pods];
