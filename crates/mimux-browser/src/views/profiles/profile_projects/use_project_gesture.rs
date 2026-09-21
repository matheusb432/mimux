use leptos::{ev, html, prelude::*};
use leptos_use::{UseEventListenerOptions, use_event_listener, use_event_listener_with_options};
use mimux_models::ProjectId;

use super::{
    ProfileProjectsEditorState,
    project_gesture::{Motion, ProjectGesture, Release, ReorderPreview},
};
use crate::shared::{haptic_feedback::use_haptic_feedback, ui::disclosure::Disclosure};

#[derive(Clone, Copy)]
pub(super) struct ProjectReorder {
    pub order: Signal<Vec<ProjectId>>,
    pub preview: RwSignal<Option<ReorderPreview>>,
}

#[derive(Clone, Copy)]
pub(super) struct ProjectGestureControl {
    pub active: RwSignal<Option<ProjectGesture>>,
    pub displayed: Signal<Option<ProjectGesture>>,
    pub surface: NodeRef<html::Div>,
    revealed: RwSignal<f64>,
    dragging: Memo<bool>,
    armed: Memo<bool>,
    pub start: Callback<web_sys::PointerEvent>,
    pub cancel: Callback<()>,
    pub commit: Callback<()>,
}

impl ProjectGestureControl {
    pub fn offset(self) -> f64 {
        self.displayed
            .get()
            .map_or_else(|| self.revealed.get(), |gesture| gesture.offset)
    }

    pub fn armed(self) -> bool {
        self.armed.get()
    }

