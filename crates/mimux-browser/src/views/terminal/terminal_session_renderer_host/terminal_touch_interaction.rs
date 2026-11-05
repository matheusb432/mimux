use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gloo_timers::callback::Timeout;
use leptos::{html, prelude::*};
use leptos_use_event_listener::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_models::HostSession;
use send_wrapper::SendWrapper;

use super::super::{
    terminal_model::{
        terminal_selection::{
            TerminalBufferCell, TerminalGridLayout, TerminalPointerOffset,
            TerminalSelectionEndpoints,
        },
        terminal_tabs::TerminalTabDirection,
        terminal_touch_gesture::{
            TERMINAL_TOUCH_HOLD_DURATION_MS, TerminalTouchGesture, TerminalTouchGestureAction,
            TerminalTouchPoint,
        },
    },
    terminal_rail_gesture::TerminalRailGesture,
    terminal_state::{SessionGeneration, TerminalSessionsContext, TerminalWheelGesture},
    ui::{
        terminal_path_selection::TerminalPathSelection,
        terminal_selection_interaction::TerminalSelectionInteraction,
    },
};
use crate::shared::haptic_feedback::{HapticFeedback, use_haptic_feedback};

const TOUCH_POINTER_TYPE: &str = "touch";

pub(super) fn use_terminal_touch_interaction(
    terminal_host: NodeRef<html::Div>,
    generation: SessionGeneration,
    navigate: Callback<TerminalTabDirection, Option<HostSession>>,
) {
    let interaction = Rc::new(TerminalTouchInteraction::new(
        terminal_host,
        generation,
        navigate,
    ));
    register_pointer_listeners(terminal_host, &interaction);
    on_cleanup({
        let interaction = SendWrapper::new(interaction);
        move || interaction.dispose()
    });
}

fn register_pointer_listeners(
    terminal_host: NodeRef<html::Div>,
    interaction: &Rc<TerminalTouchInteraction>,
) {
    let pointer_down_interaction = Rc::clone(interaction);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::pointerdown,
        move |event| pointer_down_interaction.pointer_down(&event),
        pointer_listener_options(),
    );
    let pointer_move_interaction = Rc::clone(interaction);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::pointermove,
        move |event| pointer_move_interaction.pointer_move(&event),
        pointer_listener_options(),
    );
    let pointer_up_interaction = Rc::clone(interaction);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::pointerup,
        move |event| pointer_up_interaction.pointer_up(&event),
        pointer_listener_options(),
    );
    let pointer_cancel_interaction = Rc::clone(interaction);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::pointercancel,
        move |event| pointer_cancel_interaction.pointer_cancel(&event),
        pointer_listener_options(),
    );
    let pointer_capture_interaction = Rc::clone(interaction);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::lostpointercapture,
        move |event| pointer_capture_interaction.pointer_capture_lost(&event),
        pointer_listener_options(),
    );
}

fn pointer_listener_options() -> UseEventListenerOptions {
    UseEventListenerOptions::default()
        .capture(true)
        .passive(false)
}

struct TerminalTouchInteraction {
    gesture: RefCell<TerminalTouchGesture>,
    hold_timeout: RefCell<Option<Timeout>>,
    wheel_gesture: RefCell<Option<TerminalWheelGesture>>,
    selection_focus_offset: Cell<TerminalPointerOffset>,
    terminal_host: NodeRef<html::Div>,
    generation: SessionGeneration,
    terminal_sessions_ctx: TerminalSessionsContext,
    selection_interaction: TerminalSelectionInteraction,
    path_selection: TerminalPathSelection,
    rail_gesture: TerminalRailGesture,
    haptic_feedback: HapticFeedback,
    navigate: Callback<TerminalTabDirection, Option<HostSession>>,
}

impl TerminalTouchInteraction {
    fn new(
        terminal_host: NodeRef<html::Div>,
        generation: SessionGeneration,
        navigate: Callback<TerminalTabDirection, Option<HostSession>>,
    ) -> Self {
        Self {
            gesture: RefCell::new(TerminalTouchGesture::default()),
            hold_timeout: RefCell::new(None),
            wheel_gesture: RefCell::new(None),
            selection_focus_offset: Cell::new(TerminalPointerOffset::default()),
            terminal_host,
            generation,
            terminal_sessions_ctx: expect_context::<TerminalSessionsContext>(),
            selection_interaction: expect_context::<TerminalSelectionInteraction>(),
            path_selection: expect_context::<TerminalPathSelection>(),
            rail_gesture: expect_context::<TerminalRailGesture>(),
            haptic_feedback: use_haptic_feedback(),
            navigate,
        }
    }

