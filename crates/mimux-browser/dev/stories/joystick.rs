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
            <div class="joystick-story">
                <div class="joystick-story-heading">
                    <div class="joystick-story-title">"Axis Gate"</div>
                </div>

                <div class="joystick-story-terminal">
                    <div class="joystick-story-prompt">"mimux / terminal"</div>
                    <div>"$ git status --short"</div>
                    <div>"$ cargo test -p mimux-browser"</div>
                    <div class="joystick-story-output">"running terminal interaction tests..."</div>
                    <div>"test result: ok"</div>
                </div>

                <div class="joystick-story-controls">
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

                <div class="joystick-story-status">
                    <span class="joystick-story-status-item">
                        {move || {
                            keyboard_direction
                                .get()
                                .map_or_else(
                                    || "keyboard center".to_owned(),
                                    |direction| { format!("keyboard {direction:?}") },
                                )
                        }}
                    </span>
                    <span class="joystick-story-status-item">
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
