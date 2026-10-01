use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        cardinal_direction::CardinalDirection,
        joystick::{Joystick, JoystickAxes},
        lucide_icon::LucideIcon,
    },
};

#[variant]
fn axis_gate() -> AnyView {
    joystick_pair()
}

fn joystick_pair() -> AnyView {
    let keyboard_direction = RwSignal::new(None::<CardinalDirection>);
    let scroll_ticks = RwSignal::new(0_i32);
    let accepts_drive = Callback::new(|()| true);
    let end_drive = Callback::new(|()| {});

    view! {
        <ComponentPreview>
            <div class="relative h-112 w-full overflow-hidden bg-bg2">
                <div class="absolute inset-x-5 top-5 z-10 text-center">
                    <div class="text-sm font-semibold text-text">"Axis Gate"</div>
                </div>

                <div class="absolute inset-x-9 top-28 bottom-22 overflow-hidden rounded-xl border border-line bg-bg px-5 py-4 font-mono text-caption leading-5 text-dim opacity-75">
                    <div class="text-accent">"mimux / terminal"</div>
                    <div>"$ git status --short"</div>
                    <div>"$ cargo test -p mimux-browser"</div>
                    <div class="text-faint">"running terminal interaction tests..."</div>
                    <div>"test result: ok"</div>
                </div>

                <div class="absolute inset-x-9 top-1/2 z-20 flex -translate-y-1/2 items-center justify-between">
                    <Joystick
                        axes=JoystickAxes::HorizontalAndVertical
                        aria_label="Keyboard joystick".to_owned()
                        on_drive_start=accepts_drive
                        on_drive=Callback::new(move |direction| {
                            keyboard_direction.set(Some(direction));
                        })
                        on_drive_end=end_drive
                        initial_tick_on_engage=true
                    >
                        <LucideIcon icon=icondata::LuKeyboard size=20 />
                    </Joystick>

                    <Joystick
                        axes=JoystickAxes::Vertical
                        aria_label="Scroll joystick".to_owned()
                        on_drive_start=accepts_drive
                        on_drive=Callback::new(move |direction| {
                            let ticks = match direction {
                                CardinalDirection::Up => -1,
                                CardinalDirection::Down => 1,
                                _ => return,
                            };
                            scroll_ticks.update(|total| *total = total.saturating_add(ticks));
                        })
                        on_drive_end=end_drive
                    >
                        <LucideIcon icon=icondata::LuChevronsUpDown size=20 />
                    </Joystick>
                </div>

                <div class="absolute inset-x-4 bottom-4 flex items-center justify-center gap-2 font-mono text-micro text-dim">
                    <span class="rounded-md border border-line bg-surface px-2 py-1">
                        {move || {
                            keyboard_direction
                                .get()
                                .map_or_else(
                                    || "keyboard center".to_owned(),
                                    |direction| { format!("keyboard {direction:?}") },
                                )
                        }}
                    </span>
                    <span class="rounded-md border border-line bg-surface px-2 py-1">
                        {move || format!("scroll {:+}", scroll_ticks.get())}
                    </span>
                </div>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "terminal-joysticks", name = "Terminal Joysticks")]
const TERMINAL_JOYSTICKS: () = &[axis_gate];