    fn pointer_down(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.pointer_down_selection(event);
            return;
        }
        consume_touch_event(event);
        if event.button() != 0
            || !self
                .terminal_sessions_ctx
                .is_generation_active_untracked(self.generation)
        {
            return;
        }
        self.capture_pointer(event.pointer_id());
        let action = self.gesture.borrow_mut().pointer_down(
            touch_point(event),
            self.selection_interaction.is_selecting_untracked(),
        );
        self.apply(action);
        self.refresh_hold_timeout();
    }

    fn pointer_move(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction
                .pointer_move(event, || self.pointer_cell(touch_point(event)));
            return;
        }
        consume_touch_event(event);
        let action = self.gesture.borrow_mut().pointer_move(touch_point(event));
        self.apply(action);
        self.refresh_hold_timeout();
    }

    fn pointer_up(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction
                .pointer_up(event, || self.pointer_cell(touch_point(event)));
            return;
        }
        consume_touch_event(event);
        let action = self.gesture.borrow_mut().pointer_up(touch_point(event));
        self.apply(action);
        self.refresh_hold_timeout();
        self.release_pointer(event.pointer_id());
    }

    fn pointer_cancel(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction.pointer_cancel(event);
            return;
        }
        consume_touch_event(event);
        let action = self.gesture.borrow_mut().pointer_cancel(event.pointer_id());
        self.apply(action);
        self.refresh_hold_timeout();
        self.release_pointer(event.pointer_id());
    }

    fn pointer_capture_lost(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction.pointer_capture_lost(event);
            return;
        }
        let action = self.gesture.borrow_mut().pointer_cancel(event.pointer_id());
        self.apply(action);
        self.refresh_hold_timeout();
    }

    fn pointer_down_selection(&self, event: &web_sys::PointerEvent) {
        let Some(host) = self.terminal_host.get_untracked() else {
            return;
        };
        self.selection_interaction
            .pointer_down(&host, event, || self.pointer_cell(touch_point(event)));
    }

    fn capture_pointer(&self, pointer_id: i32) {
        if let Some(host) = self.terminal_host.get_untracked() {
            let _ = host.set_pointer_capture(pointer_id);
        }
    }

    fn release_pointer(&self, pointer_id: i32) {
        let Some(host) = self.terminal_host.get_untracked() else {
            return;
        };
        if host.has_pointer_capture(pointer_id) {
            let _ = host.release_pointer_capture(pointer_id);
        }
    }

    fn handle_hold_timeout(interaction: &std::rc::Weak<Self>, pointer_id: i32) {
        let Some(interaction) = interaction.upgrade() else {
            return;
        };
        interaction.hold_timeout.borrow_mut().take();
        interaction.hold(pointer_id);
    }

    fn refresh_hold_timeout(self: &Rc<Self>) {
        let Some(pointer_id) = self.gesture.borrow().hold_pointer_id() else {
            self.hold_timeout.borrow_mut().take();
            return;
        };
        if self.hold_timeout.borrow().is_some() {
            return;
        }
        let interaction = Rc::downgrade(self);
        self.hold_timeout.replace(Some(Timeout::new(
            TERMINAL_TOUCH_HOLD_DURATION_MS,
            move || {
                Self::handle_hold_timeout(&interaction, pointer_id);
            },
        )));
    }

    fn hold(&self, pointer_id: i32) {
        if !self
            .terminal_sessions_ctx
            .is_generation_active_untracked(self.generation)
        {
            return;
        }
        let action = self.gesture.borrow_mut().hold(pointer_id);
        self.apply(action);
    }

    fn apply(&self, action: Option<TerminalTouchGestureAction>) {
        let Some(action) = action else {
            return;
        };
        match action {
            TerminalTouchGestureAction::FocusKeyboard => {
                self.rail_gesture.reset();
                self.selection_interaction.cancel_selection();
                self.terminal_sessions_ctx.restore_keyboard_focus();
            }
            TerminalTouchGestureAction::Scroll(ticks) => self.scroll(ticks),
            TerminalTouchGestureAction::EndScroll => self.end_scroll(),
            TerminalTouchGestureAction::Navigate(navigation) => {
                self.end_scroll();
                if let Some(name) = self.navigate.run(navigation) {
                    self.rail_gesture.navigate(name);
                }
            }
            TerminalTouchGestureAction::StartSwipe(displacement_px) => {
                self.rail_gesture
                    .begin(self.generation, displacement_px, self.navigate);
            }
            TerminalTouchGestureAction::UpdateSwipe(displacement_px) => {
                self.rail_gesture.track(self.generation, displacement_px);
            }
            TerminalTouchGestureAction::FinishSwipe(displacement_px) => {
                self.rail_gesture.release(self.generation, displacement_px);
            }
            TerminalTouchGestureAction::CancelSwipe => self.rail_gesture.cancel(self.generation),
            TerminalTouchGestureAction::BeginSelection {
                pointer_id,
                anchor,
                focus,
            } => {
                self.rail_gesture.reset();
                self.begin_selection(pointer_id, anchor, focus);
            }
            TerminalTouchGestureAction::AdjustSelection {
                pointer_id,
                start,
                focus,
            } => self.adjust_selection(pointer_id, start, focus),
            TerminalTouchGestureAction::UpdateSelection { pointer_id, focus } => {
                if let Some(focus) = self.selection_focus_cell(focus) {
                    self.selection_interaction
                        .update_pointer_drag(pointer_id, focus);
                }
            }
            TerminalTouchGestureAction::FinishSelection { pointer_id, focus } => {
                match self.selection_focus_cell(focus) {
                    Some(focus) => {
                        self.selection_interaction
                            .finish_pointer_drag(pointer_id, focus);
                        self.path_selection.hold_released();
                    }
                    None => {
                        self.selection_interaction.cancel_pointer_drag(pointer_id);
                    }
                }
            }
            TerminalTouchGestureAction::CancelSelectionDrag(pointer_id) => {
                self.selection_interaction.cancel_pointer_drag(pointer_id);
            }
        }
    }

    fn scroll(&self, ticks: i32) {
        if self.wheel_gesture.borrow().is_none() {
            let wheel_gesture = self.begin_wheel_gesture();
            self.wheel_gesture.replace(wheel_gesture);
        }
        self.drive_wheel(ticks);
    }

    fn begin_wheel_gesture(&self) -> Option<TerminalWheelGesture> {
        self.terminal_sessions_ctx
            .map_active_capabilities_untracked(|capabilities| (capabilities.begin_wheel_gesture)())
    }

    fn drive_wheel(&self, ticks: i32) {
        if ticks != 0
            && let Some(wheel_gesture) = self.wheel_gesture.borrow().as_ref()
        {
            wheel_gesture(ticks);
        }
    }

    fn end_scroll(&self) {
        self.wheel_gesture.borrow_mut().take();
    }

    fn begin_selection(
        &self,
        pointer_id: i32,
        anchor: TerminalTouchPoint,
        focus: TerminalTouchPoint,
    ) {
        let Some(anchor) = self.pointer_cell(anchor) else {
            return;
        };
        if !self.selection_interaction.begin_selection() {
            return;
        }
        self.haptic_feedback.tap();
        self.drag_selection(
            pointer_id,
            TerminalSelectionEndpoints::collapsed(anchor),
            TerminalPointerOffset::default(),
            focus,
        );
        self.path_selection.resolve_held(anchor);
    }

    fn adjust_selection(
        &self,
        pointer_id: i32,
        start: TerminalTouchPoint,
        focus: TerminalTouchPoint,
    ) {
        let Some(layout) = self.grid_layout() else {
            return;
        };
        let (start_left_px, start_top_px) = (f64::from(start.x_px()), f64::from(start.y_px()));
        let adjustment = self
            .selection_interaction
            .selection_range_untracked()
            .and_then(|range| range.grab_nearest_endpoint(start_left_px, start_top_px, &layout));
        let (endpoints, focus_offset) = adjustment.map_or_else(
            || {
                (
                    TerminalSelectionEndpoints::collapsed(
                        layout.cell_at(start_left_px, start_top_px),
                    ),
                    TerminalPointerOffset::default(),
                )
            },
            |adjustment| (adjustment.endpoints, adjustment.focus_offset),
        );
        self.drag_selection(pointer_id, endpoints, focus_offset, focus);
    }

    fn drag_selection(
        &self,
        pointer_id: i32,
        endpoints: TerminalSelectionEndpoints,
        focus_offset: TerminalPointerOffset,
        focus: TerminalTouchPoint,
    ) {
        let Some(host) = self.terminal_host.get_untracked() else {
            return;
        };
        self.selection_focus_offset.set(focus_offset);
        if !self
            .selection_interaction
            .begin_pointer_drag(&host, pointer_id, endpoints)
        {
            return;
        }
        if let Some(focus) = self.selection_focus_cell(focus) {
            self.selection_interaction
                .update_pointer_drag(pointer_id, focus);
        }
    }

    fn grid_layout(&self) -> Option<TerminalGridLayout> {
        self.terminal_sessions_ctx
            .map_active_capabilities_untracked(|capabilities| (capabilities.grid_layout)())
            .flatten()
    }

    fn pointer_cell(&self, point: TerminalTouchPoint) -> Option<TerminalBufferCell> {
        let layout = self.grid_layout()?;
        Some(layout.cell_at(f64::from(point.x_px()), f64::from(point.y_px())))
    }

    fn selection_focus_cell(&self, point: TerminalTouchPoint) -> Option<TerminalBufferCell> {
        let layout = self.grid_layout()?;
        let offset = self.selection_focus_offset.get();
        Some(layout.cell_at(
            f64::from(point.x_px()) + offset.x_px,
            f64::from(point.y_px()) + offset.y_px,
        ))
    }

    fn dispose(&self) {
        self.hold_timeout.borrow_mut().take();
        let action = self.gesture.borrow_mut().cancel_all();
        self.apply(action);
        self.end_scroll();
    }
}

fn is_touch(event: &web_sys::PointerEvent) -> bool {
    event.pointer_type() == TOUCH_POINTER_TYPE
}

fn consume_touch_event(event: &web_sys::PointerEvent) {
    event.prevent_default();
    event.stop_propagation();
}

fn touch_point(event: &web_sys::PointerEvent) -> TerminalTouchPoint {
    TerminalTouchPoint::new(event.pointer_id(), event.client_x(), event.client_y())
}
