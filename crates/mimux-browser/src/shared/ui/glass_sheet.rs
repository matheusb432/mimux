//! A smoked-glass sheet that rises from the bottom over what it covers: it opens at half height,
//! drags up to full height, and drags down to close.
//!
//! The sheet draws no scrim, so its caller decides what dims beneath it and what stays above the
//! dimming, such as the control that toggles it. Its content composes a [`GlassSheetHeader`],
//! which drags it, and a [`GlassSheetBody`], which scrolls.

use std::time::Duration;

use leptos::{
    html,
    leptos_dom::helpers::{
        AnimationFrameRequestHandle, TimeoutHandle, request_animation_frame_with_handle,
        set_timeout_with_handle,
    },
    prelude::*,
};

use super::{lucide_icon::LucideIcon, reduced_motion::prefers_reduced_motion};

const GLASS_SHEET_DRAG_MOVEMENT_PIXELS_MINIMUM: f64 = 6.0;
const GLASS_SHEET_DRAG_PROJECTION_MILLISECONDS: f64 = 160.0;
/// Matches `--transition-duration-glass-sheet`, after which a leaving sheet unmounts.
const GLASS_SHEET_TRANSITION_MILLISECONDS: u64 = 240;
const GLASS_SHEET_INTERACTIVE_SELECTOR: &str =
    "button, a[href], input, select, textarea, [role=\"button\"], [contenteditable=\"true\"]";

/// How far a [`GlassSheet`] rises.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum GlassSheetDetent {
    #[default]
    Half,
    Full,
}

