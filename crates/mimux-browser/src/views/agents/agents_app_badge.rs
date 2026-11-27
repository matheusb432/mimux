//! The app's icon badge, which counts the agents waiting on their owner.

use leptos::prelude::*;
use mimux_models::agents::thread_zones::AgentThreadCounts;

use super::agents_feed::AgentsContext;
use crate::shared::app_badge::{AppBadge, show_app_badge};

/// Keeps the app's icon badge at the number of agents that need their owner.
pub(crate) fn follow_agents_with_app_badge() {
    let agents = expect_context::<AgentsContext>();
    let badge = Memo::new(move |_| app_badge_for(agents.counts()));
    Effect::new(move |_| {
        if let Some(badge) = badge.get() {
            show_app_badge(badge);
        }
    });
}

/// Unknown agents keep the badge as it was, so a reconnect does not clear it.
fn app_badge_for(counts: Option<AgentThreadCounts>) -> Option<AppBadge> {
    counts.map(|counts| AppBadge::from_count(counts.needs_owner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_agents_leave_the_badge_unchanged() {
        assert_eq!(app_badge_for(None), None);
    }

    #[test]
    fn the_badge_counts_only_agents_that_need_their_owner() {
        let counts = AgentThreadCounts {
            needs_owner: 0,
            to_review: 3,
            working: 2,
        };

        assert_eq!(app_badge_for(Some(counts)), Some(AppBadge::Cleared));
    }
}
