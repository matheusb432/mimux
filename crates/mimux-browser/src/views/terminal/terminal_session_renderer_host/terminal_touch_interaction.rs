use std::{cell::RefCell, rc::Rc};

use gloo_timers::callback::Timeout;
use leptos::{html, prelude::*};
use leptos_use::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_models::SessionName;
use send_wrapper::SendWrapper;

use super::super::{
    terminal_model::{
        terminal_pointer_input::{CellRect, point_to_cell},
        terminal_selection::TerminalGridCell,
        terminal_touch_gesture::{
            TERMINAL_TOUCH_HOLD_DURATION_MS, TerminalTouchGesture, TerminalTouchGestureAction,
            TerminalTouchNavigation, TerminalTouchPoint,
        },
    },
    terminal_state::{SessionGeneration, TerminalSessionsContext, TerminalWheelGesture},
    terminal_swipe_transition::TerminalSwipeTransition,
    ui::terminal_selection_interaction::TerminalSelectionInteraction,
};

const TOUCH_POINTER_TYPE: &str = "touch";

pub(super) fn use_terminal_touch_interaction(
    terminal_host: NodeRef<html::Div>,
    generation: SessionGeneration,
    navigate: Callback<TerminalTouchNavigation, Option<SessionName>>,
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
    terminal_host: NodeRef<html::Div>,
    generation: SessionGeneration,
    terminal_sessions_ctx: TerminalSessionsContext,
    selection_interaction: TerminalSelectionInteraction,
    transition: TerminalSwipeTransition,
    navigate: Callback<TerminalTouchNavigation, Option<SessionName>>,
}

impl TerminalTouchInteraction {
    fn new(
        terminal_host: NodeRef<html::Div>,
        generation: SessionGeneration,
        navigate: Callback<TerminalTouchNavigation, Option<SessionName>>,
    ) -> Self {
        Self {
            gesture: RefCell::new(TerminalTouchGesture::default()),
            hold_timeout: RefCell::new(None),
            wheel_gesture: RefCell::new(None),
            terminal_host,
            generation,
            terminal_sessions_ctx: expect_context::<TerminalSessionsContext>(),
            selection_interaction: expect_context::<TerminalSelectionInteraction>(),
            transition: expect_context::<TerminalSwipeTransition>(),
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
        self.apply(action, event.time_stamp());
        self.refresh_hold_timeout();
    }

    fn pointer_move(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction
                .pointer_move(event, || self.visible_pointer_cell(touch_point(event)));
            return;
        }
        consume_touch_event(event);
        let action = self.gesture.borrow_mut().pointer_move(touch_point(event));
        self.apply(action, event.time_stamp());
        self.refresh_hold_timeout();
    }

    fn pointer_up(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction
                .pointer_up(event, || self.visible_pointer_cell(touch_point(event)));
            return;
        }
        consume_touch_event(event);
        let action = self.gesture.borrow_mut().pointer_up(touch_point(event));
        self.apply(action, event.time_stamp());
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
        self.apply(action, event.time_stamp());
        self.refresh_hold_timeout();
        self.release_pointer(event.pointer_id());
    }

    fn pointer_capture_lost(self: &Rc<Self>, event: &web_sys::PointerEvent) {
        if !is_touch(event) {
            self.selection_interaction.pointer_capture_lost(event);
            return;
        }
        let action = self.gesture.borrow_mut().pointer_cancel(event.pointer_id());
        self.apply(action, event.time_stamp());
        self.refresh_hold_timeout();
    }

    fn pointer_down_selection(&self, event: &web_sys::PointerEvent) {
        let Some(host) = self.terminal_host.get_untracked() else {
            return;
        };
        self.selection_interaction.pointer_down(&host, event, || {
            self.visible_pointer_cell(touch_point(event))
        });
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
        self.apply(action, 0.0);
    }

    fn apply(&self, action: Option<TerminalTouchGestureAction>, time_ms: f64) {
        let Some(action) = action else {
            return;
        };
        match action {
            TerminalTouchGestureAction::FocusKeyboard => {
                self.transition.reset();
                self.selection_interaction.cancel_selection();
                self.terminal_sessions_ctx.restore_keyboard_focus();
            }
            TerminalTouchGestureAction::Scroll(ticks) => self.scroll(ticks),
            TerminalTouchGestureAction::EndScroll => self.end_scroll(),
            TerminalTouchGestureAction::Navigate(navigation) => {
                self.end_scroll();
                if let Some(name) = self.navigate.run(navigation) {
                    self.transition.navigate(name);
                }
            }
            TerminalTouchGestureAction::StartSwipe(displacement_px) => {
                self.transition
                    .begin(self.generation, displacement_px, time_ms, self.navigate);
            }
            TerminalTouchGestureAction::UpdateSwipe(displacement_px) => {
                self.transition
                    .track(self.generation, displacement_px, time_ms);
            }
            TerminalTouchGestureAction::FinishSwipe(displacement_px) => {
                self.transition
                    .release(self.generation, displacement_px, time_ms);
            }
            TerminalTouchGestureAction::CancelSwipe => self.transition.cancel(self.generation),
            TerminalTouchGestureAction::BeginSelection {
                pointer_id,
                anchor,
                focus,
            } => {
                self.transition.reset();
                self.begin_selection(pointer_id, anchor, focus);
            }
            TerminalTouchGestureAction::UpdateSelection { pointer_id, focus } => {
                self.selection_interaction
                    .update_pointer_drag(pointer_id, self.visible_pointer_cell(focus));
            }
            TerminalTouchGestureAction::FinishSelection { pointer_id, focus } => {
                self.selection_interaction
                    .finish_pointer_drag(pointer_id, self.visible_pointer_cell(focus));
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
        let Some(host) = self.terminal_host.get_untracked() else {
            return;
        };
        if !self.selection_interaction.begin_selection()
            || !self.selection_interaction.begin_pointer_drag(
                &host,
                pointer_id,
                self.visible_pointer_cell(anchor),
            )
        {
            return;
        }
        self.selection_interaction
            .update_pointer_drag(pointer_id, self.visible_pointer_cell(focus));
    }

    fn visible_pointer_cell(&self, point: TerminalTouchPoint) -> TerminalGridCell {
        let (columns, rows) = self
            .terminal_sessions_ctx
            .map_active_capabilities_untracked(|capabilities| (capabilities.dimensions)())
            .unwrap_or((1, 1));
        let (column, row) = point_to_cell(
            f64::from(point.x_px()),
            f64::from(point.y_px()),
            self.xterm_screen_rect(),
            columns,
            rows,
        );
        TerminalGridCell {
            column: u32::from(column),
            row: u32::from(row),
        }
    }

    fn xterm_screen_rect(&self) -> CellRect {
        let Some(host) = self.terminal_host.get_untracked() else {
            return zero_rect();
        };
        let Ok(Some(screen)) = host.query_selector(".xterm-screen") else {
            return zero_rect();
        };
        let rect = screen.get_bounding_client_rect();
        CellRect {
            left: rect.left(),
            top: rect.top(),
            width: rect.width(),
            height: rect.height(),
        }
    }

    fn dispose(&self) {
        self.hold_timeout.borrow_mut().take();
        let action = self.gesture.borrow_mut().cancel_all();
        self.apply(action, 0.0);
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

const fn zero_rect() -> CellRect {
    CellRect {
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
    }
}