impl GlassSheetDetent {
    const fn name(self) -> &'static str {
        match self {
            Self::Half => "half",
            Self::Full => "full",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum GlassSheetPhase {
    #[default]
    Closed,
    /// Mounted below the viewport for the frames before it rises.
    Entering,
    Resting(GlassSheetDetent),
    Dragging(GlassSheetDrag),
    Leaving,
}

impl GlassSheetPhase {
    const fn name(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Entering => "entering",
            Self::Resting(_) => "resting",
            Self::Dragging(_) => "dragging",
            Self::Leaving => "leaving",
        }
    }

    const fn detent(self) -> Option<&'static str> {
        match self {
            Self::Resting(detent) => Some(detent.name()),
            Self::Closed | Self::Entering | Self::Dragging(_) | Self::Leaving => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GlassSheetDrag {
    pointer_id: i32,
    from: GlassSheetDetent,
    stops: GlassSheetStops,
    start_client_y: f64,
    start_top_pixels: f64,
    top_pixels: f64,
    last_client_y: f64,
    last_time_milliseconds: f64,
    velocity_pixels_per_millisecond: f64,
    movement_pixels_maximum: f64,
}

/// Where the sheet's top edge rests at each stop, in pixels from the top of the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GlassSheetStops {
    full_top_pixels: f64,
    half_top_pixels: f64,
    closed_top_pixels: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GlassSheetRelease {
    Rest(GlassSheetDetent),
    Close,
}

impl GlassSheetStops {
    fn from_viewport(viewport_height_pixels: f64, full_top_pixels: f64) -> Self {
        let closed_top_pixels = viewport_height_pixels.max(1.0);
        Self {
            full_top_pixels: full_top_pixels.clamp(0.0, closed_top_pixels / 2.0),
            half_top_pixels: closed_top_pixels / 2.0,
            closed_top_pixels,
        }
    }

    fn clamp(self, top_pixels: f64) -> f64 {
        top_pixels.clamp(self.full_top_pixels, self.closed_top_pixels)
    }

    /// Where a drag that moved at most `movement_pixels_maximum` and let go at `top_pixels`,
    /// moving at `velocity_pixels_per_millisecond` (downward positive), comes to rest: the stop
    /// nearest to where its motion would carry it.
    fn release(
        self,
        from: GlassSheetDetent,
        top_pixels: f64,
        velocity_pixels_per_millisecond: f64,
        movement_pixels_maximum: f64,
    ) -> GlassSheetRelease {
        if movement_pixels_maximum < GLASS_SHEET_DRAG_MOVEMENT_PIXELS_MINIMUM {
            return GlassSheetRelease::Rest(from);
        }
        let projected =
            top_pixels + velocity_pixels_per_millisecond * GLASS_SHEET_DRAG_PROJECTION_MILLISECONDS;
        [
            (
                self.full_top_pixels,
                GlassSheetRelease::Rest(GlassSheetDetent::Full),
            ),
            (
                self.half_top_pixels,
                GlassSheetRelease::Rest(GlassSheetDetent::Half),
            ),
            (self.closed_top_pixels, GlassSheetRelease::Close),
        ]
        .into_iter()
        .min_by(|(left, _), (right, _)| {
            (left - projected)
                .abs()
                .total_cmp(&(right - projected).abs())
        })
        .map_or(GlassSheetRelease::Rest(from), |(_, release)| release)
    }
}

#[derive(Clone, Copy)]
enum GlassSheetWork {
    AnimationFrame(AnimationFrameRequestHandle),
    Timeout(TimeoutHandle),
}

impl GlassSheetWork {
    fn cancel(self) {
        match self {
            Self::AnimationFrame(handle) => handle.cancel(),
            Self::Timeout(handle) => handle.clear(),
        }
    }
}

#[derive(Clone, Copy)]
struct GlassSheetController {
    open: Signal<bool>,
    expanded: Signal<bool>,
    phase: RwSignal<GlassSheetPhase>,
    sheet: NodeRef<html::Section>,
    work: StoredValue<Option<GlassSheetWork>>,
    on_close: Callback<()>,
}

/// Renders a smoked-glass sheet over the bottom of the viewport while `open`, mounting its
/// content only then; `expanded` raises it to full height, and dragging it down or Escape asks
/// `on_close` to close it.
#[component]
pub(crate) fn GlassSheet(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] label: Signal<String>,
    on_close: Callback<()>,
    #[prop(optional, into)] expanded: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let controller = GlassSheetController {
        open,
        expanded,
        phase: RwSignal::new(GlassSheetPhase::Closed),
        sheet: NodeRef::new(),
        work: StoredValue::new(None),
        on_close,
    };
    controller.install_lifecycle();
    let mounted = move || controller.phase.get() != GlassSheetPhase::Closed;
    view! {
        <Show when=mounted>
            <section
                node_ref=controller.sheet
                class="ui-glass-sheet"
                role="dialog"
                aria-label=move || label.get()
                data-phase=move || controller.phase.get().name()
                data-detent=move || controller.phase.get().detent()
                style:top=move || match controller.phase.get() {
                    GlassSheetPhase::Dragging(drag) => Some(format!("{:.1}px", drag.top_pixels)),
                    _ => None,
                }
                on:pointerdown=move |event| controller.pointer_down(&event)
                on:pointermove=move |event| controller.pointer_move(&event)
                on:pointerup=move |event| controller.pointer_up(&event)
                on:pointercancel=move |event| controller.cancel_drag(&event)
                on:lostpointercapture=move |event| controller.cancel_drag(&event)
                on:keydown=move |event| {
                    if event.key() == "Escape" {
                        event.prevent_default();
                        on_close.run(());
                    }
                }
            >
                <div
                    class="ui-glass-sheet-grabber"
                    data-glass-sheet-drag-area
                    aria-hidden="true"
                ></div>
                {children()}
            </section>
        </Show>
    }
}

/// The sheet's head, which drags it: `children` lead, and the close button ends it.
#[component]
pub(crate) fn GlassSheetHeader(
    #[prop(into)] close_label: Signal<String>,
    on_close: Callback<()>,
    children: Children,
) -> impl IntoView {
    view! {
        <header class="ui-glass-sheet-head" data-glass-sheet-drag-area>
            {children()}
            <button
                type="button"
                class="ui-glass-sheet-close"
                aria-label=move || close_label.get()
                on:click=move |_| on_close.run(())
            >
                <LucideIcon icon=icondata::LuX size=18 />
            </button>
        </header>
    }
}

/// The sheet's scrolling content below its head.
#[component]
pub(crate) fn GlassSheetBody(children: Children) -> impl IntoView {
    view! { <div class="ui-glass-sheet-body">{children()}</div> }
}

impl GlassSheetController {
    fn install_lifecycle(self) {
        Effect::new(move |_| self.synchronize(self.open.get()));
        Effect::new(move |_| {
            if self.expanded.get()
                && matches!(
                    self.phase.get_untracked(),
                    GlassSheetPhase::Resting(GlassSheetDetent::Half)
                )
            {
                self.phase
                    .set(GlassSheetPhase::Resting(GlassSheetDetent::Full));
            }
        });
        on_cleanup(move || self.clear_work());
    }

