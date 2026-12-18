use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{
        AnimationFrameRequestHandle, TimeoutHandle, request_animation_frame_with_handle,
        set_timeout_with_handle,
    },
    prelude::*,
};
use mimux_ui_contracts::test_ids;

use super::{
    dialog::{DialogBackdrop, DialogControl, DialogPresentation, DialogRoot, use_dialog_control},
    icon_button::IconButton,
    lucide_icon::LucideIcon,
    reduced_motion::prefers_reduced_motion,
    select::{Select, SelectOption, SelectPresentation},
};

const BOTTOM_SHELF_DISMISSAL_DISTANCE_RATIO: f64 = 0.28;
const BOTTOM_SHELF_DISMISSAL_VELOCITY_PIXELS_PER_MILLISECOND: f64 = 0.65;
const BOTTOM_SHELF_DRAG_MOVEMENT_PIXELS_MINIMUM: f64 = 6.0;
const BOTTOM_SHELF_DRAG_PROJECTION_DURATION_MILLISECONDS: f64 = 160.0;
const BOTTOM_SHELF_DRAG_UPWARD_OVERDRAG_PIXELS_MAXIMUM: f64 = 16.0;
const BOTTOM_SHELF_DRAG_DOWNWARD_OVERDRAG_PIXELS_MAXIMUM: f64 = 24.0;
const BOTTOM_SHELF_ENTER_DURATION_MILLISECONDS: u64 = 160;
const BOTTOM_SHELF_VIEWPORT_SEAM_PIXELS: f64 = 1.0;
const BOTTOM_SHELF_INTERACTIVE_SELECTOR: &str = "button, a[href], input, select, textarea, [role=\"button\"], [contenteditable=\"true\"], [data-bottom-shelf-drag-ignore]";
const BOTTOM_SHELF_NATIVE_CONTROL_SELECTOR: &str =
    "input, select, textarea, [contenteditable=\"true\"]";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum BottomShelfState {
    #[default]
    Closed,
    Preparing,
    Opening,
    Open,
    Dragging(BottomShelfDrag),
    Closing,
}

