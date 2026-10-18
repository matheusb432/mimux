use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;

use super::{cardinal_direction::CardinalDirection, joystick::JoystickAxes};

const ANIMATION_FRAME_DURATION_MS: f64 = 16.0;

type AnimationFrameCallbackHolder = Rc<RefCell<Option<Closure<dyn FnMut()>>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DriveGeneration(u64);

impl DriveGeneration {
    fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct AnalogOffsetPixels {
    pub(super) horizontal: f64,
    pub(super) vertical: f64,
}

impl AnalogOffsetPixels {
    fn magnitude(self) -> f64 {
        self.horizontal.hypot(self.vertical)
    }

    pub(super) fn transform(self) -> String {
        format!("translate3d({}px,{}px,0)", self.horizontal, self.vertical)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct PointerPositionPixels {
    horizontal: f64,
    vertical: f64,
}

impl PointerPositionPixels {
    fn new(client_x: i32, client_y: i32) -> Self {
        Self {
            horizontal: f64::from(client_x),
            vertical: f64::from(client_y),
        }
    }

    fn offset_from(self, start: Self) -> AnalogOffsetPixels {
        AnalogOffsetPixels {
            horizontal: self.horizontal - start.horizontal,
            vertical: self.vertical - start.vertical,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct AnalogDrive {
    pub(super) active: RwSignal<bool>,
    pub(super) offset_pixels: RwSignal<AnalogOffsetPixels>,
    pub(super) on_pointer_down: Callback<web_sys::PointerEvent>,
    pub(super) on_pointer_move: Callback<web_sys::PointerEvent>,
    pub(super) on_pointer_up: Callback<web_sys::PointerEvent>,
    pub(super) on_pointer_cancel: Callback<web_sys::PointerEvent>,
    pub(super) on_pointer_capture_lost: Callback<web_sys::PointerEvent>,
    pub(super) on_key_down: Callback<web_sys::KeyboardEvent>,
}

#[derive(Clone)]
struct PointerDriveState {
    active_pointer_id: Rc<Cell<Option<i32>>>,
    start_position_pixels: Rc<Cell<PointerPositionPixels>>,
    engaged: Rc<Cell<bool>>,
    active: RwSignal<bool>,
    offset_pixels: RwSignal<AnalogOffsetPixels>,
    interaction_surface: NodeRef<html::Div>,
    options: AnalogDriveOptions,
    on_drive_start: Callback<(), bool>,
    on_drive: Callback<CardinalDirection>,
    on_drive_end: Callback<()>,
    component_alive: Rc<Cell<bool>>,
    drive_generation: Rc<Cell<DriveGeneration>>,
}

impl PointerDriveState {
    fn matches(&self, pointer_id: i32) -> bool {
        self.active_pointer_id.get() == Some(pointer_id)
    }

    fn finish(&self, pointer_id: i32, release_capture: bool) {
        if !self.matches(pointer_id) {
            return;
        }

        self.active_pointer_id.set(None);
        self.active.set(false);
        self.offset_pixels.set(AnalogOffsetPixels::default());
        if release_capture && let Some(interaction_surface) = self.interaction_surface.get() {
            let _ = interaction_surface.release_pointer_capture(pointer_id);
        }
        self.on_drive_end.run(());
    }
}

#[derive(Clone, Copy)]
pub(super) struct AnalogDriveOptions {
    pub(super) axes: JoystickAxes,
    pub(super) track_half_pixels: f64,
    pub(super) dead_zone_pixels: f64,
    pub(super) ticks_per_second_maximum: f64,
    pub(super) initial_tick_on_engage: bool,
}

pub(super) fn use_analog_drive(
    options: AnalogDriveOptions,
    interaction_surface: NodeRef<html::Div>,
    on_drive_start: Callback<(), bool>,
    on_drive: Callback<CardinalDirection>,
    on_drive_end: Callback<()>,
) -> AnalogDrive {
    let active = RwSignal::new(false);
    let offset_pixels = RwSignal::new(AnalogOffsetPixels::default());
    let component_alive = Rc::new(Cell::new(true));
    let state = PointerDriveState {
        active_pointer_id: Rc::new(Cell::new(None)),
        start_position_pixels: Rc::new(Cell::new(PointerPositionPixels::default())),
        engaged: Rc::new(Cell::new(false)),
        active,
        offset_pixels,
        interaction_surface,
        options,
        on_drive_start,
        on_drive,
        on_drive_end,
        component_alive: Rc::clone(&component_alive),
        drive_generation: Rc::new(Cell::new(DriveGeneration::default())),
    };

    on_cleanup({
        let component_alive = SendWrapper::new(component_alive);
        move || component_alive.set(false)
    });

    AnalogDrive {
        active,
        offset_pixels,
        on_pointer_down: pointer_down_callback(state.clone()),
        on_pointer_move: pointer_move_callback(state.clone()),
        on_pointer_up: pointer_finish_callback(state.clone(), true, true),
        on_pointer_cancel: pointer_finish_callback(state.clone(), true, false),
        on_pointer_capture_lost: pointer_finish_callback(state.clone(), false, false),
        on_key_down: key_down_callback(state),
    }
}

fn pointer_down_callback(state: PointerDriveState) -> Callback<web_sys::PointerEvent> {
    let state = SendWrapper::new(state);
    Callback::new(move |event: web_sys::PointerEvent| {
        if event.button() != 0 || state.active_pointer_id.get().is_some() {
            return;
        }
        event.prevent_default();
        if !state.on_drive_start.run(()) {
            return;
        }

        let pointer_id = event.pointer_id();
        state.active_pointer_id.set(Some(pointer_id));
        state.start_position_pixels.set(PointerPositionPixels::new(
            event.client_x(),
            event.client_y(),
        ));
        state.engaged.set(false);
        state.offset_pixels.set(AnalogOffsetPixels::default());
        state.active.set(true);
        if let Some(interaction_surface) = state.interaction_surface.get() {
            let _ = interaction_surface.set_pointer_capture(pointer_id);
        }
        start_analog_drive(
            state.offset_pixels,
            state.active,
            state.options,
            state.on_drive,
            Rc::clone(&state.component_alive),
            Rc::clone(&state.drive_generation),
        );
    })
}

fn pointer_move_callback(state: PointerDriveState) -> Callback<web_sys::PointerEvent> {
    let state = SendWrapper::new(state);
    Callback::new(move |event: web_sys::PointerEvent| {
        if !state.matches(event.pointer_id()) {
            return;
        }
        event.prevent_default();
        let offset_pixels = constrain_offset(
            state.options.axes,
            PointerPositionPixels::new(event.client_x(), event.client_y())
                .offset_from(state.start_position_pixels.get()),
            state.options.track_half_pixels,
        );
        state.offset_pixels.set(offset_pixels);

        if let Some(direction) = analog_direction(
            state.options.axes,
            offset_pixels,
            state.options.dead_zone_pixels,
        ) && !state.engaged.replace(true)
            && state.options.initial_tick_on_engage
        {
            state.on_drive.run(direction);
        }
    })
}

fn pointer_finish_callback(
    state: PointerDriveState,
    release_capture: bool,
    prevent_default: bool,
) -> Callback<web_sys::PointerEvent> {
    let state = SendWrapper::new(state);
    Callback::new(move |event: web_sys::PointerEvent| {
        if !state.matches(event.pointer_id()) {
            return;
        }
        if prevent_default {
            event.prevent_default();
        }
        state.finish(event.pointer_id(), release_capture);
    })
}

fn drive_from_keyboard(state: &PointerDriveState, event: &web_sys::KeyboardEvent) {
    let Some(direction) = keyboard_drive_direction(state.options.axes, event.key().as_str()) else {
        return;
    };
    event.prevent_default();
    if state.on_drive_start.run(()) {
        state.on_drive.run(direction);
        state.on_drive_end.run(());
    }
}

fn key_down_callback(state: PointerDriveState) -> Callback<web_sys::KeyboardEvent> {
    let state = SendWrapper::new(state);
    Callback::new(move |event: web_sys::KeyboardEvent| {
        drive_from_keyboard(&state, &event);
    })
}

fn schedule_animation_frame(callback: &Closure<dyn FnMut()>) {
    if let Some(window) = web_sys::window() {
        let _ = window.request_animation_frame(callback.as_ref().unchecked_ref());
    }
}

fn start_analog_drive(
    offset_pixels: RwSignal<AnalogOffsetPixels>,
    active: RwSignal<bool>,
    options: AnalogDriveOptions,
    on_drive: Callback<CardinalDirection>,
    component_alive: Rc<Cell<bool>>,
    drive_generation: Rc<Cell<DriveGeneration>>,
) {
    let generation = drive_generation.get().next();
    drive_generation.set(generation);
    let tick_remainder = Rc::new(Cell::new(0.0_f64));
    let callback_holder: AnimationFrameCallbackHolder = Rc::new(RefCell::new(None));
    let retained_callback = Rc::clone(&callback_holder);
    *callback_holder.borrow_mut() = Some(Closure::wrap(Box::new(move || {
        if !component_alive.get() || drive_generation.get() != generation {
            retained_callback.borrow_mut().take();
            return;
        }
        if !active.get_untracked() {
            retained_callback.borrow_mut().take();
            return;
        }

        let offset_pixels = offset_pixels.get_untracked();
        let speed = analog_speed(
            offset_pixels,
            options.track_half_pixels,
            options.dead_zone_pixels,
        );
        let mut remainder = tick_remainder.get();
        let tick_due = advance_tick_remainder(
            speed,
            options.ticks_per_second_maximum,
            ANIMATION_FRAME_DURATION_MS,
            &mut remainder,
        );
        tick_remainder.set(remainder);
        if tick_due
            && let Some(direction) =
                analog_direction(options.axes, offset_pixels, options.dead_zone_pixels)
        {
            on_drive.run(direction);
        }
        if let Some(callback) = retained_callback.borrow().as_ref() {
            schedule_animation_frame(callback);
        }
    }) as Box<dyn FnMut()>));
    if let Some(callback) = callback_holder.borrow().as_ref() {
        schedule_animation_frame(callback);
    }
}

fn constrain_offset(
    axes: JoystickAxes,
    offset_pixels: AnalogOffsetPixels,
    track_half_pixels: f64,
) -> AnalogOffsetPixels {
    let track_half_pixels = track_half_pixels.max(0.0);
    let mut constrained = AnalogOffsetPixels {
        horizontal: if axes.includes_horizontal() {
            offset_pixels
                .horizontal
                .clamp(-track_half_pixels, track_half_pixels)
        } else {
            0.0
        },
        vertical: if axes.includes_vertical() {
            offset_pixels
                .vertical
                .clamp(-track_half_pixels, track_half_pixels)
        } else {
            0.0
        },
    };
    if axes == JoystickAxes::HorizontalAndVertical {
        let magnitude = constrained.magnitude();
        if magnitude > track_half_pixels && magnitude > 0.0 {
            let scale = track_half_pixels / magnitude;
            constrained.horizontal *= scale;
            constrained.vertical *= scale;
        }
    }
    constrained
}

fn analog_speed(
    offset_pixels: AnalogOffsetPixels,
    track_half_pixels: f64,
    dead_zone_pixels: f64,
) -> f64 {
    if track_half_pixels <= 0.0 {
        return 0.0;
    }
    let offset_magnitude_pixels = offset_pixels.magnitude();
    if offset_magnitude_pixels <= dead_zone_pixels {
        return 0.0;
    }
    let usable_track_pixels = (track_half_pixels - dead_zone_pixels).max(f64::EPSILON);
    ((offset_magnitude_pixels - dead_zone_pixels) / usable_track_pixels).clamp(0.0, 1.0)
}

fn analog_direction(
    axes: JoystickAxes,
    offset_pixels: AnalogOffsetPixels,
    dead_zone_pixels: f64,
) -> Option<CardinalDirection> {
    if offset_pixels.magnitude() <= dead_zone_pixels {
        return None;
    }
    let horizontal_magnitude = offset_pixels.horizontal.abs();
    let vertical_magnitude = offset_pixels.vertical.abs();
    if axes == JoystickAxes::Vertical || vertical_magnitude >= horizontal_magnitude {
        return Some(if offset_pixels.vertical.is_sign_negative() {
            CardinalDirection::Up
        } else {
            CardinalDirection::Down
        });
    }

    Some(if offset_pixels.horizontal.is_sign_negative() {
        CardinalDirection::Left
    } else {
        CardinalDirection::Right
    })
}

fn advance_tick_remainder(
    speed: f64,
    ticks_per_second_maximum: f64,
    frame_duration_milliseconds: f64,
    tick_remainder: &mut f64,
) -> bool {
    let tick_increment =
        (speed * ticks_per_second_maximum * (frame_duration_milliseconds / 1000.0)).clamp(0.0, 1.0);
    *tick_remainder += tick_increment;
    if *tick_remainder < 1.0 {
        return false;
    }
    *tick_remainder -= 1.0;
    true
}

fn keyboard_drive_direction(axes: JoystickAxes, key: &str) -> Option<CardinalDirection> {
    CardinalDirection::from_arrow_key(key).filter(|direction| match direction {
        CardinalDirection::Left | CardinalDirection::Right => axes.includes_horizontal(),
        CardinalDirection::Up | CardinalDirection::Down => axes.includes_vertical(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_constrain_pointer_offsets() {
        let horizontal = constrain_offset(
            JoystickAxes::Horizontal,
            AnalogOffsetPixels {
                horizontal: -34.0,
                vertical: 80.0,
            },
            100.0,
        );
        assert_eq!(
            horizontal,
            AnalogOffsetPixels {
                horizontal: -34.0,
                vertical: 0.0
            }
        );
        assert_eq!(
            analog_direction(JoystickAxes::Horizontal, horizontal, 8.0),
            Some(CardinalDirection::Left)
        );
        assert_eq!(
            constrain_offset(
                JoystickAxes::Vertical,
                AnalogOffsetPixels {
                    horizontal: 12.0,
                    vertical: 34.0,
                },
                100.0,
            ),
            AnalogOffsetPixels {
                horizontal: 0.0,
                vertical: 34.0,
            }
        );
        let radial = constrain_offset(
            JoystickAxes::HorizontalAndVertical,
            AnalogOffsetPixels {
                horizontal: 40.0,
                vertical: 40.0,
            },
            42.0,
        );
        assert_close(radial.magnitude(), 42.0);
    }

    #[test]
    fn analog_speed_applies_dead_zone_and_track_bounds() {
        assert_close(
            analog_speed(
                AnalogOffsetPixels {
                    horizontal: 3.0,
                    vertical: 0.0,
                },
                100.0,
                8.0,
            ),
            0.0,
        );
        assert_close(
            analog_speed(
                AnalogOffsetPixels {
                    horizontal: 100.0,
                    vertical: 0.0,
                },
                100.0,
                8.0,
            ),
            1.0,
        );
        assert_close(
            analog_speed(
                AnalogOffsetPixels {
                    horizontal: 54.0,
                    vertical: 0.0,
                },
                100.0,
                8.0,
            ),
            0.5,
        );
        assert_close(
            analog_speed(
                AnalogOffsetPixels {
                    horizontal: 5.0,
                    vertical: 0.0,
                },
                0.0,
                8.0,
            ),
            0.0,
        );
    }

    #[test]
    fn tick_remainder_accumulates_fractional_ticks() {
        let mut tick_remainder = 0.0;
        assert!(!advance_tick_remainder(
            0.5,
            10.0,
            100.0,
            &mut tick_remainder
        ));
        assert!(advance_tick_remainder(
            0.5,
            10.0,
            100.0,
            &mut tick_remainder
        ));
        assert!(!advance_tick_remainder(
            0.0,
            10.0,
            100.0,
            &mut tick_remainder
        ));
    }

    #[test]
    fn keyboard_input_follows_the_configured_axes() {
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::Horizontal, "ArrowUp"),
            None
        );
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::Horizontal, "ArrowRight"),
            Some(CardinalDirection::Right)
        );
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::Vertical, "ArrowLeft"),
            None
        );
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::Vertical, "ArrowDown"),
            Some(CardinalDirection::Down)
        );
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::HorizontalAndVertical, "ArrowUp"),
            Some(CardinalDirection::Up)
        );
        assert_eq!(
            keyboard_drive_direction(JoystickAxes::HorizontalAndVertical, "ArrowRight"),
            Some(CardinalDirection::Right)
        );
    }

    #[test]
    fn two_axis_offsets_select_one_dominant_cardinal_direction() {
        let cases = [
            ((-40.0, -30.0), CardinalDirection::Left),
            ((-30.0, -40.0), CardinalDirection::Up),
            ((30.0, -40.0), CardinalDirection::Up),
            ((40.0, -30.0), CardinalDirection::Right),
            ((40.0, 30.0), CardinalDirection::Right),
            ((30.0, 40.0), CardinalDirection::Down),
            ((-30.0, 40.0), CardinalDirection::Down),
            ((-40.0, 30.0), CardinalDirection::Left),
            ((-40.0, -40.0), CardinalDirection::Up),
        ];

        for ((horizontal_pixels, vertical_pixels), expected) in cases {
            assert_eq!(
                analog_direction(
                    JoystickAxes::HorizontalAndVertical,
                    AnalogOffsetPixels {
                        horizontal: horizontal_pixels,
                        vertical: vertical_pixels,
                    },
                    8.0,
                ),
                Some(expected)
            );
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }
}
