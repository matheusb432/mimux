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
            <section data-dpad-design="faceted-disc" class="dpad-story">
                <header class="dpad-story-header">
                    <div>
                        <h2 class="dpad-story-title">{title}</h2>
                        <p class="dpad-story-description">{description}</p>
                    </div>
                    <span class="dpad-story-mode">"D-PAD"</span>
                </header>

                <div class="dpad-story-stage">
                    <div aria-hidden="true" class="dpad-story-terminal">
                        <div class="dpad-story-input">"mimux / terminal"</div>
                        <div>"$ cargo test -p mimux-browser"</div>
                        <div class="dpad-story-terminal-status">
                            "running directional input checks..."
                        </div>
                        <div>"test result: ok"</div>
                    </div>

                    <div class="dpad-story-control">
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

                <footer class="dpad-story-feedback">
                    <div class="dpad-story-feedback-heading">
                        <span class="dpad-story-terminal-status">"Input"</span>
                        <span data-dpad-status class="dpad-story-input">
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
                        <span data-dpad-emission-count class="dpad-story-emission-count">
                            {move || format!("{:03}", signals.telemetry.get().emission_count)}
                        </span>
                    </div>
                    <p class="dpad-story-help">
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
