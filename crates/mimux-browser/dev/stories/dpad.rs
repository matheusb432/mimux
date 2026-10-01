use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        cardinal_direction::{CardinalDirection, DirectionalInputLabels},
        dpad::Dpad,
    },
};

const DIRECTION_REPEAT_DELAY_MS: u32 = 150;
const DIRECTION_REPEAT_INTERVAL_MS: u32 = 50;

#[derive(Clone, Copy, Default)]
struct DpadTelemetry {
    emission_count: u32,
    last_direction: Option<CardinalDirection>,
}

#[derive(Clone, Copy)]
struct DpadPreviewSignals {
    active_direction: RwSignal<Option<CardinalDirection>>,
    repeat_active: RwSignal<bool>,
    telemetry: RwSignal<DpadTelemetry>,
}

impl DpadPreviewSignals {
    fn new() -> Self {
        Self {
            active_direction: RwSignal::new(None),
            repeat_active: RwSignal::new(false),
            telemetry: RwSignal::new(DpadTelemetry::default()),
        }
    }

    fn record(self, direction: CardinalDirection) {
        self.repeat_active
            .set(self.active_direction.get_untracked() == Some(direction));
        self.active_direction.set(Some(direction));
        self.telemetry.update(|telemetry| {
            telemetry.emission_count = telemetry.emission_count.saturating_add(1);
            telemetry.last_direction = Some(direction);
        });
    }

    fn finish(self) {
        self.active_direction.set(None);
        self.repeat_active.set(false);
    }
}

const fn direction_label(direction: CardinalDirection) -> &'static str {
    match direction {
        CardinalDirection::Up => "Up",
        CardinalDirection::Right => "Right",
        CardinalDirection::Down => "Down",
        CardinalDirection::Left => "Left",
    }
}

#[component]
fn DpadPreview(disabled: bool) -> impl IntoView {
    let signals = DpadPreviewSignals::new();
    let title = if disabled {
        "Disabled disc"
    } else {
        "Unified disc"
    };
    let description = if disabled {
        "Unavailable input keeps the same compact footprint."
    } else {
        "Four edge-to-center wedges tile one uninterrupted touch surface."
    };

    view! {
        <ComponentPreview>
            <section
                data-dpad-design="faceted-disc"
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

                <div class="relative grid min-h-72 flex-1 place-items-center py-4">
                    <div
                        aria-hidden="true"
                        class="absolute inset-x-8 bottom-8 top-8 overflow-hidden rounded-xl border border-line bg-bg px-4 py-3 font-mono text-caption leading-5 text-dim opacity-60"
                    >
                        <div class="text-accent">"mimux / terminal"</div>
                        <div>"$ cargo test -p mimux-browser"</div>
                        <div class="text-faint">"running directional input checks..."</div>
                        <div>"test result: ok"</div>
                    </div>

                    <div class="relative z-10">
                        <Dpad
                            labels=DirectionalInputLabels::new(
                                "Unified disc directional pad",
                                "Move up",
                                "Move right",
                                "Move down",
                                "Move left",
                            )
                            repeat_delay_ms=DIRECTION_REPEAT_DELAY_MS
                            repeat_interval_ms=DIRECTION_REPEAT_INTERVAL_MS
                            disabled
                            on_direction_start=Callback::new(move |()| {
                                !disabled && signals.active_direction.get_untracked().is_none()
                            })
                            on_direction=Callback::new(move |direction| signals.record(direction))
                            on_direction_end=Callback::new(move |()| signals.finish())
                        />
                    </div>
                </div>

                <footer class="rounded-xl border border-line bg-bg px-3 py-2.5">
                    <div class="flex items-center justify-between gap-3 font-mono text-micro uppercase tracking-overline">
                        <span class="text-faint">"Input"</span>
                        <span data-dpad-status class="text-accent">
                            {move || {
                                if disabled {
                                    return "Unavailable".to_owned();
                                }
                                match signals.active_direction.get() {
                                    Some(direction) if signals.repeat_active.get() => {
                                        format!("Hold {}", direction_label(direction))
                                    }
                                    Some(direction) => {
                                        format!("Press {}", direction_label(direction))
                                    }
                                    None => {
                                        signals
                                            .telemetry
                                            .get()
                                            .last_direction
                                            .map_or_else(
                                                || "Ready".to_owned(),
                                                |direction| format!("Last {}", direction_label(direction)),
                                            )
                                    }
                                }
                            }}
                        </span>
                        <span data-dpad-emission-count class="tabular-nums text-dim">
                            {move || format!("{:03}", signals.telemetry.get().emission_count)}
                        </span>
                    </div>
                    <p class="mt-1.5 text-caption text-dim">
                        "Tap sends once. Hold repeats after 150 ms. Every wedge meets at center."
                    </p>
                </footer>
            </section>
        </ComponentPreview>
    }
}

#[variant]
fn unified_disc() -> AnyView {
    view! { <DpadPreview disabled=false /> }.into_any()
}

#[variant]
fn disabled_disc() -> AnyView {
    view! { <DpadPreview disabled=true /> }.into_any()
}

/// Interactive states for the compact terminal directional input.
#[story(id = "dpad", name = "D-pad")]
const DPAD: () = &[unified_disc, disabled_disc];
