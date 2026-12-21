mod layout;
mod seen_guided_tours;

use leptos::{html, portal::Portal, prelude::*};
use leptos_i18n::t_string;
use leptos_use_event_listener::use_event_listener;
use mimux_i18n::{Locale, use_i18n};
use wasm_bindgen::JsCast;

use self::{
    layout::{
        GuidedTourCardEdge, GuidedTourLayout, GuidedTourRect, GuidedTourViewport,
        guided_tour_layout,
    },
    seen_guided_tours::SeenGuidedTours,
};
use super::{
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
};
use crate::shared::browser_storage::{BrowserStorageKey, local_storage};

const SEEN_GUIDED_TOURS_STORAGE_KEY: BrowserStorageKey<SeenGuidedTours> =
    BrowserStorageKey::new("guidedTours.seen");

/// Matches the `data-tour` attribute on a spotlight target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuidedTourAnchor(&'static str);

impl GuidedTourAnchor {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self(name)
    }

    pub(crate) const fn value(self) -> &'static str {
        self.0
    }

    fn selector(self) -> String {
        format!(r#"[data-tour="{}"]"#, self.0)
    }
}

pub(crate) struct GuidedTourStep {
    anchor: Option<GuidedTourAnchor>,
    title: String,
    body: String,
}

impl GuidedTourStep {
    /// Centers the card if no rendered element matches `anchor`.
    pub(crate) fn new(
        anchor: Option<GuidedTourAnchor>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            anchor,
            title: title.into(),
            body: body.into(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct GuidedTour {
    id: &'static str,
    localize_steps: fn(Locale) -> Vec<GuidedTourStep>,
}

impl GuidedTour {
    /// Use a unique, stable ID to persist whether the tour has been seen.
    pub(crate) const fn new(
        id: &'static str,
        localize_steps: fn(Locale) -> Vec<GuidedTourStep>,
    ) -> Self {
        Self { id, localize_steps }
    }
}

impl PartialEq for GuidedTour {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GuidedTourControl {
    tour: Signal<GuidedTour>,
    active: RwSignal<bool>,
    unseen: RwSignal<bool>,
}

impl GuidedTourControl {
    /// Reads seen tours once, without subscribing to storage changes.
    pub(crate) fn new(tour: impl Into<Signal<GuidedTour>>) -> Self {
        let tour = tour.into();
        let id = tour.get_untracked().id;
        let unseen = read_seen_guided_tours().is_none_or(|seen| !seen.contains(id));
        Self {
            tour,
            active: RwSignal::new(false),
            unseen: RwSignal::new(unseen),
        }
    }

    pub(crate) fn start(self) {
        self.active.set(true);
        if self.unseen.get_untracked() {
            self.unseen.set(false);
            record_seen_guided_tour(self.tour.get_untracked().id);
        }
    }

    /// Whether the tour never started in this browser.
    pub(crate) fn unseen(self) -> bool {
        self.unseen.get()
    }
}

fn read_seen_guided_tours() -> Option<SeenGuidedTours> {
    let storage = local_storage()?;
    SEEN_GUIDED_TOURS_STORAGE_KEY.read(&storage).ok().flatten()
}

fn record_seen_guided_tour(tour_id: &str) {
    let Some(storage) = local_storage() else {
        return;
    };
    let mut seen = SEEN_GUIDED_TOURS_STORAGE_KEY
        .read(&storage)
        .ok()
        .flatten()
        .unwrap_or_default();
    seen.insert(tour_id);
    let _ = SEEN_GUIDED_TOURS_STORAGE_KEY.write(&storage, &seen);
}

/// Place beside the visible page title, like title help.
#[component]
pub(crate) fn GuidedTourButton(
    tour: GuidedTour,
    #[prop(optional)] anchor: Option<GuidedTourAnchor>,
) -> impl IntoView {
    let i18n = use_i18n();
    let control = GuidedTourControl::new(tour);
    view! {
        <button
            type="button"
            class="ui-page-title-help-trigger"
            data-tour=anchor.map(GuidedTourAnchor::value)
            aria-label=move || t_string!(i18n, guided_tour.start)
            on:click=move |_| control.start()
        >
            <GuidedTourIcon control />
        </button>
        <GuidedTourOverlay control />
    }
}

/// Place inside the trigger that starts `control`.
#[component]
pub(crate) fn GuidedTourIcon(control: GuidedTourControl) -> impl IntoView {
    view! {
        <span class="ui-guided-tour-icon">
            <LucideIcon icon=icondata::LuCircleHelp size=16 />
            <GuidedTourUnseenMark shown=Signal::derive(move || control.unseen()) />
        </span>
    }
}

/// Marks its positioned parent as leading to a tour not started yet.
#[component]
pub(crate) fn GuidedTourUnseenMark(#[prop(into)] shown: Signal<bool>) -> impl IntoView {
    view! {
        <span
            class="ui-guided-tour-unseen"
            class:ui-guided-tour-unseen-hidden=move || !shown.get()
            aria-hidden="true"
        ></span>
    }
}

#[component]
pub(crate) fn GuidedTourOverlay(control: GuidedTourControl) -> impl IntoView {
    view! {
        <Show when=move || control.active.get()>
            <GuidedTourDialog
                tour=control.tour.get_untracked()
                on_close=Callback::new(move |()| control.active.set(false))
            />
        </Show>
    }
}

#[component]
fn GuidedTourDialog(tour: GuidedTour, on_close: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let steps = StoredValue::new((tour.localize_steps)(i18n.get_locale_untracked()));
    let step_count = steps.with_value(Vec::len);
    let step_index = RwSignal::new(0_usize);
    let step_anchor = move || {
        steps.with_value(|steps| {
            steps
                .get(step_index.get_untracked())
                .and_then(|step| step.anchor)
        })
    };
    let layout = RwSignal::new(measure_guided_tour_layout(step_anchor()));
    let measure = move || layout.set(measure_guided_tour_layout(step_anchor()));
    let dialog = NodeRef::<html::Dialog>::new();
    let title_id = format!("guided-tour-{}-title", tour.id);
    let body_id = format!("guided-tour-{}-body", tour.id);
    Effect::new(move |_| {
        if let Some(dialog) = dialog.get()
            && !dialog.open()
        {
            let _ = dialog.show_modal();
        }
    });
    let _ = use_event_listener(window(), leptos::ev::resize, move |_| measure());
    let close = move || {
        if let Some(dialog) = dialog.get_untracked() {
            dialog.close();
        }
    };
    let last_step = Memo::new(move |_| step_index.get() + 1 >= step_count);
    let select_step = move |index| {
        step_index.set(index);
        measure();
    };
    let previous = move || select_step(step_index.get_untracked().saturating_sub(1));
    let next = move || {
        if last_step.get_untracked() {
            close();
        } else {
            select_step(step_index.get_untracked() + 1);
        }
    };
    let step_text = move |text: fn(&GuidedTourStep) -> &str| {
        steps.with_value(|steps| {
            steps
                .get(step_index.get())
                .map_or_default(|step| text(step).to_owned())
        })
    };

    view! {
        <Portal>
            <dialog
                node_ref=dialog
                class="ui-guided-tour"
                aria-labelledby=title_id.clone()
                aria-describedby=body_id.clone()
                on:close=move |_| on_close.run(())
                on:keydown=move |event| {
                    match event.key().as_str() {
                        "ArrowRight" => {
                            event.prevent_default();
                            next();
                        }
                        "ArrowLeft" => {
                            event.prevent_default();
                            previous();
                        }
                        _ => {}
                    }
                }
            >
                <div
                    class="ui-guided-tour-spotlight"
                    style=move || spotlight_style(layout.get())
                    aria-hidden="true"
                ></div>
                <section
                    class="ui-guided-tour-card"
                    style=move || card_style(layout.get())
                    aria-live="polite"
                >
                    <header class="ui-guided-tour-header">
                        <span class="ui-guided-tour-progress">
                            {move || {
                                t_string!(
                                    i18n, guided_tour.progress, current = step_index.get() + 1, total = step_count
                                )
                            }}
                        </span>
                        <IconButton
                            compact=true
                            aria_label_signal=Signal::derive(move || {
                                t_string!(i18n, common.close).to_owned()
                            })
                            on_click=Callback::new(move |()| close())
                        >
                            <LucideIcon icon=icondata::LuX size=18 />
                        </IconButton>
                    </header>
                    <h2 id=title_id.clone() class="ui-guided-tour-title">
                        {move || step_text(|step| step.title.as_str())}
                    </h2>
                    <p id=body_id.clone() class="ui-guided-tour-body">
                        {move || step_text(|step| step.body.as_str())}
                    </p>
                    <footer class="ui-guided-tour-actions">
                        <IconButton
                            aria_label_signal=Signal::derive(move || {
                                t_string!(i18n, guided_tour.previous).to_owned()
                            })
                            disabled=Signal::derive(move || step_index.get() == 0)
                            on_click=Callback::new(move |()| previous())
                        >
                            <LucideIcon icon=icondata::LuArrowLeft size=20 />
                        </IconButton>
                        <IconButton
                            variant=IconButtonVariant::Primary
                            autofocus=true
                            aria_label_signal=Signal::derive(move || {
                                if last_step.get() {
                                    t_string!(i18n, guided_tour.finish).to_owned()
                                } else {
                                    t_string!(i18n, guided_tour.next).to_owned()
                                }
                            })
                            on_click=Callback::new(move |()| next())
                        >
                            {move || {
                                let icon = if last_step.get() {
                                    icondata::LuCheck
                                } else {
                                    icondata::LuArrowRight
                                };
                                view! { <LucideIcon icon size=20 /> }
                            }}
                        </IconButton>
                    </footer>
                </section>
            </dialog>
        </Portal>
    }
}

fn measure_guided_tour_layout(anchor: Option<GuidedTourAnchor>) -> GuidedTourLayout {
    let document = document();
    let viewport = document.document_element().map_or(
        GuidedTourViewport {
            width_px: 0.0,
            height_px: 0.0,
        },
        |root| GuidedTourViewport {
            width_px: f64::from(root.client_width()),
            height_px: f64::from(root.client_height()),
        },
    );
    let target = anchor
        .and_then(|anchor| first_rendered_anchor(&document, anchor))
        .map(|element| {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
            element.scroll_into_view_with_scroll_into_view_options(&options);
            let rect = element.get_bounding_client_rect();
            GuidedTourRect {
                left_px: rect.left(),
                top_px: rect.top(),
                width_px: rect.width(),
                height_px: rect.height(),
            }
        });
    guided_tour_layout(target, viewport)
}

fn first_rendered_anchor(
    document: &web_sys::Document,
    anchor: GuidedTourAnchor,
) -> Option<web_sys::Element> {
    let elements = document.query_selector_all(&anchor.selector()).ok()?;
    (0..elements.length())
        .filter_map(|index| elements.item(index)?.dyn_into::<web_sys::Element>().ok())
        .find(|element| {
            let rect = element.get_bounding_client_rect();
            rect.width() > 0.0 && rect.height() > 0.0
        })
}

/// A zero-size spotlight lets its shadow dim the whole viewport.
fn spotlight_style(layout: GuidedTourLayout) -> String {
    layout.spotlight.map_or_else(
        || {
            format!(
                "left:{}px;top:50%;width:0;height:0",
                layout.card_left_px + layout.card_width_px / 2.0
            )
        },
        |spotlight| {
            format!(
                "left:{}px;top:{}px;width:{}px;height:{}px",
                spotlight.left_px, spotlight.top_px, spotlight.width_px, spotlight.height_px
            )
        },
    )
}

fn card_style(layout: GuidedTourLayout) -> String {
    let horizontal = format!(
        "left:{}px;width:{}px",
        layout.card_left_px, layout.card_width_px
    );
    match layout.card_edge {
        GuidedTourCardEdge::Top {
            top_px,
            height_px_max,
        } => format!("{horizontal};top:{top_px}px;max-height:{height_px_max}px"),
        GuidedTourCardEdge::Bottom {
            bottom_px,
            height_px_max,
        } => format!("{horizontal};bottom:{bottom_px}px;max-height:{height_px_max}px"),
        GuidedTourCardEdge::Centered { height_px_max } => {
            format!("{horizontal};top:50%;transform:translateY(-50%);max-height:{height_px_max}px")
        }
    }
}
