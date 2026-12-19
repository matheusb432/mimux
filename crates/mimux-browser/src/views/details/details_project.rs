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
    let active = use_heading_swipe(row, pending, on_remove);
    let offset = Memo::new(move |_| active.get().map_or(0.0, |gesture| gesture.offset));
    let armed = Memo::new(move |_| active.get().is_some_and(ProjectGesture::armed));
    view! {
        <div
            node_ref=row
            class="details-project-swipe"
            data-swiping=move || (offset.get() < 0.0).then_some("true")
            data-armed=move || armed.get().then_some("true")
        >
            <div
                class="details-project-surface"
                style:transform=move || {
                    let x = offset.get();
                    (x < 0.0).then(|| format!("translateX({x}px)"))
                }
            >
                <div class="details-project-action" aria-hidden="true">
                    <LucideIcon icon=icondata::LuTrash2 />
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
                    <LucideIcon icon=icondata::LuX size=16 />
                </IconButton>
            </div>
        </div>
    }
    .into_any()
}

fn use_heading_swipe(
    row: NodeRef<html::Div>,
    pending: Signal<bool>,
    on_remove: Callback<()>,
) -> ReadSignal<Option<ProjectGesture>> {
    let haptics = use_haptic_feedback();
    let (active, set_active) = signal(None::<ProjectGesture>);
    let current = move |event: &web_sys::PointerEvent| {
        active
            .get_untracked()
            .filter(|gesture| gesture.pointer_id == event.pointer_id())
    };
    let _ = use_event_listener(row, ev::pointerdown, move |event| {
        if event.button() != 0
            || !event.is_primary()
            || active.get_untracked().is_some()
            || pending.get_untracked()
        {
            return;
        }
        let Some(element) = row.get_untracked() else {
            return;
        };
        let bounds = element.get_bounding_client_rect();
        set_active.set(Some(ProjectGesture::new(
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
        let pressed = gesture.motion == Motion::Press;
        if gesture.move_to(f64::from(event.client_x()), f64::from(event.client_y())) {
            haptics.tap();
        }
        // A drag ends on the parent so releasing cannot click either button.
        // Native vertical scrolling can still cancel the pointer.
        if pressed
            && gesture.motion != Motion::Press
            && let Some(element) = row.get_untracked()
        {
            let _ = element.set_pointer_capture(event.pointer_id());
        }
        set_active.set(Some(gesture));
    });
    let _ = use_event_listener(row, ev::pointerup, move |event| {
        let Some(gesture) = current(&event) else {
            return;
        };
        set_active.set(None);
        if gesture.release() == Release::Commit && !pending.get_untracked() {
            on_remove.run(());
        }
    });
    let cancel = move |event: web_sys::PointerEvent| {
        if current(&event).is_some() {
            set_active.set(None);
        }
    };
    let _ = use_event_listener(row, ev::pointercancel, cancel);
    let _ = use_event_listener(row, ev::pointerleave, cancel);
    let _ = use_event_listener(row, ev::lostpointercapture, move |event| {
        if event.target() == event.current_target() {
            cancel(event);
        }
    });
    active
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
