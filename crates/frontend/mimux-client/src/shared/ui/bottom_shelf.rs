use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{
        AnimationFrameRequestHandle, TimeoutHandle, request_animation_frame_with_handle,
        set_timeout_with_handle,
    },
    portal::Portal,
    prelude::*,
};
use mimux_ui_contracts::test_ids;

use super::{
    icon_button::{IconButton, IconButtonShape},
    lucide_icon::LucideIcon,
};

const BOTTOM_SHELF_DISMISSAL_DISTANCE_RATIO: f64 = 0.28;
const BOTTOM_SHELF_DISMISSAL_VELOCITY_PIXELS_PER_MILLISECOND: f64 = 0.65;
const BOTTOM_SHELF_DRAG_MOVEMENT_PIXELS_MINIMUM: f64 = 6.0;
const BOTTOM_SHELF_DRAG_PROJECTION_DURATION_MILLISECONDS: f64 = 160.0;
const BOTTOM_SHELF_DRAG_UPWARD_OVERDRAG_PIXELS_MAXIMUM: f64 = 16.0;
const BOTTOM_SHELF_DRAG_DOWNWARD_OVERDRAG_PIXELS_MAXIMUM: f64 = 24.0;
const BOTTOM_SHELF_ENTER_DURATION_MILLISECONDS: u64 = 480;
const BOTTOM_SHELF_EXIT_DURATION_MILLISECONDS: u64 = 380;
const BOTTOM_SHELF_VIEWPORT_SEAM_PIXELS: f64 = 1.0;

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

    const fn aria_hidden(self) -> Option<&'static str> {
        if matches!(self, Self::Closed | Self::Preparing) {
            Some("true")
        } else {
            None
        }
    }

    fn open_progress(self) -> f64 {
        match self {
            Self::Closed | Self::Preparing | Self::Closing => 0.0,
            Self::Opening | Self::Open => 1.0,
            Self::Dragging(drag) => {
                bottom_shelf_open_progress(drag.offset_pixels, drag.closed_offset_pixels)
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

/// Renders one persistent modal shelf controlled by reactive open and content state.
#[component]
pub fn BottomShelf(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] close_label: Signal<String>,
    on_dismiss: Callback<()>,
    children: ChildrenFn,
) -> impl IntoView {
    let state = RwSignal::new(BottomShelfState::Closed);
    let shelf = NodeRef::<html::Section>::new();
    let opening_work = StoredValue::<Option<BottomShelfOpeningWork>>::new(None);
    let closing_timeout = StoredValue::<Option<TimeoutHandle>>::new(None);
    let focus_origin = StoredValue::<Option<web_sys::HtmlElement>>::new(None);
    let dismiss = Callback::new(move |()| {
        begin_bottom_shelf_dismissal(
            state,
            opening_work,
            closing_timeout,
            focus_origin,
            on_dismiss,
        );
    });

    install_bottom_shelf_lifecycle(
        open,
        state,
        shelf,
        opening_work,
        closing_timeout,
        focus_origin,
        dismiss,
    );

    view! {
        <Portal>
            <div
                class=move || bottom_shelf_layer_class(state.get())
                aria-hidden=move || state.get().aria_hidden()
            >
                <div
                    aria-hidden="true"
                    class=move || bottom_shelf_scrim_class(state.get())
                    style:opacity=move || format!("{:.3}", state.get().open_progress() * 0.72)
                    on:click=move |_| dismiss.run(())
                ></div>
                <section
                    node_ref=shelf
                    role="dialog"
                    aria-modal="true"
                    aria-label=move || title.get()
                    aria-hidden=move || state.get().aria_hidden()
                    tabindex="-1"
                    data-testid=test_ids::BOTTOM_SHELF.value()
                    data-state=move || state.get().name()
                    class=move || bottom_shelf_class(state.get())
                    style:transform=move || bottom_shelf_transform(state.get())
                    on:pointerdown=move |event| {
                        bottom_shelf_pointer_down(state, shelf, &event);
                    }
                    on:pointermove=move |event| bottom_shelf_pointer_move(state, &event)
                    on:pointerup=move |event| {
                        bottom_shelf_pointer_up(
                            state,
                            shelf,
                            opening_work,
                            closing_timeout,
                            dismiss,
                            &event,
                        );
                    }
                    on:pointercancel=move |event| {
                        cancel_bottom_shelf_drag(
                            state,
                            shelf,
                            opening_work,
                            closing_timeout,
                            &event,
                        );
                    }
                    on:lostpointercapture=move |event| {
                        cancel_bottom_shelf_drag(
                            state,
                            shelf,
                            opening_work,
                            closing_timeout,
                            &event,
                        );
                    }
                    on:keydown=move |event| {
                        bottom_shelf_key_down(
                            state,
                            shelf,
                            opening_work,
                            closing_timeout,
                            dismiss,
                            &event,
                        );
                    }
                >
                    <BottomShelfSurface
                        title
                        close_label
                        on_close=dismiss
                        children=children.clone()
                    />
                </section>
            </div>
        </Portal>
    }
}

fn install_bottom_shelf_lifecycle(
    open: Signal<bool>,
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    focus_origin: StoredValue<Option<web_sys::HtmlElement>>,
    dismiss: Callback<()>,
) {
    Effect::new(move |_| {
        synchronize_bottom_shelf(
            open,
            state,
            shelf,
            opening_work,
            closing_timeout,
            focus_origin,
            dismiss,
        );
    });
    on_cleanup(move || {
        clear_bottom_shelf_opening_work(opening_work);
        clear_bottom_shelf_timeout(closing_timeout);
        set_application_inert(false);
    });
}

#[component]
fn BottomShelfSurface(
    title: Signal<String>,
    close_label: Signal<String>,
    on_close: Callback<()>,
    children: ChildrenFn,
) -> impl IntoView {
    view! {
        <div class="relative isolate flex h-full flex-col overflow-hidden rounded-t-bottom-shelf border border-b-0 border-line bg-surface shadow-bottom-shelf">
            <header
                data-testid=test_ids::BOTTOM_SHELF_DRAG_SURFACE.value()
                data-bottom-shelf-drag-area
                class="relative z-(--z-bottom-shelf-controls) grid min-h-18 cursor-grab touch-none select-none grid-cols-3 items-center border-b border-line px-3 pt-1 active:cursor-grabbing"
            >
                <div class="justify-self-start">
                    <IconButton
                        shape=IconButtonShape::Circle
                        aria_label_signal=close_label
                        on_click=on_close
                    >
                        <LucideIcon icon=icondata::LuX size=24 />
                    </IconButton>
                </div>
                <h2 class="min-w-0 truncate text-center text-base font-bold tracking-tight">
                    {move || title.get()}
                </h2>
                <span class="size-11 justify-self-end" aria-hidden="true"></span>
            </header>
            <div class="relative min-h-0 flex-1 overflow-hidden">{children()}</div>
        </div>
    }
}

fn synchronize_bottom_shelf(
    open: Signal<bool>,
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    focus_origin: StoredValue<Option<web_sys::HtmlElement>>,
    dismiss: Callback<()>,
) {
    let open_requested = open.get();
    match (open_requested, state.get_untracked()) {
        (true, BottomShelfState::Closed) => {
            prepare_bottom_shelf_opening(
                open,
                state,
                shelf,
                opening_work,
                closing_timeout,
                focus_origin,
            );
        }
        (
            false,
            BottomShelfState::Preparing
            | BottomShelfState::Opening
            | BottomShelfState::Open
            | BottomShelfState::Dragging(_),
        ) => {
            dismiss.run(());
        }
        (
            true,
            BottomShelfState::Preparing
            | BottomShelfState::Opening
            | BottomShelfState::Open
            | BottomShelfState::Dragging(_)
            | BottomShelfState::Closing,
        )
        | (false, BottomShelfState::Closed | BottomShelfState::Closing) => {}
    }
}

fn prepare_bottom_shelf_opening(
    open: Signal<bool>,
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    focus_origin: StoredValue<Option<web_sys::HtmlElement>>,
) {
    clear_bottom_shelf_opening_work(opening_work);
    clear_bottom_shelf_timeout(closing_timeout);
    focus_origin.set_value(active_html_element());
    state.set(BottomShelfState::Preparing);
    set_application_inert(true);

    schedule_bottom_shelf_opening_frame(open, state, shelf, opening_work, closing_timeout, 2);
}

fn schedule_bottom_shelf_opening_frame(
    open: Signal<bool>,
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    frames_remaining: u8,
) {
    let request = request_animation_frame_with_handle(move || {
        opening_work.set_value(None);
        if !open.get_untracked() || state.get_untracked() != BottomShelfState::Preparing {
            return;
        }
        if frames_remaining > 1 {
            schedule_bottom_shelf_opening_frame(
                open,
                state,
                shelf,
                opening_work,
                closing_timeout,
                frames_remaining - 1,
            );
        } else {
            begin_bottom_shelf_opening(state, shelf, opening_work, closing_timeout);
        }
    });

    match request {
        Ok(handle) => opening_work.set_value(Some(BottomShelfOpeningWork::AnimationFrame(handle))),
        Err(_) if open.get_untracked() && state.get_untracked() == BottomShelfState::Preparing => {
            begin_bottom_shelf_opening(state, shelf, opening_work, closing_timeout);
        }
        Err(_) => {}
    }
}

fn begin_bottom_shelf_opening(
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
) {
    clear_bottom_shelf_opening_work(opening_work);
    clear_bottom_shelf_timeout(closing_timeout);
    state.set(BottomShelfState::Opening);
    focus_first_bottom_shelf_element(shelf);

    if prefers_reduced_motion() {
        state.set(BottomShelfState::Open);
        return;
    }

    let duration = Duration::from_millis(BOTTOM_SHELF_ENTER_DURATION_MILLISECONDS);
    match set_timeout_with_handle(
        move || {
            opening_work.set_value(None);
            if state.get_untracked() == BottomShelfState::Opening {
                state.set(BottomShelfState::Open);
            }
        },
        duration,
    ) {
        Ok(handle) => opening_work.set_value(Some(BottomShelfOpeningWork::Timeout(handle))),
        Err(_) => state.set(BottomShelfState::Open),
    }
}

fn begin_bottom_shelf_dismissal(
    state: RwSignal<BottomShelfState>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    focus_origin: StoredValue<Option<web_sys::HtmlElement>>,
    on_dismiss: Callback<()>,
) {
    if matches!(
        state.get_untracked(),
        BottomShelfState::Closed | BottomShelfState::Closing
    ) {
        return;
    }

    clear_bottom_shelf_opening_work(opening_work);
    clear_bottom_shelf_timeout(closing_timeout);
    state.set(BottomShelfState::Closing);
    let duration = bottom_shelf_exit_duration(prefers_reduced_motion());
    match set_timeout_with_handle(
        move || {
            finish_bottom_shelf_dismissal(state, closing_timeout, focus_origin, on_dismiss);
        },
        duration,
    ) {
        Ok(handle) => closing_timeout.set_value(Some(handle)),
        Err(_) => {
            finish_bottom_shelf_dismissal(state, closing_timeout, focus_origin, on_dismiss);
        }
    }
}

fn finish_bottom_shelf_dismissal(
    state: RwSignal<BottomShelfState>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    focus_origin: StoredValue<Option<web_sys::HtmlElement>>,
    on_dismiss: Callback<()>,
) {
    closing_timeout.set_value(None);
    state.set(BottomShelfState::Closed);
    set_application_inert(false);
    if let Some(origin) = focus_origin.get_value() {
        let _ = origin.focus();
    }
    on_dismiss.run(());
}

fn clear_bottom_shelf_timeout(timeout: StoredValue<Option<TimeoutHandle>>) {
    if let Some(Some(handle)) = timeout.try_get_value() {
        handle.clear();
        timeout.set_value(None);
    }
}

fn clear_bottom_shelf_opening_work(opening_work: StoredValue<Option<BottomShelfOpeningWork>>) {
    if let Some(Some(work)) = opening_work.try_get_value() {
        work.cancel();
        opening_work.set_value(None);
    }
}

fn bottom_shelf_pointer_down(
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    event: &web_sys::PointerEvent,
) {
    if state.get_untracked() != BottomShelfState::Open
        || !event.is_primary()
        || event.button() != 0
        || !pointer_starts_in_drag_area(event)
    {
        return;
    }

    event.prevent_default();
    if let Some(shelf) = shelf.get() {
        let _ = shelf.set_pointer_capture(event.pointer_id());
    }
    let client_y = f64::from(event.client_y());
    state.set(BottomShelfState::Dragging(BottomShelfDrag {
        pointer_id: event.pointer_id(),
        start_client_y: client_y,
        last_client_y: client_y,
        last_time_milliseconds: event.time_stamp(),
        velocity_pixels_per_millisecond: 0.0,
        movement_pixels_maximum: 0.0,
        closed_offset_pixels: bottom_shelf_closed_offset_pixels(shelf),
        offset_pixels: 0.0,
    }));
}

fn bottom_shelf_pointer_move(state: RwSignal<BottomShelfState>, event: &web_sys::PointerEvent) {
    let BottomShelfState::Dragging(mut drag_current) = state.get_untracked() else {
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
    state.set(BottomShelfState::Dragging(drag_current));
}

fn bottom_shelf_pointer_up(
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    dismiss: Callback<()>,
    event: &web_sys::PointerEvent,
) {
    let BottomShelfState::Dragging(drag_finished) = state.get_untracked() else {
        return;
    };
    if event.pointer_id() != drag_finished.pointer_id {
        return;
    }

    event.prevent_default();
    if let Some(shelf) = shelf.get() {
        let _ = shelf.release_pointer_capture(event.pointer_id());
    }
    match bottom_shelf_drag_target(
        drag_finished.closed_offset_pixels,
        drag_finished.offset_pixels,
        drag_finished.velocity_pixels_per_millisecond,
        drag_finished.movement_pixels_maximum,
    ) {
        BottomShelfDragTarget::Open => {
            begin_bottom_shelf_opening(state, shelf, opening_work, closing_timeout);
        }
        BottomShelfDragTarget::Closed => {
            dismiss.run(());
        }
    }
}

fn cancel_bottom_shelf_drag(
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    event: &web_sys::PointerEvent,
) {
    if matches!(
        state.get_untracked(),
        BottomShelfState::Dragging(drag) if drag.pointer_id == event.pointer_id()
    ) {
        begin_bottom_shelf_opening(state, shelf, opening_work, closing_timeout);
    }
}

fn bottom_shelf_key_down(
    state: RwSignal<BottomShelfState>,
    shelf: NodeRef<html::Section>,
    opening_work: StoredValue<Option<BottomShelfOpeningWork>>,
    closing_timeout: StoredValue<Option<TimeoutHandle>>,
    dismiss: Callback<()>,
    event: &web_sys::KeyboardEvent,
) {
    match event.key().as_str() {
        "Tab" => trap_bottom_shelf_focus(shelf, event),
        "ArrowDown" | "End" | "Escape" => {
            event.prevent_default();
            dismiss.run(());
        }
        "ArrowUp" | "Home" => {
            event.prevent_default();
            if !matches!(
                state.get_untracked(),
                BottomShelfState::Closed | BottomShelfState::Preparing
            ) {
                begin_bottom_shelf_opening(state, shelf, opening_work, closing_timeout);
            }
        }
        _ => {}
    }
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
        .closest(
            "button, a[href], input, select, textarea, [role=\"button\"], [contenteditable=\"true\"], [data-bottom-shelf-drag-ignore]",
        )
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

fn bottom_shelf_open_progress(offset_pixels: f64, closed_offset_pixels: f64) -> f64 {
    1.0 - (offset_pixels / closed_offset_pixels).clamp(0.0, 1.0)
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

fn bottom_shelf_layer_class(state: BottomShelfState) -> &'static str {
    match state {
        BottomShelfState::Closed => {
            "pointer-events-none invisible fixed inset-0 z-(--z-dialog-surface) isolate h-dvh w-full overflow-hidden text-text"
        }
        BottomShelfState::Preparing => {
            "pointer-events-none fixed inset-0 z-(--z-dialog-surface) isolate h-dvh w-full overflow-hidden text-text"
        }
        BottomShelfState::Opening
        | BottomShelfState::Open
        | BottomShelfState::Dragging(_)
        | BottomShelfState::Closing => {
            "pointer-events-auto fixed inset-0 z-(--z-dialog-surface) isolate h-dvh w-full overflow-hidden text-text"
        }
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

fn bottom_shelf_class(state: BottomShelfState) -> &'static str {
    match state {
        BottomShelfState::Closed | BottomShelfState::Preparing | BottomShelfState::Dragging(_) => {
            "fixed bottom-0 left-bottom-shelf-left right-bottom-shelf-right top-bottom-shelf-top will-change-transform outline-none transition-none"
        }
        BottomShelfState::Closing => {
            "fixed bottom-0 left-bottom-shelf-left right-bottom-shelf-right top-bottom-shelf-top will-change-transform outline-none motion-safe:transition-transform duration-bottom-shelf-exit ease-bottom-shelf-exit motion-reduce:transition-none"
        }
        BottomShelfState::Opening | BottomShelfState::Open => {
            "fixed bottom-0 left-bottom-shelf-left right-bottom-shelf-right top-bottom-shelf-top will-change-transform outline-none motion-safe:transition-transform duration-bottom-shelf-enter ease-bottom-shelf-enter motion-reduce:transition-none"
        }
    }
}

fn bottom_shelf_scrim_class(state: BottomShelfState) -> &'static str {
    if matches!(
        state,
        BottomShelfState::Closed | BottomShelfState::Preparing | BottomShelfState::Dragging(_)
    ) {
        "fixed inset-0 bg-scrim cursor-default outline-none transition-none"
    } else {
        "fixed inset-0 bg-scrim cursor-default outline-none motion-safe:transition-opacity duration-bottom-shelf-companion ease-bottom-shelf-enter motion-reduce:transition-none"
    }
}

fn bottom_shelf_exit_duration(reduced_motion: bool) -> Duration {
    if reduced_motion {
        Duration::ZERO
    } else {
        Duration::from_millis(BOTTOM_SHELF_EXIT_DURATION_MILLISECONDS)
    }
}

fn prefers_reduced_motion() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        window()
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

fn active_html_element() -> Option<web_sys::HtmlElement> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        document().active_element()?.dyn_into().ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

fn set_application_inert(inert: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        if let Some(application) = document()
            .get_element_by_id("app")
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
        {
            application.set_inert(inert);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = inert;
    }
}

fn focus_first_bottom_shelf_element(shelf: NodeRef<html::Section>) {
    #[cfg(target_arch = "wasm32")]
    if let Some(shelf) = shelf.get() {
        let focusable = bottom_shelf_focusable_elements(&shelf);
        if let Some(first) = focusable.first() {
            let _ = first.focus();
        } else {
            let _ = shelf.focus();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = shelf;
}

fn trap_bottom_shelf_focus(shelf: NodeRef<html::Section>, event: &web_sys::KeyboardEvent) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;

        let Some(shelf) = shelf.get() else {
            return;
        };
        let focusable = bottom_shelf_focusable_elements(&shelf);
        if focusable.is_empty() {
            event.prevent_default();
            return;
        }
        let active = document().active_element();
        let boundary = if event.shift_key() {
            focusable.first()
        } else {
            focusable.last()
        };
        let at_boundary = active
            .as_ref()
            .and_then(|active| active.dyn_ref::<web_sys::HtmlElement>())
            .is_none_or(|active| {
                boundary.is_some_and(|boundary| {
                    let active_node: &web_sys::Node = active.as_ref();
                    let boundary_node: &web_sys::Node = boundary.as_ref();
                    active_node.is_same_node(Some(boundary_node))
                })
            });
        if at_boundary {
            event.prevent_default();
            let destination = if event.shift_key() {
                focusable.last()
            } else {
                focusable.first()
            };
            if let Some(destination) = destination {
                let _ = destination.focus();
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = shelf;
        let _ = event;
    }
}

#[cfg(target_arch = "wasm32")]
fn bottom_shelf_focusable_elements(shelf: &web_sys::HtmlElement) -> Vec<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;

    let selector = "a[href], button:not([disabled]), iframe, input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex=\"-1\"])";
    let Ok(nodes) = shelf.query_selector_all(selector) else {
        return Vec::new();
    };
    (0..nodes.length())
        .filter_map(|index| nodes.get(index))
        .filter_map(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
        .collect()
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
    fn reduced_motion_removes_the_exit_delay() {
        assert_eq!(bottom_shelf_exit_duration(true), Duration::ZERO);
        assert_eq!(
            bottom_shelf_exit_duration(false),
            Duration::from_millis(BOTTOM_SHELF_EXIT_DURATION_MILLISECONDS),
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
