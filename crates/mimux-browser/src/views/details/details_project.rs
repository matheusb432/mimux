//! A Home project heading and its visible activity.

use leptos::{ev, html, prelude::*};
use leptos_i18n::t_string;
use leptos_use_event_listener::use_event_listener;
use mimux_i18n::use_i18n;

use crate::{
    shared::{
        haptic_feedback::use_haptic_feedback,
        ui::{
            chevron::Chevron,
            guided_tour::GuidedTourAnchor,
            icon_button::{IconButton, IconButtonTone},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            skeleton::{Skeleton, SkeletonShape},
        },
    },
    views::profiles::project_gesture::{Motion, ProjectGesture, Release},
};

pub(crate) const PROJECT_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("home-project");

/// How a part of a project's line reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DetailsSummaryTone {
    Plain,
    /// Something needs the user.
    Warning,
    /// An agent's turn failed.
    Danger,
}

impl DetailsSummaryTone {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// One part of a project's line, such as "atlas-2 wants permission" or "1 working".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsSummarySegment {
    pub(crate) text: String,
    pub(crate) tone: DetailsSummaryTone,
}

#[component]
pub(crate) fn DetailsProject(
    /// The project's mark, or Other's.
    mark: ViewFn,
    #[prop(into)] name: Signal<String>,
    #[prop(into)] summary: Signal<Vec<DetailsSummarySegment>>,
    #[prop(into)] needs_you: Signal<usize>,
    #[prop(into)] has_entries: Signal<bool>,
    #[prop(optional_no_strip)] on_open: Option<Callback<()>>,
    #[prop(optional_no_strip)] on_remove: Option<Callback<()>>,
    #[prop(into)] pending: Signal<bool>,
    #[prop(optional_no_strip)] session_name: Option<String>,
    #[prop(optional)] status: ViewFn,
    /// The project's entries.
    children: ChildrenFn,
) -> impl IntoView {
    let heading = ViewFn::from(move || {
        view! {
            {mark.run()}
            <span class="details-project-text">
                <span class="details-project-name">{name}</span>
                <Show when=move || summary.with(|summary| !summary.is_empty())>
                    <span class="details-project-summary">
                        {move || {
                            summary
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(index, segment)| {
                                    view! {
                                        {(index > 0).then_some(" · ")}
                                        <span data-tone=segment.tone.as_str()>{segment.text}</span>
                                    }
                                })
                                .collect_view()
                        }}
                    </span>
                </Show>
            </span>
            <Show when=move || { needs_you.get() > 0 }>
                <span class="details-project-count">{move || needs_you.get()}</span>
            </Show>
            {status.run()}
        }
    });
    view! {
        <section class="details-project" data-has-entries=move || has_entries.get().to_string()>
            {if let Some(on_open) = on_open {
                view! {
                    <ProjectHeading name on_remove pending>
                        <ListRow
                            on_click=on_open
                            test_id=mimux_ui_contracts::test_ids::SESSION_BUTTON.value()
                            data_tab_name=session_name.unwrap_or_default()
                            attr:data-tour=PROJECT_ANCHOR.value()
                        >
                            {heading.run()}
                            <Chevron />
                        </ListRow>
                    </ProjectHeading>
                }
                    .into_any()
            } else {
                view! { <div class="details-project-heading">{heading.run()}</div> }.into_any()
            }}
            <Show when=move || has_entries.get()>
                <div class="details-project-entries">{children()}</div>
            </Show>
        </section>
    }
}

#[component]
fn ProjectHeading(
    name: Signal<String>,
    #[prop(optional_no_strip)] on_remove: Option<Callback<()>>,
    pending: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let Some(on_remove) = on_remove else {
        return children();
    };
    let i18n = use_i18n();
    let row = NodeRef::<html::Div>::new();
    let surface = NodeRef::<html::Div>::new();
    use_heading_swipe(row, surface, pending, on_remove);
    view! {
        <div node_ref=row class="details-project-swipe">
            <div node_ref=surface class="details-project-surface">
                <div class="details-project-action" aria-hidden="true">
                    <LucideIcon icon=icondata::LuMinus />
                    {move || t_string!(i18n, profile_projects.remove)}
                </div>
                {children()}
                <IconButton
                    tone=IconButtonTone::Danger
                    aria_label_signal=Signal::derive(move || {
                        t_string!(
                            i18n,
                            profile_projects.remove_from_profile,
                            project_name = name.get()
                        )
                    })
                    disabled=pending
                    on_click=on_remove
                >
                    <LucideIcon icon=icondata::LuMinus size=18 />
                </IconButton>
            </div>
        </div>
    }
    .into_any()
}