impl BottomShelfState {
    #[inline]
    const fn name(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Preparing => "preparing",
            Self::Opening => "opening",
            Self::Open => "open",
            Self::Dragging(_) => "dragging",
            Self::Closing => "closing",
        }
    }

    #[inline]
    const fn aria_hidden(self) -> Option<&'static str> {
        if matches!(self, Self::Closed | Self::Preparing) {
            Some("true")
        } else {
            None
        }
    }

    #[inline]
    const fn shelf_class(self) -> &'static str {
        match self {
            Self::Closed | Self::Preparing | Self::Dragging(_) => {
                "ui-dialog-surface ui-bottom-shelf ui-bottom-shelf-no-transition"
            }
            Self::Closing => "ui-dialog-surface ui-bottom-shelf ui-bottom-shelf-closing",
            Self::Opening | Self::Open => {
                "ui-dialog-surface ui-bottom-shelf ui-bottom-shelf-opening"
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BottomShelfDrag {
    pointer_id: i32,
    start_client_y: f64,
    last_client_y: f64,
    last_time_milliseconds: f64,
    velocity_pixels_per_millisecond: f64,
    movement_pixels_maximum: f64,
    closed_offset_pixels: f64,
    offset_pixels: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BottomShelfDragTarget {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BottomShelfOpeningWork {
    AnimationFrame(AnimationFrameRequestHandle),
    Timeout(TimeoutHandle),
}

impl BottomShelfOpeningWork {
    fn cancel(self) {
        match self {
            Self::AnimationFrame(handle) => handle.cancel(),
            Self::Timeout(handle) => handle.clear(),
        }
    }
}

#[derive(Clone, Copy)]
struct BottomShelfController {
    open: Signal<bool>,
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    dialog: DialogControl,
    on_dismiss: Callback<()>,
}

/// Renders one persistent modal shelf controlled by reactive open and content state.
#[component]
pub fn BottomShelf(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] close_label: Signal<String>,
    on_dismiss: Callback<()>,
    #[prop(optional)] header_start: Option<BottomShelfHeaderStart>,
    #[prop(optional)] title_content: Option<BottomShelfTitle>,
    children: ChildrenFn,
) -> impl IntoView {
    let dialog_open = RwSignal::new(false);
    Effect::new(move |_| dialog_open.set(open.get()));
    view! {
        <DialogRoot open=dialog_open>
            <BottomShelfContent
                open=dialog_open.into()
                title
                close_label
                on_dismiss
                header_start=header_start.clone()
                title_content=title_content.clone()
                children=children.clone()
            />
        </DialogRoot>
    }
}

#[component]
fn BottomShelfContent(
    open: Signal<bool>,
    title: Signal<String>,
    close_label: Signal<String>,
    on_dismiss: Callback<()>,
    header_start: Option<BottomShelfHeaderStart>,
    title_content: Option<BottomShelfTitle>,
    children: ChildrenFn,
) -> impl IntoView {
    let controller = BottomShelfController::new(open, on_dismiss);
    let dismiss = Callback::new(move |()| controller.dismiss());
    controller.install_lifecycle();
    view! {
        <DialogBackdrop
            aria_label=title
            presentation=DialogPresentation::BottomShelf
            on_close=Some(Callback::new(move |()| controller.finish_dismissal()))
        >
            <section
                node_ref=controller.shelf
                aria-hidden=move || controller.state.get().aria_hidden()
                data-testid=test_ids::BOTTOM_SHELF.value()
                data-state=move || controller.state.get().name()
                class=move || controller.state.get().shelf_class()
                style:transform=move || bottom_shelf_transform(controller.state.get())
                on:pointerdown=move |event| controller.pointer_down(&event)
                on:pointermove=move |event| controller.pointer_move(&event)
                on:pointerup=move |event| controller.pointer_up(&event)
                on:pointercancel=move |event| controller.cancel_drag(&event)
                on:lostpointercapture=move |event| controller.cancel_drag(&event)
                on:keydown=move |event| controller.key_down(&event)
            >
                <BottomShelfSurface
                    title
                    close_label
                    on_close=dismiss
                    header_start=header_start.clone()
                    title_content=title_content.clone()
                    children=children.clone()
                />
            </section>
        </DialogBackdrop>
    }
}

#[derive(Clone)]
#[slot]
pub struct BottomShelfHeaderStart {
    children: ChildrenFn,
}

/// Replaces the shelf title text with caller-owned title content or a disclosure.
#[derive(Clone)]
#[slot]
pub struct BottomShelfTitle {
    children: ChildrenFn,
}

/// Renders a compact native selector in a bottom-shelf header.
#[component]
pub fn BottomShelfHeaderSelect(
    options: Signal<Vec<SelectOption>>,
    selected_value: Signal<String>,
    #[prop(into)] selected_label: Signal<String>,
    #[prop(into)] aria_label: Signal<String>,
    on_change: Callback<String>,
    #[prop(optional, into)] test_id: MaybeProp<String>,
) -> impl IntoView {
    view! {
        <div data-bottom-shelf-drag-ignore class="ui-bottom-shelf-header-select">
            <span class="ui-bottom-shelf-header-label" aria-hidden="true">
                {move || selected_label.get()}
            </span>
            <span class="ui-bottom-shelf-header-chevron" aria-hidden="true">
                <LucideIcon icon=icondata::LuChevronDown size=15 />
            </span>
            <Select
                options
                selected_value
                aria_label
                on_change
                test_id
                presentation=SelectPresentation::Overlay
            />
        </div>
    }
}

#[component]
fn BottomShelfSurface(
    title: Signal<String>,
    close_label: Signal<String>,
    on_close: Callback<()>,
    header_start: Option<BottomShelfHeaderStart>,
    title_content: Option<BottomShelfTitle>,
    children: ChildrenFn,
) -> impl IntoView {
    view! {
        <div class="ui-bottom-shelf-surface">
            <header
                data-testid=test_ids::BOTTOM_SHELF_DRAG_SURFACE.value()
                data-bottom-shelf-drag-area
                class="ui-bottom-shelf-drag-surface"
            >
                <div class="ui-bottom-shelf-header-start">
                    {header_start.map(|header_start| (header_start.children)())}
                </div>
                <h2 class="ui-bottom-shelf-title">
                    {title_content
                        .map_or_else(
                            || view! { {move || title.get()} }.into_any(),
                            |content| (content.children)().into_any(),
                        )}
                </h2>
                <div class="ui-bottom-shelf-header-close">
                    <IconButton autofocus=true aria_label_signal=close_label on_click=on_close>
                        <LucideIcon icon=icondata::LuX size=20 />
                    </IconButton>
                </div>
            </header>
            <div class="ui-bottom-shelf-body">{children()}</div>
        </div>
    }
}

impl BottomShelfController {
    fn new(open: Signal<bool>, on_dismiss: Callback<()>) -> Self {
        Self {
            open,
            state: RwSignal::new(BottomShelfState::Closed),
            shelf: NodeRef::new(),
            opening_work: StoredValue::new(None),
            dialog: use_dialog_control(),
            on_dismiss,
        }
    }

    fn install_lifecycle(self) {
        Effect::new(move |_| self.synchronize());
        on_cleanup(move || {
            self.clear_opening_work();
        });
    }

    fn synchronize(self) {
        let open_requested = self.open.get();
        match (open_requested, self.state.get_untracked()) {
            (true, BottomShelfState::Closed) => self.prepare_opening(),
            // Keep the current transform so a reversal resumes from the visible position.
            (true, BottomShelfState::Closing) => self.begin_opening(),
            (
                false,
                BottomShelfState::Preparing
                | BottomShelfState::Opening
                | BottomShelfState::Open
                | BottomShelfState::Dragging(_),
            ) => self.dismiss(),
            (
                true,
                BottomShelfState::Preparing
                | BottomShelfState::Opening
                | BottomShelfState::Open
                | BottomShelfState::Dragging(_),
            )
            | (false, BottomShelfState::Closed | BottomShelfState::Closing) => {}
        }
    }

    fn prepare_opening(self) {
        self.clear_opening_work();
        if prefers_reduced_motion() {
            self.state.set(BottomShelfState::Open);
            return;
        }
        self.state.set(BottomShelfState::Preparing);
        self.schedule_opening_frame(2);
    }

    fn schedule_opening_frame(self, frames_remaining: u8) {
        let request = request_animation_frame_with_handle(move || {
            self.opening_work.set_value(None);
            if !self.open.get_untracked()
                || self.state.get_untracked() != BottomShelfState::Preparing
            {
                return;
            }
            if frames_remaining > 1 {
                self.schedule_opening_frame(frames_remaining - 1);
            } else {
                self.begin_opening();
            }
        });

        match request {
            Ok(handle) => self
                .opening_work
                .set_value(Some(BottomShelfOpeningWork::AnimationFrame(handle))),
            Err(_)
                if self.open.get_untracked()
                    && self.state.get_untracked() == BottomShelfState::Preparing =>
            {
                self.begin_opening();
            }
            Err(_) => {}
        }
    }

    fn begin_opening(self) {
        self.clear_opening_work();
        self.state.set(BottomShelfState::Opening);

        if prefers_reduced_motion() {
            self.state.set(BottomShelfState::Open);
            return;
        }

        let duration = Duration::from_millis(BOTTOM_SHELF_ENTER_DURATION_MILLISECONDS);
        match set_timeout_with_handle(
            move || {
                self.opening_work.set_value(None);
                if self.state.get_untracked() == BottomShelfState::Opening {
                    self.state.set(BottomShelfState::Open);
                }
            },
            duration,
        ) {
            Ok(handle) => self
                .opening_work
                .set_value(Some(BottomShelfOpeningWork::Timeout(handle))),
            Err(_) => self.state.set(BottomShelfState::Open),
        }
    }

    fn dismiss(self) {
        if matches!(
            self.state.get_untracked(),
            BottomShelfState::Closed | BottomShelfState::Closing
        ) {
            return;
        }

        self.clear_opening_work();
        self.state.set(BottomShelfState::Closing);
        self.dialog.close();
    }

    fn finish_dismissal(self) {
        self.state.set(BottomShelfState::Closed);
        self.on_dismiss.run(());
    }

    fn clear_opening_work(self) {
        if let Some(Some(work)) = self.opening_work.try_get_value() {
            work.cancel();
            self.opening_work.set_value(None);
        }
    }

    fn pointer_down(self, event: &web_sys::PointerEvent) {
        if self.state.get_untracked() != BottomShelfState::Open
            || !event.is_primary()
            || event.button() != 0
            || !pointer_starts_in_drag_area(event)
        {
            return;
        }

        event.prevent_default();
        if let Some(shelf) = self.shelf.get() {
            let _ = shelf.set_pointer_capture(event.pointer_id());
        }
        let client_y = f64::from(event.client_y());
        self.state.set(BottomShelfState::Dragging(BottomShelfDrag {
            pointer_id: event.pointer_id(),
            start_client_y: client_y,
            last_client_y: client_y,
            last_time_milliseconds: event.time_stamp(),
            velocity_pixels_per_millisecond: 0.0,
            movement_pixels_maximum: 0.0,
            closed_offset_pixels: bottom_shelf_closed_offset_pixels(self.shelf),
            offset_pixels: 0.0,
        }));
    }

    fn pointer_move(self, event: &web_sys::PointerEvent) {
        let BottomShelfState::Dragging(mut drag_current) = self.state.get_untracked() else {
            return;
        };
        if event.pointer_id() != drag_current.pointer_id {
            return;
        }

        event.prevent_default();
        let client_y = f64::from(event.client_y());
        let movement_pixels = client_y - drag_current.start_client_y;
        let sample_duration_milliseconds =
            (event.time_stamp() - drag_current.last_time_milliseconds).max(1.0);
        drag_current.velocity_pixels_per_millisecond =
            (client_y - drag_current.last_client_y) / sample_duration_milliseconds;
        drag_current.last_client_y = client_y;
        drag_current.last_time_milliseconds = event.time_stamp();
        drag_current.movement_pixels_maximum = drag_current
            .movement_pixels_maximum
            .max(movement_pixels.abs());
        drag_current.offset_pixels =
            bottom_shelf_drag_offset_pixels(movement_pixels, drag_current.closed_offset_pixels);
        self.state.set(BottomShelfState::Dragging(drag_current));
    }

    fn pointer_up(self, event: &web_sys::PointerEvent) {
        let BottomShelfState::Dragging(drag_finished) = self.state.get_untracked() else {
            return;
        };
        if event.pointer_id() != drag_finished.pointer_id {
            return;
        }

        event.prevent_default();
        if let Some(shelf) = self.shelf.get() {
            let _ = shelf.release_pointer_capture(event.pointer_id());
        }
        match bottom_shelf_drag_target(
            drag_finished.closed_offset_pixels,
            drag_finished.offset_pixels,
            drag_finished.velocity_pixels_per_millisecond,
            drag_finished.movement_pixels_maximum,
        ) {
            BottomShelfDragTarget::Open => self.begin_opening(),
            BottomShelfDragTarget::Closed => self.dismiss(),
        }
    }

    fn cancel_drag(self, event: &web_sys::PointerEvent) {
        if matches!(
            self.state.get_untracked(),
            BottomShelfState::Dragging(drag) if drag.pointer_id == event.pointer_id()
        ) {
            self.begin_opening();
        }
    }

    fn key_down(self, event: &web_sys::KeyboardEvent) {
        match event.key().as_str() {
            _ if keyboard_event_starts_in_native_control(event) => {}
            "ArrowDown" | "End" => {
                event.prevent_default();
                self.dismiss();
            }
            "ArrowUp" | "Home" => {
                event.prevent_default();
                if !matches!(
                    self.state.get_untracked(),
                    BottomShelfState::Closed | BottomShelfState::Preparing
                ) {
                    self.begin_opening();
                }
            }
            _ => {}
        }
    }
}

fn keyboard_event_starts_in_native_control(event: &web_sys::KeyboardEvent) -> bool {
    use wasm_bindgen::JsCast;

    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .and_then(|target| {
            target
                .closest(BOTTOM_SHELF_NATIVE_CONTROL_SELECTOR)
                .ok()
                .flatten()
        })
        .is_some()
}

fn pointer_starts_in_drag_area(event: &web_sys::PointerEvent) -> bool {
    use wasm_bindgen::JsCast;

    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return false;
    };
    let interactive = target
        .closest(BOTTOM_SHELF_INTERACTIVE_SELECTOR)
        .ok()
        .flatten()
        .is_some();
    let drag_area = target
        .closest("[data-bottom-shelf-drag-area]")
        .ok()
        .flatten()
        .is_some();
    drag_area && !interactive
}

fn bottom_shelf_closed_offset_pixels(shelf: NodeRef<html::Section>) -> f64 {
    shelf.get().map_or(1.0, |shelf| {
        f64::from(shelf.client_height()) + BOTTOM_SHELF_VIEWPORT_SEAM_PIXELS
    })
}

fn bottom_shelf_drag_offset_pixels(movement_pixels: f64, closed_offset_pixels: f64) -> f64 {
    if movement_pixels < 0.0 {
        return -(movement_pixels.abs().sqrt() * 2.4)
            .min(BOTTOM_SHELF_DRAG_UPWARD_OVERDRAG_PIXELS_MAXIMUM);
    }
    movement_pixels.min(closed_offset_pixels + BOTTOM_SHELF_DRAG_DOWNWARD_OVERDRAG_PIXELS_MAXIMUM)
}

fn bottom_shelf_drag_target(
    closed_offset_pixels: f64,
    offset_pixels: f64,
    velocity_pixels_per_millisecond: f64,
    movement_pixels_maximum: f64,
) -> BottomShelfDragTarget {
    if movement_pixels_maximum < BOTTOM_SHELF_DRAG_MOVEMENT_PIXELS_MINIMUM {
        return BottomShelfDragTarget::Open;
    }

    let projected_offset_pixels = offset_pixels
        + velocity_pixels_per_millisecond * BOTTOM_SHELF_DRAG_PROJECTION_DURATION_MILLISECONDS;
    if velocity_pixels_per_millisecond >= BOTTOM_SHELF_DISMISSAL_VELOCITY_PIXELS_PER_MILLISECOND
        || projected_offset_pixels >= closed_offset_pixels * BOTTOM_SHELF_DISMISSAL_DISTANCE_RATIO
    {
        BottomShelfDragTarget::Closed
    } else {
        BottomShelfDragTarget::Open
    }
}

fn bottom_shelf_transform(state: BottomShelfState) -> String {
    match state {
        BottomShelfState::Closed | BottomShelfState::Preparing | BottomShelfState::Closing => {
            "translate3d(0, calc(100% + 1px), 0)".to_owned()
        }
        BottomShelfState::Opening | BottomShelfState::Open => "translate3d(0, 0, 0)".to_owned(),
        BottomShelfState::Dragging(drag) => {
            format!("translate3d(0, {:.3}px, 0)", drag.offset_pixels)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_offset_resists_upward_movement_and_bounds_downward_movement() {
        let upward = bottom_shelf_drag_offset_pixels(-100.0, 800.0);
        let downward = bottom_shelf_drag_offset_pixels(900.0, 800.0);

        assert!((upward - -16.0).abs() < f64::EPSILON);
        assert!((downward - 824.0).abs() < f64::EPSILON);
    }

    #[test]
    fn drag_target_requires_movement_before_dismissal() {
        assert_eq!(
            bottom_shelf_drag_target(800.0, 400.0, 1.0, 5.0),
            BottomShelfDragTarget::Open,
        );
    }

    #[test]
    fn drag_target_closes_for_distance_or_downward_velocity() {
        assert_eq!(
            bottom_shelf_drag_target(800.0, 230.0, 0.0, 230.0),
            BottomShelfDragTarget::Closed,
        );
        assert_eq!(
            bottom_shelf_drag_target(800.0, 20.0, 0.7, 20.0),
            BottomShelfDragTarget::Closed,
        );
    }

    #[test]
    fn drag_target_reopens_after_a_short_slow_drag() {
        assert_eq!(
            bottom_shelf_drag_target(800.0, 80.0, 0.1, 80.0),
            BottomShelfDragTarget::Open,
        );
    }

    #[test]
    fn closed_and_preparing_states_hide_the_modal_semantics() {
        assert_eq!(BottomShelfState::Closed.aria_hidden(), Some("true"));
        assert_eq!(BottomShelfState::Preparing.aria_hidden(), Some("true"));
        assert_eq!(BottomShelfState::Opening.aria_hidden(), None);
        assert_eq!(BottomShelfState::Open.aria_hidden(), None);
    }
}
