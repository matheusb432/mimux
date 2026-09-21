use leptos::{html, prelude::*};
use leptos_use::use_event_listener;
use mimux_models::SessionName;

use super::{
    terminal_model::terminal_tabs::TerminalTabDirection,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
};
use crate::shared::ui::tab_rail::scrub::TabRailScrub;

struct Drag {
    generation: SessionGeneration,
    from: SessionName,
    previous: Option<SessionName>,
    next: Option<SessionName>,
    width: f64,
    displacement: i32,
}

impl Drag {
    fn target(&self) -> Option<&SessionName> {
        if self.displacement < 0 {
            self.next.as_ref()
        } else {
            self.previous.as_ref()
        }
    }

    fn progress(&self) -> f64 {
        (f64::from(self.displacement).abs() / (self.width * 0.6)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy)]
pub(super) struct TerminalRailGesture {
    viewport: NodeRef<html::Div>,
    rail: TabRailScrub,
    drag: StoredValue<Option<Drag>>,
    terminals: TerminalSessionsContext,
    navigate: Callback<SessionName>,
}

impl TerminalRailGesture {
    pub(super) fn provide(viewport: NodeRef<html::Div>, navigate: Callback<SessionName>) {
        let rail = TabRailScrub::new();
        provide_context(rail);
        let gesture = Self {
            viewport,
            rail,
            drag: StoredValue::new(None),
            terminals: expect_context(),
            navigate,
        };
        provide_context(gesture);
        Effect::new(move |_| {
            let active = gesture.terminals.active_terminal.get();
            let changed = gesture.drag.with_value(|drag| {
                drag.as_ref()
                    .is_some_and(|drag| Some(&drag.from) != active.as_ref())
            });
            if changed {
                gesture.reset();
            }
        });
        let _ = use_event_listener(window(), leptos::ev::resize, move |_| gesture.reset());
        let _ = use_event_listener(window(), leptos::ev::blur, move |_| gesture.reset());
        let _ = use_event_listener(document(), leptos::ev::visibilitychange, move |_| {
            if document().hidden() {
                gesture.reset();
            }
        });
        if let Some(viewport) = window().visual_viewport() {
            let _ = use_event_listener(viewport, leptos::ev::resize, move |_| gesture.reset());
        }
        on_cleanup(move || gesture.reset());
    }

    pub(super) fn begin(
        self,
        generation: SessionGeneration,
        displacement: i32,
        resolve: Callback<TerminalTabDirection, Option<SessionName>>,
    ) {
        let Some(from) = self.terminals.active_terminal.get_untracked() else {
            return;
        };
        let valid = self.terminals.sessions.with_untracked(|sessions| {
            sessions
                .find(&from)
                .is_some_and(|session| session.generation == generation)
        });
        if !valid {
            return;
        }
        let Some(viewport) = self.viewport.get_untracked() else {
            return;
        };
        let width = viewport.get_bounding_client_rect().width();
        if width <= 0.0 {
            return;
        }
        self.rail.begin();
        self.drag.set_value(Some(Drag {
            generation,
            from,
            width,
            displacement,
            previous: resolve.run(TerminalTabDirection::Previous),
            next: resolve.run(TerminalTabDirection::Next),
        }));
        self.track(generation, displacement);
    }

    pub(super) fn track(self, generation: SessionGeneration, displacement: i32) {
        self.drag.update_value(|drag| {
            let Some(drag) = drag.as_mut().filter(|drag| drag.generation == generation) else {
                return;
            };
            drag.displacement = displacement;
            self.rail.preview(
                drag.target().unwrap_or(&drag.from).as_ref(),
                drag.progress(),
            );
        });
    }

    pub(super) fn release(self, generation: SessionGeneration, displacement: i32) {
        self.track(generation, displacement);
        let drag = self.drag.try_update_value(Option::take).flatten();
        if let Some(drag) = drag.filter(|drag| drag.generation == generation)
            && self
                .terminals
                .active_terminal
                .with_untracked(|active| active.as_ref() == Some(&drag.from))
            && self.terminals.sessions.with_untracked(|sessions| {
                sessions
                    .find(&drag.from)
                    .is_some_and(|session| session.generation == generation)
            })
            && drag.progress() >= 0.5
            && let Some(target) = drag.target()
        {
            self.navigate.run(target.clone());
        }
        self.rail.finish();
    }

    pub(super) fn cancel(self, generation: SessionGeneration) {
        if self.drag.with_value(|drag| {
            drag.as_ref()
                .is_some_and(|drag| drag.generation == generation)
        }) {
            self.reset();
        }
    }

    pub(super) fn reset(self) {
        if self.drag.try_update_value(Option::take).flatten().is_some() {
            self.rail.finish();
        }
    }

    pub(super) fn navigate(self, name: SessionName) {
        self.reset();
        self.navigate.run(name);
    }
}
