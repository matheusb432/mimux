//! Home's first row, after the MUX-0312 "Summary row on top" pick: how many agents need the owner,
//! are working, and are done, leading to the Agents screen.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use super::agents_feed::{AgentCounts, AgentsContext, AgentsFeed};
use crate::shared::ui::{chevron::Chevron, list_row::ListRow, lucide_icon::LucideIcon};

#[component]
pub(crate) fn AgentsSummaryRow(on_open: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let agents = expect_context::<AgentsContext>();
    let feed = agents.feed();
    let summary = move || {
        let locale = i18n.get_locale();
        match agents.counts() {
            Some(counts) => counts_text(locale, counts),
            None if feed.with(|feed| matches!(feed, AgentsFeed::Unavailable)) => {
                td_string!(locale, agents.summary_unavailable).to_owned()
            }
            None => td_string!(locale, agents.summary_loading).to_owned(),
        }
    };
    view! {
        <div class="agents-summary">
            <ListRow on_click=on_open>
                <span
                    class="agents-summary-icon"
                    data-needs-owner=move || agents.needs_owner().to_string()
                >
                    <LucideIcon icon=icondata::LuBot size=18 />
                </span>
                <span class="agents-summary-text">
                    <span class="agents-summary-title">{t_string!(i18n, agents.title)}</span>
                    <span
                        class="agents-summary-counts"
                        data-needs-owner=move || agents.needs_owner().to_string()
                    >
                        {summary}
                    </span>
                </span>
                <Chevron />
            </ListRow>
        </div>
    }
}

/// Such as `2 need you · 3 working`, omitting empty groups.
fn counts_text(locale: Locale, counts: AgentCounts) -> String {
    if counts.total() == 0 {
        return td_string!(locale, agents.summary_none).to_owned();
    }
    let groups = [
        (
            counts.needs_owner,
            td_string!(
                locale,
                agents.summary_needs_owner,
                count = counts.needs_owner
            ),
        ),
        (
            counts.working,
            td_string!(locale, agents.summary_working, count = counts.working),
        ),
        (
            counts.done,
            td_string!(locale, agents.summary_done, count = counts.done),
        ),
    ];
    groups
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_only_groups_with_agents() {
        let counts = AgentCounts {
            needs_owner: 2,
            working: 0,
            done: 3,
        };
        assert_eq!(counts_text(Locale::en, counts), "2 need you · 3 done");
        assert_eq!(
            counts_text(Locale::en, AgentCounts::default()),
            "None running"
        );
    }
}