    pub fn dragging(self) -> bool {
        self.dragging.get()
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one hook owns pointer capture, gesture completion, and their cleanup"
)]
pub(super) fn use_project_gesture(
    row: NodeRef<html::Div>,
    state: ProfileProjectsEditorState,
    project_id: ProjectId,
    selected: bool,
    pending: Signal<bool>,
    disclosure: Disclosure,
    reorder: ProjectReorder,
) -> ProjectGestureControl {
    let ProjectReorder { order, preview } = reorder;
    let active = RwSignal::new(None::<ProjectGesture>);
    let finishing = RwSignal::new(None::<ProjectGesture>);
    let displayed = Signal::derive(move || active.get().or_else(|| finishing.get()));
    let surface = NodeRef::<html::Div>::new();
    let settled = StoredValue::new(false);
    let revealed = RwSignal::new(0.0);
    let dragging = Memo::new(move |_| {
        active.with(|gesture| gesture.is_some_and(|gesture| gesture.motion == Motion::Reorder))
    });
    let armed =
        Memo::new(move |_| displayed.with(|gesture| gesture.is_some_and(ProjectGesture::armed)));
    let listening = Memo::new(move |_| active.with(Option::is_some));
    let pointer_target = Signal::derive(move || listening.get().then(window));
    let haptics = use_haptic_feedback();
    let project_id = StoredValue::new(project_id);
    let commit = Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        if selected {
            let _ = state.remove(&project_id.get_value());
        } else {
            let _ = state.add(project_id.get_value());
        }
    });
    let drag_order = StoredValue::new(Vec::<ProjectId>::new());
    let cancel = Callback::new(move |()| {
        if let (Some(element), Some(gesture)) = (row.get_untracked(), active.get_untracked()) {
            let _ = element.release_pointer_capture(gesture.pointer_id);
        }
        active.set(None);
        finishing.set(None);
        preview.set(None);
        revealed.set(0.0);
    });
    Effect::new(move |_| {
        state.reset_revision();
        pending.get();
        cancel.run(());
        disclosure.close();
    });
    let start = Callback::new(move |event: web_sys::PointerEvent| {
        if event.button() != 0
            || !event.is_primary()
            || pending.get_untracked()
            || active.get_untracked().is_some()
            || finishing.get_untracked().is_some()
        {
            return;
        }
        let Some(element) = row.get_untracked() else {
            return;
        };
        let bounds = element.get_bounding_client_rect();
        let mut gesture = ProjectGesture::new(
            event.pointer_id(),
            (f64::from(event.client_x()), f64::from(event.client_y())),
            (bounds.width(), row_stride(&element)),
            revealed.get_untracked(),
        );
        let on_handle = event
            .target()
            .and_then(|target| {
                use wasm_bindgen::JsCast;
                target.dyn_into::<web_sys::Element>().ok()
            })
            .is_some_and(|target| {
                target
                    .closest(".profile-project-drag-handle")
                    .ok()
                    .flatten()
                    .is_some()
            });
        if selected && on_handle {
            gesture.motion = Motion::Reorder;
            gesture.offset = 0.0;
            revealed.set(0.0);
            drag_order.set_value(order.get_untracked());
            disclosure.close();
            let _ = element.set_pointer_capture(event.pointer_id());
            event.prevent_default();
            haptics.tap();
        }
        active.set(Some(gesture));
    });
    let _ = use_event_listener(pointer_target, ev::pointermove, move |event| {
        let Some(mut gesture) = active
            .get_untracked()
            .filter(|gesture| gesture.pointer_id == event.pointer_id())
        else {
            return;
        };
        let pulse = gesture.move_to(f64::from(event.client_x()), f64::from(event.client_y()));
        if pulse {
            settled.set_value(false);
        }
        if gesture.motion != Motion::Press {
            disclosure.close();
        }
        if matches!(gesture.motion, Motion::Swipe | Motion::Reorder) {
            // Defer capture until a gesture wins so a stationary menu tap still clicks.
            // Capture the stable row, not its translating content or drag handle.
            if let Some(element) = row.get_untracked() {
                let _ = element.set_pointer_capture(event.pointer_id());
            }
            event.prevent_default();
        }
        if pulse && (selected || state.can_add()) {
            haptics.tap();
        }
        if gesture.motion == Motion::Reorder {
            let next = drag_order.with_value(|ids| {
                let source = ids.iter().position(|id| id == &project_id.get_value())?;
                let destination = gesture.destination(source, ids.len());
                state
                    .project_position(&ids[source])
                    .zip(state.project_position(&ids[destination]))
                    .map(|(source, destination)| ReorderPreview {
                        source,
                        destination,
                        row_height: gesture.row_height,
                    })
            });
            if preview.get_untracked() != next {
                preview.set(next);
            }
        }
        active.set(Some(gesture));
    });
    let _ = use_event_listener(pointer_target, ev::pointerup, move |event| {
        let Some(gesture) = active
            .get_untracked()
            .filter(|gesture| gesture.pointer_id == event.pointer_id())
        else {
            return;
        };
        let destination = preview.get_untracked().map(|preview| preview.destination);
        preview.set(None);
        active.set(None);
        if let Some(element) = row.get_untracked() {
            let _ = element.release_pointer_capture(event.pointer_id());
        }
        if pending.get_untracked() {
            revealed.set(0.0);
            return;
        }
        match gesture.release() {
            Release::Commit => {
                revealed.set(0.0);
                if settled.get_value() || prefers_reduced_motion() {
                    commit.run(());
                } else {
                    // Preserve the armed presentation until its transition finishes, even when
                    // the pointer is released immediately after crossing the threshold.
                    finishing.set(Some(gesture));
                }
            }
            Release::Reveal(offset) => revealed.set(offset),
            Release::Reorder => {
                if let Some(destination) = destination {
                    let _ = state.move_to(&project_id.get_value(), destination);
                }
            }
        }
    });
    let _ = use_event_listener(surface, ev::transitionend, move |event| {
        if event.target() != event.current_target() || event.property_name() != "transform" {
            return;
        }
        if armed.get_untracked() {
            settled.set_value(true);
            if finishing.get_untracked().is_some() {
                finishing.set(None);
                commit.run(());
            }
        }
    });
    // Reducing motion during an in-flight completion cancels the CSS transition.
    let _ = use_event_listener(surface, ev::transitioncancel, move |_| {
        if finishing.get_untracked().is_some() && prefers_reduced_motion() {
            finishing.set(None);
            commit.run(());
        }
    });
    let _ = use_event_listener(pointer_target, ev::pointercancel, move |event| {
        if active
            .get_untracked()
            .is_some_and(|gesture| gesture.pointer_id == event.pointer_id())
        {
            cancel.run(());
        }
    });
    let _ = use_event_listener(window(), ev::blur, move |_| cancel.run(()));
    let _ = use_event_listener(window(), ev::keydown, move |event| {
        if event.key() == "Escape" && displayed.get_untracked().is_some() {
            cancel.run(());
        }
    });
    let _ = use_event_listener(row, ev::lostpointercapture, move |event| {
        if event.target() == event.current_target()
            && active
                .get_untracked()
                .is_some_and(|gesture| gesture.pointer_id == event.pointer_id())
            && row
                .get_untracked()
                .is_some_and(|row| !row.has_pointer_capture(event.pointer_id()))
        {
            cancel.run(());
        }
    });
    // Keep normal vertical scrolling until a grip drag or horizontal swipe owns the touch.
    // touch-action cannot be changed for an already active pointer sequence.
    let _ = use_event_listener_with_options(
        row,
        ev::touchmove,
        move |event| {
            if active
                .get_untracked()
                .is_some_and(|gesture| matches!(gesture.motion, Motion::Swipe | Motion::Reorder))
            {
                event.prevent_default();
            }
        },
        UseEventListenerOptions::default().passive(false),
    );
    ProjectGestureControl {
        active,
        displayed,
        surface,
        revealed,
        dragging,
        armed,
        start,
        cancel,
        commit,
    }
}

fn row_stride(element: &web_sys::Element) -> f64 {
    let Some(item) = element.parent_element() else {
        return element.get_bounding_client_rect().height();
    };
    let bounds = item.get_bounding_client_rect();
    if let Some(next) = item.next_element_sibling() {
        next.get_bounding_client_rect().top() - bounds.top()
    } else if let Some(previous) = item.previous_element_sibling() {
        bounds.top() - previous.get_bounding_client_rect().top()
    } else {
        bounds.height()
    }
}

fn prefers_reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}
