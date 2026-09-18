use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gloo_timers::callback::Timeout;
use leptos::{
    html,
    leptos_dom::helpers::{AnimationFrameRequestHandle, request_animation_frame_with_handle},
    prelude::*,
};
use leptos_use::use_event_listener;
use mimux_models::SessionName;
use send_wrapper::SendWrapper;

use super::{
    terminal_model::{
        terminal_swipe_motion::TerminalSwipeMotion, terminal_tabs::TerminalTabDirection,
        terminal_touch_gesture::TerminalTouchNavigation,
    },
    terminal_state::{SessionGeneration, TerminalSessions, TerminalSessionsContext},
};

#[derive(Clone)]
struct SwipePanel {
    name: SessionName,
    generation: SessionGeneration,
    node: NodeRef<html::Div>,
}

#[derive(Clone, PartialEq, Eq)]
struct SwipePair {
    from: SessionName,
    to: SessionName,
    selected: SessionName,
    from_generation: SessionGeneration,
    to_generation: SessionGeneration,
}

impl SwipePair {
    fn is_current(&self, sessions: &TerminalSessions, selected: Option<&SessionName>) -> bool {
        selected == Some(&self.selected)
            && sessions
                .find(&self.from)
                .is_some_and(|session| session.generation == self.from_generation)
            && sessions
                .find(&self.to)
                .is_some_and(|session| session.generation == self.to_generation)
    }
}

struct Swipe {
    from: SwipePanel,
    previous: Option<SwipePanel>,
    next: Option<SwipePanel>,
    motion: TerminalSwipeMotion,
    reduced_motion: bool,
    phase: SwipePhase,
}

enum SwipePhase {
    Dragging,
    Settling {
        selected: SessionName,
        offset_px: f64,
        duration_ms: f64,
    },
}

impl Swipe {
    fn neighbor(&self) -> Option<&SwipePanel> {
        match self.motion.direction() {
            TerminalTabDirection::Next => self.next.as_ref(),
            TerminalTabDirection::Previous => self.previous.as_ref(),
        }
    }

    fn pair(&self) -> Option<SwipePair> {
        if self.reduced_motion {
            return None;
        }
        let neighbor = self.neighbor()?;
        Some(SwipePair {
            from: self.from.name.clone(),
            to: neighbor.name.clone(),
            selected: match &self.phase {
                SwipePhase::Dragging => self.from.name.clone(),
                SwipePhase::Settling { selected, .. } => selected.clone(),
            },
            from_generation: self.from.generation,
            to_generation: neighbor.generation,
        })
    }
}

struct SwipeController {
    viewport: NodeRef<html::Div>,
    panels: RefCell<HashMap<SessionName, SwipePanel>>,
    swipe: RefCell<Option<Swipe>>,
    pair: RwSignal<Option<SwipePair>>,
    frame: Cell<Option<AnimationFrameRequestHandle>>,
    fallback: RefCell<Option<Timeout>>,
    terminals: TerminalSessionsContext,
    navigate: Callback<SessionName, bool>,
}

#[derive(Clone, Copy)]
pub(super) struct TerminalSwipeTransition {
    controller: StoredValue<Rc<SwipeController>, LocalStorage>,
}

impl TerminalSwipeTransition {
    pub(super) fn provide(viewport: NodeRef<html::Div>, navigate: Callback<SessionName, bool>) {
        let terminals = expect_context::<TerminalSessionsContext>();
        let pair = RwSignal::new(None::<SwipePair>);
        let controller = Rc::new(SwipeController {
            viewport,
            panels: RefCell::new(HashMap::new()),
            swipe: RefCell::new(None),
            pair,
            frame: Cell::new(None),
            fallback: RefCell::new(None),
            terminals,
            navigate,
        });
        let context = Self {
            controller: StoredValue::new_local(Rc::clone(&controller)),
        };
        provide_context(context);
        let reconcile = Rc::clone(&controller);
        Effect::new(move |_| {
            let active = terminals.active_terminal.get();
            let Some(pair) = pair.get() else {
                return;
            };
            let valid = terminals
                .sessions
                .with(|sessions| pair.is_current(sessions, active.as_ref()));
            if !valid {
                reconcile.reset();
            }
        });
        let resize = Rc::clone(&controller);
        let _ = use_event_listener(window(), leptos::ev::resize, move |_| resize.reset());
        if let Some(viewport) = window().visual_viewport() {
            let resize = Rc::clone(&controller);
            let _ = use_event_listener(viewport, leptos::ev::resize, move |_| resize.reset());
        }
        let visibility = Rc::clone(&controller);
        let _ = use_event_listener(document(), leptos::ev::visibilitychange, move |_| {
            if document().hidden() {
                visibility.reset();
            }
        });
        let cleanup = SendWrapper::new(controller);
        on_cleanup(move || cleanup.reset());
    }

    pub(super) fn register(
        self,
        name: SessionName,
        generation: SessionGeneration,
        node: NodeRef<html::Div>,
    ) {
        self.controller.with_value(|controller| {
            controller.panels.borrow_mut().insert(
                name.clone(),
                SwipePanel {
                    name: name.clone(),
                    generation,
                    node,
                },
            );
        });
        on_cleanup(move || {
            self.controller
                .try_with_value(|controller| controller.unregister(&name, generation));
        });
    }

