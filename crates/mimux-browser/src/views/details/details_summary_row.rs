//! Home's Details row, counting what the agents' and apps' feeds know.

use leptos::prelude::*;
use mimux_i18n::use_i18n;

use super::{
    app_items_feed::{AppItemsContext, AppItemsFeed},
    details_groups::{DetailsSource, details_row_state},
    details_row::{DetailsRow, DetailsRowText},
};
use crate::views::agents::agents_feed::{AgentsContext, AgentsFeed};

#[component]
pub(crate) fn DetailsSummaryRow(on_open: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let agents = expect_context::<AgentsContext>();
    let agents_feed = agents.feed();
    let apps = expect_context::<AppItemsContext>();
    let apps_feed = apps.feed();
    let summaries = apps.summaries();
    let state = Memo::new(move |_| {
        let agents = match agents.counts() {
            Some(counts) => DetailsSource::Known(counts),
            None if agents_feed.with(|feed| matches!(feed, AgentsFeed::Unavailable)) => {
                DetailsSource::Unavailable
            }
            None => DetailsSource::Loading,
        };
        summaries.with(|summaries| {
            let apps = match summaries.as_deref() {
                Some([]) => DetailsSource::Unavailable,
                Some(summaries) => DetailsSource::Known(summaries),
                None if apps_feed.with(|feed| matches!(feed, AppItemsFeed::Unavailable)) => {
                    DetailsSource::Unavailable
                }
                None => DetailsSource::Loading,
            };
            details_row_state(agents, apps)
        })
    });
    let text = Signal::derive(move || DetailsRowText::new(i18n.get_locale(), &state.get()));
    view! { <DetailsRow text on_open /> }
}
