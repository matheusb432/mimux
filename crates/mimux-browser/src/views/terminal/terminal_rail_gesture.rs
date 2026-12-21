use leptos::{html, prelude::*};
use leptos_use_event_listener::use_event_listener;
use mimux_models::HostSession;

use super::{
    terminal_model::terminal_tabs::TerminalTabDirection,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
};
use crate::{
    shared::ui::tab_rail::scrub::TabRailScrub,
    views::settings::workspace_rail_storage::WorkspaceRailPreference,
};

struct Drag {
    generation: SessionGeneration,
    from: HostSession,
    previous: Option<HostSession>,
    next: Option<HostSession>,
    width: f64,
    displacement: i32,
    preview_enabled: bool,
}

impl Drag {
    fn target(&self) -> Option<&HostSession> {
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
    navigate: Callback<HostSession>,
}

impl TerminalRailGesture {
    pub(super) fn provide(viewport: NodeRef<html::Div>, navigate: Callback<HostSession>) {
        let preference = expect_context::<WorkspaceRailPreference>();
        let rail = TabRailScrub::with_swipe_preview(preference.swipe_preview_enabled);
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
        resolve: Callback<TerminalTabDirection, Option<HostSession>>,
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
        let preview_enabled = self.rail.swipe_preview_enabled();
        if preview_enabled {
            self.rail.begin();
        }
        self.drag.set_value(Some(Drag {
            generation,
            from,
            width,
            displacement,
            preview_enabled,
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
            if drag.preview_enabled {
                self.rail.preview(
                    &drag.target().unwrap_or(&drag.from).to_string(),
                    drag.progress(),
                );
            }
        });
    }

    pub(super) fn release(self, generation: SessionGeneration, displacement: i32) {
        self.track(generation, displacement);
        let drag = self.drag.try_update_value(Option::take).flatten();
        let preview_enabled = drag.as_ref().is_some_and(|drag| drag.preview_enabled);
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
            if !preview_enabled {
                self.rail.begin();
                self.rail.preview(&target.to_string(), 1.0);
            }
            self.rail.commit();
            self.navigate.run(target.clone());
        } else if preview_enabled {
            self.rail.finish();
        }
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
        if self
            .drag
            .try_update_value(Option::take)
            .flatten()
            .is_some_and(|drag| drag.preview_enabled)
        {
            self.rail.finish();
        }
    }

    pub(super) fn navigate(self, name: HostSession) {
        self.reset();
        self.navigate.run(name);
    }
}