    pub(super) fn panel(self, name: SessionName, active: Memo<bool>) -> Memo<TerminalSwipePanel> {
        let pair = self.controller.with_value(|controller| controller.pair);
        Memo::new(move |_| {
            if pair.with(|pair| {
                pair.as_ref()
                    .is_some_and(|pair| pair.from == name || pair.to == name)
            }) {
                TerminalSwipePanel::Moving
            } else if active.get() {
                TerminalSwipePanel::Rest
            } else {
                TerminalSwipePanel::Hidden
            }
        })
    }

    pub(super) fn begin(
        self,
        generation: SessionGeneration,
        displacement_px: i32,
        time_ms: f64,
        resolve: Callback<TerminalTouchNavigation, Option<SessionName>>,
    ) {
        self.controller.with_value(|controller| {
            controller.begin(generation, displacement_px, time_ms, resolve);
        });
    }

    pub(super) fn track(self, generation: SessionGeneration, displacement_px: i32, time_ms: f64) {
        self.controller.with_value(|controller| {
            if let Some(swipe) = controller.swipe.borrow_mut().as_mut()
                && swipe.from.generation == generation
                && matches!(swipe.phase, SwipePhase::Dragging)
            {
                swipe.motion.track(displacement_px, time_ms);
            } else {
                return;
            }
            controller.request_frame();
        });
    }

    pub(super) fn release(self, generation: SessionGeneration, displacement_px: i32, time_ms: f64) {
        self.track(generation, displacement_px, time_ms);
        self.controller
            .with_value(|controller| controller.settle(generation, time_ms, false));
    }

    pub(super) fn cancel(self, generation: SessionGeneration) {
        self.controller
            .with_value(|controller| controller.settle(generation, now_ms(), true));
    }

    pub(super) fn reset(self) {
        self.controller.with_value(|controller| controller.reset());
    }

    pub(super) fn navigate(self, name: SessionName) {
        self.controller.with_value(|controller| {
            controller.reset();
            controller.navigate.run(name);
        });
    }

    pub(super) fn finish(self) {
        self.controller.with_value(|controller| controller.finish());
    }
}

impl SwipeController {
    fn unregister(&self, name: &SessionName, generation: SessionGeneration) {
        let mut panels = self.panels.borrow_mut();
        if panels
            .get(name)
            .is_some_and(|panel| panel.generation == generation)
        {
            panels.remove(name);
            drop(panels);
            self.reset();
        }
    }

    fn finish(&self) {
        let finished = {
            let state = self.swipe.borrow();
            let Some(swipe) = state.as_ref() else {
                return;
            };
            let SwipePhase::Settling { offset_px, .. } = swipe.phase else {
                return;
            };
            let Some(node) = swipe.from.node.get_untracked() else {
                return;
            };
            let Some(viewport) = self.viewport.get_untracked() else {
                return;
            };
            (node.get_bounding_client_rect().left()
                - viewport.get_bounding_client_rect().left()
                - offset_px)
                .abs()
                < 1.0
        };
        if finished {
            self.reset();
        }
    }

    fn show_pair(&self, pair: Option<SwipePair>) -> bool {
        if self.pair.with_untracked(|current| *current == pair) {
            return false;
        }
        for name in self
            .pair
            .get_untracked()
            .into_iter()
            .flat_map(|previous| [previous.from, previous.to])
        {
            if pair
                .as_ref()
                .is_none_or(|pair| pair.from != name && pair.to != name)
                && let Some(panel) = self.panels.borrow().get(&name)
            {
                clear_panel(panel);
            }
        }
        self.pair.set(pair);
        true
    }

    fn begin(
        self: &Rc<Self>,
        generation: SessionGeneration,
        displacement_px: i32,
        time_ms: f64,
        resolve: Callback<TerminalTouchNavigation, Option<SessionName>>,
    ) {
        if !self.terminals.is_generation_active_untracked(generation) {
            return;
        }
        let Some(name) = self.terminals.active_terminal.get_untracked() else {
            return;
        };
        let Some(viewport) = self.viewport.get_untracked() else {
            return;
        };
        let Some(from) = self.panels.borrow().get(&name).cloned() else {
            return;
        };
        let Some(node) = from.node.get_untracked() else {
            return;
        };
        let bounds = viewport.get_bounding_client_rect();
        let origin_px = node.get_bounding_client_rect().left() - bounds.left();
        let Some(motion) =
            TerminalSwipeMotion::new(bounds.width(), origin_px, displacement_px, time_ms)
        else {
            return;
        };
        let neighbor = |direction| {
            resolve
                .run(TerminalTouchNavigation::Project(direction))
                .and_then(|name| self.panels.borrow().get(&name).cloned())
        };
        let previous = neighbor(TerminalTabDirection::Previous);
        let next = neighbor(TerminalTabDirection::Next);
        self.reset();
        let swipe = Swipe {
            from,
            previous,
            next,
            motion,
            reduced_motion: window()
                .match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
                .is_some_and(|query| query.matches()),
            phase: SwipePhase::Dragging,
        };
        if swipe.neighbor().is_none() {
            return;
        }
        self.swipe.replace(Some(swipe));
        self.paint(false);
    }

