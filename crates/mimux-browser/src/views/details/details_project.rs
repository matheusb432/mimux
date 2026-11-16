//! A Home project heading and its visible activity.

use leptos::prelude::*;

use crate::shared::ui::{
    chevron::Chevron,
    guided_tour::GuidedTourAnchor,
    list_row::ListRow,
    skeleton::{Skeleton, SkeletonShape},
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
                    <ListRow
                        on_click=on_open
                        test_id=mimux_ui_contracts::test_ids::SESSION_BUTTON.value()
                        data_tab_name=session_name.unwrap_or_default()
                        attr:data-tour=PROJECT_ANCHOR.value()
                    >
                        {heading.run()}
                        <Chevron />
                    </ListRow>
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
