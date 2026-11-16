//! An app item beside its project's agents, opening the item's link.

use leptos::prelude::*;
use mimux_models::apps::items::{AppIcon, AppItemState};

use crate::{
    shared::ui::{guided_tour::GuidedTourAnchor, list_row::ListRow, lucide_icon::LucideIcon},
    views::{
        agents::activity_since::{ActivitySince, ActivitySinceTone},
        apps::app_mark::AppMark,
    },
};

pub(crate) const ITEM_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("details-item");

#[component]
pub(crate) fn AppItemRow(
    #[prop(into)] icon: Signal<Option<AppIcon>>,
    title: String,
    detail: String,
    state: AppItemState,
    /// Such as "waiting 18m"; `None` when the app gave no time.
    #[prop(into)]
    since: Signal<Option<String>>,
    on_open: Callback<()>,
) -> impl IntoView {
    let state_name = match state {
        AppItemState::NeedsYou => "needs-you",
        AppItemState::Working => "working",
        AppItemState::Done => "done",
    };
    view! {
        <div class="app-item-row" data-state=state_name data-tour=ITEM_ANCHOR.value()>
            <ListRow on_click=on_open>
                <AppItemRowLeading state />
                <span class="app-item-row-main">
                    <span class="app-item-row-title">
                        <AppMark icon size=14 />
                        <span class="app-item-row-name">{title}</span>
                    </span>
                    {(!detail.is_empty())
                        .then(|| view! { <span class="app-item-row-detail">{detail}</span> })}
                </span>
                {move || {
                    since
                        .get()
                        .map(|text| {
                            view! {
                                <ActivitySince tone=ActivitySinceTone::from_item(state) text />
                            }
                        })
                }}
            </ListRow>
        </div>
    }
}

/// A done item's check, or the state's dot.
#[component]
fn AppItemRowLeading(state: AppItemState) -> impl IntoView {
    match state {
        AppItemState::Done => view! {
            <span class="app-item-row-done" aria-hidden="true">
                <LucideIcon icon=icondata::LuCheck size=14 />
            </span>
        }
        .into_any(),
        AppItemState::NeedsYou | AppItemState::Working => {
            view! { <span class="app-item-row-dot" aria-hidden="true"></span> }.into_any()
        }
    }
}