    fn request_frame(self: &Rc<Self>) {
        if self.frame.get().is_some() {
            return;
        }
        let controller = Rc::clone(self);
        self.frame.set(
            request_animation_frame_with_handle(move || {
                controller.frame.set(None);
                controller.paint(false);
            })
            .ok(),
        );
    }

    fn paint(&self, settling: bool) {
        let swipe = self.swipe.borrow();
        let Some(swipe) = swipe.as_ref() else {
            return;
        };
        let changed = self.show_pair(swipe.pair());
        if swipe.reduced_motion {
            return;
        }
        let Some(neighbor) = swipe.neighbor() else {
            return;
        };
        let (offset_px, duration_ms) = match swipe.phase {
            SwipePhase::Settling {
                offset_px,
                duration_ms,
                ..
            } if settling => (offset_px, duration_ms),
            _ => (swipe.motion.offset_px(), 0.0),
        };
        let neighbor_px = match swipe.motion.direction() {
            TerminalTabDirection::Next => offset_px + swipe.motion.width_px(),
            TerminalTabDirection::Previous => offset_px - swipe.motion.width_px(),
        };
        move_panel(&swipe.from, offset_px, duration_ms);
        move_panel(neighbor, neighbor_px, duration_ms);
        if changed {
            self.terminals.preview(neighbor.generation);
        }
    }

    fn settle(self: &Rc<Self>, generation: SessionGeneration, time_ms: f64, canceled: bool) {
        let commit = {
            let mut state = self.swipe.borrow_mut();
            let Some(swipe) = state.as_mut() else {
                return;
            };
            if swipe.from.generation != generation || !matches!(swipe.phase, SwipePhase::Dragging) {
                return;
            }
            if !self.terminals.is_generation_active_untracked(generation) {
                drop(state);
                self.reset();
                return;
            }
            let settlement = swipe.motion.settle(time_ms, canceled);
            let destination = settlement
                .direction
                .and_then(|_| swipe.neighbor())
                .map(|panel| panel.name.clone());
            let selected = destination
                .clone()
                .unwrap_or_else(|| swipe.from.name.clone());
            swipe.phase = SwipePhase::Settling {
                selected,
                offset_px: if destination.is_some() {
                    settlement.offset_px
                } else {
                    0.0
                },
                duration_ms: settlement.duration_ms,
            };
            (destination, swipe.reduced_motion)
        };
        self.stop_work();
        self.paint(false);
        if let Some(destination) = commit.0
            && !self.navigate.run(destination)
            && let Some(swipe) = self.swipe.borrow_mut().as_mut()
        {
            swipe.phase = SwipePhase::Settling {
                selected: swipe.from.name.clone(),
                offset_px: 0.0,
                duration_ms: 400.0,
            };
        }
        if commit.1 {
            self.reset();
            return;
        }
        // Resolve the last drag position before applying the transition's destination.
        if let Some(swipe) = self.swipe.borrow().as_ref()
            && let Some(node) = swipe.from.node.get_untracked()
        {
            node.get_bounding_client_rect();
        }
        self.paint(true);
        let controller = Rc::clone(self);
        self.fallback
            .replace(Some(Timeout::new(600, move || controller.reset())));
    }

    fn stop_work(&self) {
        if let Some(frame) = self.frame.take() {
            frame.cancel();
        }
        self.fallback.borrow_mut().take();
    }

    fn reset(&self) {
        self.stop_work();
        if let Some(swipe) = self.swipe.borrow_mut().take() {
            clear_panel(&swipe.from);
            if let Some(panel) = swipe.previous {
                clear_panel(&panel);
            }
            if let Some(panel) = swipe.next {
                clear_panel(&panel);
            }
            self.pair.try_set(None);
        }
    }
}

fn move_panel(panel: &SwipePanel, offset_px: f64, duration_ms: f64) {
    if let Some(node) = panel.node.get_untracked() {
        let _ = web_sys::HtmlElement::style(&node)
            .set_property("--terminal-swipe-duration", &format!("{duration_ms}ms"));
        let _ = web_sys::HtmlElement::style(&node)
            .set_property("transform", &format!("translateX({offset_px}px)"));
    }
}

fn clear_panel(panel: &SwipePanel) {
    if let Some(node) = panel.node.get_untracked() {
        let _ = web_sys::HtmlElement::style(&node).remove_property("--terminal-swipe-duration");
        let _ = web_sys::HtmlElement::style(&node).remove_property("transform");
    }
}

fn now_ms() -> f64 {
    window()
        .performance()
        .map_or(0.0, |performance| performance.now())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TerminalSwipePanel {
    Hidden,
    Rest,
    Moving,
}

impl TerminalSwipePanel {
    pub(super) fn attribute(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Rest => "rest",
            Self::Moving => "moving",
        }
    }
}