    fn synchronize(self, open: bool) {
        match (open, self.phase.get_untracked()) {
            (true, GlassSheetPhase::Closed) => self.enter(),
            (true, GlassSheetPhase::Leaving) => self.rest(self.opening_detent()),
            (
                false,
                GlassSheetPhase::Entering
                | GlassSheetPhase::Resting(_)
                | GlassSheetPhase::Dragging(_),
            ) => self.leave(),
            (
                true,
                GlassSheetPhase::Entering
                | GlassSheetPhase::Resting(_)
                | GlassSheetPhase::Dragging(_),
            )
            | (false, GlassSheetPhase::Closed | GlassSheetPhase::Leaving) => {}
        }
    }

    fn opening_detent(self) -> GlassSheetDetent {
        if self.expanded.get_untracked() {
            GlassSheetDetent::Full
        } else {
            GlassSheetDetent::Half
        }
    }

    fn rest(self, detent: GlassSheetDetent) {
        self.clear_work();
        self.phase.set(GlassSheetPhase::Resting(detent));
    }

    /// Mounts the sheet below the viewport, then lets it rise once that position has painted.
    fn enter(self) {
        self.clear_work();
        self.phase.set(GlassSheetPhase::Entering);
        if prefers_reduced_motion() {
            self.rest(self.opening_detent());
            return;
        }
        self.schedule_rise(2);
    }

    fn schedule_rise(self, frames_remaining: u8) {
        let request = request_animation_frame_with_handle(move || {
            self.work.set_value(None);
            if self.phase.get_untracked() != GlassSheetPhase::Entering {
                return;
            }
            if frames_remaining > 1 {
                self.schedule_rise(frames_remaining - 1);
            } else {
                self.rest(self.opening_detent());
            }
        });
        match request {
            Ok(handle) => self
                .work
                .set_value(Some(GlassSheetWork::AnimationFrame(handle))),
            Err(_) => self.rest(self.opening_detent()),
        }
    }

    fn leave(self) {
        self.clear_work();
        if prefers_reduced_motion() {
            self.phase.set(GlassSheetPhase::Closed);
            return;
        }
        self.phase.set(GlassSheetPhase::Leaving);
        match set_timeout_with_handle(
            move || {
                self.work.set_value(None);
                if self.phase.get_untracked() != GlassSheetPhase::Leaving {
                    return;
                }
                if self.open.get_untracked() {
                    self.rest(self.opening_detent());
                } else {
                    self.phase.set(GlassSheetPhase::Closed);
                }
            },
            Duration::from_millis(GLASS_SHEET_TRANSITION_MILLISECONDS),
        ) {
            Ok(handle) => self.work.set_value(Some(GlassSheetWork::Timeout(handle))),
            Err(_) => self.phase.set(GlassSheetPhase::Closed),
        }
    }

    fn clear_work(self) {
        if let Some(Some(work)) = self.work.try_get_value() {
            work.cancel();
            self.work.set_value(None);
        }
    }

    fn pointer_down(self, event: &web_sys::PointerEvent) {
        let GlassSheetPhase::Resting(from) = self.phase.get_untracked() else {
            return;
        };
        if !event.is_primary() || event.button() != 0 || !pointer_starts_in_drag_area(event) {
            return;
        }
        let Some(sheet) = self.sheet.get_untracked() else {
            return;
        };
        event.prevent_default();
        let _ = sheet.set_pointer_capture(event.pointer_id());
        let top_pixels = sheet.get_bounding_client_rect().top();
        let client_y = f64::from(event.client_y());
        self.phase.set(GlassSheetPhase::Dragging(GlassSheetDrag {
            pointer_id: event.pointer_id(),
            from,
            stops: sheet_stops(&sheet),
            start_client_y: client_y,
            start_top_pixels: top_pixels,
            top_pixels,
            last_client_y: client_y,
            last_time_milliseconds: event.time_stamp(),
            velocity_pixels_per_millisecond: 0.0,
            movement_pixels_maximum: 0.0,
        }));
    }

    fn pointer_move(self, event: &web_sys::PointerEvent) {
        let GlassSheetPhase::Dragging(mut drag) = self.phase.get_untracked() else {
            return;
        };
        if event.pointer_id() != drag.pointer_id {
            return;
        }
        event.prevent_default();
        let client_y = f64::from(event.client_y());
        let elapsed = (event.time_stamp() - drag.last_time_milliseconds).max(1.0);
        drag.velocity_pixels_per_millisecond = (client_y - drag.last_client_y) / elapsed;
        drag.last_client_y = client_y;
        drag.last_time_milliseconds = event.time_stamp();
        let movement = client_y - drag.start_client_y;
        drag.movement_pixels_maximum = drag.movement_pixels_maximum.max(movement.abs());
        drag.top_pixels = drag.stops.clamp(drag.start_top_pixels + movement);
        self.phase.set(GlassSheetPhase::Dragging(drag));
    }