fn use_heading_swipe(
    row: NodeRef<html::Div>,
    surface: NodeRef<html::Div>,
    pending: Signal<bool>,
    on_remove: Callback<()>,
) {
    let haptics = use_haptic_feedback();
    let active = StoredValue::new(None::<ProjectGesture>);
    let current = move |event: &web_sys::PointerEvent| {
        active
            .get_value()
            .filter(|gesture| gesture.pointer_id == event.pointer_id())
    };
    let _ = use_event_listener(row, ev::pointerdown, move |event| {
        if event.button() != 0
            || !event.is_primary()
            || active.get_value().is_some()
            || pending.get_untracked()
        {
            return;
        }
        let Some(element) = row.get_untracked() else {
            return;
        };
        let bounds = element.get_bounding_client_rect();
        active.set_value(Some(ProjectGesture::new(
            event.pointer_id(),
            (f64::from(event.client_x()), f64::from(event.client_y())),
            (bounds.width(), bounds.height()),
            0.0,
        )));
    });
    let _ = use_event_listener(row, ev::pointermove, move |event| {
        let Some(mut gesture) = current(&event) else {
            return;
        };
        if gesture.motion == Motion::Scroll {
            return;
        }
        let previous = gesture;
        let crossed = gesture.move_to(f64::from(event.client_x()), f64::from(event.client_y()));
        active.set_value(Some(gesture));
        // A drag ends on the parent so releasing cannot click either button.
        // Native vertical scrolling can still cancel the pointer.
        if previous.motion == Motion::Press
            && gesture.motion != Motion::Press
            && let Some(element) = row.get_untracked()
        {
            let _ = element.set_pointer_capture(event.pointer_id());
        }
        if gesture.motion != Motion::Swipe
            || (gesture.offset - previous.offset).abs() < f64::EPSILON
        {
            return;
        }
        let Some(surface) = surface.get_untracked() else {
            return;
        };
        if previous.offset >= 0.0 {
            let _ = surface.set_attribute("data-swiping", "");
        }
        // A drag owns this transform until release. Keep the per-sample write out of
        // the reactive graph and avoid waiting for another animation frame.
        let _ = web_sys::HtmlElement::style(&surface).set_property(
            "transform",
            &format!("translate3d({}px,0,0)", gesture.offset),
        );
        if gesture.armed() != previous.armed() {
            let _ = surface.toggle_attribute_with_force("data-armed", gesture.armed());
        }
        if crossed {
            haptics.tap();
        }
    });
    let finish = move |event: &web_sys::PointerEvent| {
        let gesture = current(event)?;
        active.set_value(None);
        if gesture.motion == Motion::Swipe
            && let Some(surface) = surface.get_untracked()
        {
            let _ = surface.remove_attribute("data-swiping");
            let _ = surface.remove_attribute("data-armed");
            let _ = web_sys::HtmlElement::style(&surface).remove_property("transform");
        }
        Some(gesture.release())
    };
    let _ = use_event_listener(row, ev::pointerup, move |event| {
        if finish(&event) == Some(Release::Commit) && !pending.get_untracked() {
            on_remove.run(());
        }
    });
    let cancel = move |event: web_sys::PointerEvent| {
        finish(&event);
    };
    let _ = use_event_listener(row, ev::pointercancel, cancel);
    let _ = use_event_listener(row, ev::pointerleave, cancel);
    let _ = use_event_listener(row, ev::lostpointercapture, move |event| {
        if event.target() == event.current_target() {
            cancel(event);
        }
    });
}

/// Stands for `count` idle projects while the profile's projects load, with their rows' geometry.
#[component]
pub(crate) fn DetailsProjectPlaceholders(count: usize) -> impl IntoView {
    const NAME_WIDTHS: [&str; 4] = ["6.5rem", "5rem", "7.5rem", "4.5rem"];
    view! {
        <div class="details-list" aria-busy="true">
            {NAME_WIDTHS
                .into_iter()
                .cycle()
                .take(count)
                .map(|width| {
                    view! {
                        <section class="details-project" data-has-entries="false">
                            <div class="details-project-heading">
                                <Skeleton shape=SkeletonShape::Tile />
                                <span class="details-project-text">
                                    <span class="details-project-name">
                                        <Skeleton width />
                                    </span>
                                </span>
                            </div>
                        </section>
                    }
                })
                .collect_view()}
        </div>
    }
}