    fn pointer_up(self, event: &web_sys::PointerEvent) {
        let GlassSheetPhase::Dragging(drag) = self.phase.get_untracked() else {
            return;
        };
        if event.pointer_id() != drag.pointer_id {
            return;
        }
        event.prevent_default();
        if let Some(sheet) = self.sheet.get_untracked() {
            let _ = sheet.release_pointer_capture(event.pointer_id());
        }
        match drag.stops.release(
            drag.from,
            drag.top_pixels,
            drag.velocity_pixels_per_millisecond,
            drag.movement_pixels_maximum,
        ) {
            GlassSheetRelease::Rest(detent) => self.rest(detent),
            GlassSheetRelease::Close => {
                self.leave();
                self.on_close.run(());
            }
        }
    }

    fn cancel_drag(self, event: &web_sys::PointerEvent) {
        if let GlassSheetPhase::Dragging(drag) = self.phase.get_untracked()
            && drag.pointer_id == event.pointer_id()
        {
            self.rest(drag.from);
        }
    }
}

/// The stops for the viewport the sheet covers; the stylesheet resolves the full-height stop into
/// the sheet's `scroll-margin-top`, which reads back in pixels.
fn sheet_stops(sheet: &web_sys::HtmlElement) -> GlassSheetStops {
    let viewport_height = window()
        .inner_height()
        .ok()
        .and_then(|height| height.as_f64())
        .unwrap_or(0.0);
    let full_top = window()
        .get_computed_style(sheet)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value("scroll-margin-top").ok())
        .and_then(|value| value.trim_end_matches("px").parse::<f64>().ok())
        .unwrap_or(0.0);
    GlassSheetStops::from_viewport(viewport_height, full_top)
}

fn pointer_starts_in_drag_area(event: &web_sys::PointerEvent) -> bool {
    use wasm_bindgen::JsCast;

    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return false;
    };
    let closest = |selector: &str| target.closest(selector).ok().flatten().is_some();
    closest("[data-glass-sheet-drag-area]") && !closest(GLASS_SHEET_INTERACTIVE_SELECTOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOPS: GlassSheetStops = GlassSheetStops {
        full_top_pixels: 56.0,
        half_top_pixels: 448.0,
        closed_top_pixels: 896.0,
    };

    #[test]
    fn a_tap_on_the_handle_keeps_the_sheet_where_it_was() {
        assert_eq!(
            STOPS.release(GlassSheetDetent::Half, 452.0, 2.0, 4.0),
            GlassSheetRelease::Rest(GlassSheetDetent::Half)
        );
    }

    #[test]
    fn a_release_rests_at_the_stop_nearest_where_its_motion_carries_it() {
        assert_eq!(
            STOPS.release(GlassSheetDetent::Half, 200.0, 0.0, 248.0),
            GlassSheetRelease::Rest(GlassSheetDetent::Full)
        );
        assert_eq!(
            STOPS.release(GlassSheetDetent::Full, 300.0, 0.0, 244.0),
            GlassSheetRelease::Rest(GlassSheetDetent::Half)
        );
        assert_eq!(
            STOPS.release(GlassSheetDetent::Half, 700.0, 0.0, 252.0),
            GlassSheetRelease::Close
        );
    }

    #[test]
    fn a_downward_flick_closes_a_sheet_released_near_half_height() {
        assert_eq!(
            STOPS.release(GlassSheetDetent::Half, 520.0, 2.0, 72.0),
            GlassSheetRelease::Close
        );
        assert_eq!(
            STOPS.release(GlassSheetDetent::Half, 420.0, -2.0, 28.0),
            GlassSheetRelease::Rest(GlassSheetDetent::Full)
        );
    }

    #[test]
    fn stops_follow_the_viewport_and_keep_full_height_above_half() {
        let stops = GlassSheetStops::from_viewport(800.0, 600.0);
        assert!((stops.half_top_pixels - 400.0).abs() < f64::EPSILON);
        assert!((stops.full_top_pixels - 400.0).abs() < f64::EPSILON);
        assert!((stops.clamp(-20.0) - 400.0).abs() < f64::EPSILON);
        assert!((stops.clamp(900.0) - 800.0).abs() < f64::EPSILON);
    }
}
