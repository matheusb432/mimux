//! The search over every closed thread the box holds, which the Details screen's Closed list runs
//! as the owner types, a page at a time.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use leptos_use_fn_debounce_throttle::use_debounce_fn;
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::agents::{
    AGENT_THREAD_SEARCH_WORDS_MAX, AgentThreadListing, AgentThreadSearch, AgentThreadSearchError,
};

use super::api::threads::{ClosedThreadsFound, search_closed_threads};
use crate::shared::grpc::report_request_error;

/// Waits for typing to pause before a search goes to the box.
const CLOSED_SEARCH_DEBOUNCE_MS: f64 = 250.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ClosedSearchResults {
    /// The query names no word, so the list shows the newest closed threads.
    #[default]
    Idle,
    Searching,
    Found {
        listings: Vec<AgentThreadListing>,
        next_page_token: Option<String>,
        loading_more: bool,
    },
    Failed(String),
}

#[derive(Clone, Copy)]
pub(crate) struct ClosedThreadSearch {
    pub(crate) query: RwSignal<String>,
    pub(crate) results: ReadSignal<ClosedSearchResults>,
    /// Reads the page after the last one found.
    pub(crate) more: Callback<()>,
}

/// One search at a time: each new query, and each page, answers only the search that asked.
pub(crate) fn use_closed_thread_search() -> ClosedThreadSearch {
    let client = expect_context::<MimuxClient>();
    let i18n = use_i18n();
    let query = RwSignal::new(String::new());
    let (results, set_results) = signal(ClosedSearchResults::Idle);
    let generation = StoredValue::new(0_u64);
    let searched = StoredValue::new(String::new());
    let fetch = move |text: String, page_token: Option<String>| {
        let client = client.clone();
        let asked = generation.get_value();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let continued = page_token.is_some();
            let found = search_closed_threads(&client, text, page_token).await;
            if generation.try_get_value() != Some(asked) {
                return;
            }
            let next = match found {
                Ok(page) => with_page(results.get_untracked(), continued, page),
                Err(error) => ClosedSearchResults::Failed(report_request_error(
                    "searching closed agent threads failed",
                    locale,
                    &error,
                    |locale, _| td_string!(locale, details.closed_search_failed).to_owned(),
                )),
            };
            let _ = set_results.try_set(next);
        });
    };
    let start = {
        let fetch = fetch.clone();
        use_debounce_fn(
            move || {
                let text = query.get_untracked();
                if searched.get_value() == text {
                    return;
                }
                searched.set_value(text.clone());
                generation.update_value(|generation| *generation += 1);
                let locale = i18n.get_locale_untracked();
                match AgentThreadSearch::parse(&text) {
                    Ok(None) => set_results.set(ClosedSearchResults::Idle),
                    Ok(Some(_)) => {
                        set_results.set(ClosedSearchResults::Searching);
                        fetch(text, None);
                    }
                    Err(AgentThreadSearchError::TooLong | AgentThreadSearchError::TooManyWords) => {
                        set_results.set(ClosedSearchResults::Failed(
                            td_string!(
                                locale,
                                details.closed_search_words,
                                words = AGENT_THREAD_SEARCH_WORDS_MAX
                            )
                            .to_string(),
                        ));
                    }
                }
            },
            CLOSED_SEARCH_DEBOUNCE_MS,
        )
    };
    Effect::new(move |_| {
        query.track();
        start();
    });
    let more = Callback::new(move |()| {
        let Some((reading, token)) = reading_more(results.get_untracked()) else {
            return;
        };
        set_results.set(reading);
        fetch(searched.get_value(), Some(token));
    });
    ClosedThreadSearch {
        query,
        results,
        more,
    }
}

/// The results once `page` landed: a page after the first adds to the rows found so far, and a
/// first page replaces them.
fn with_page(
    shown: ClosedSearchResults,
    continued: bool,
    page: ClosedThreadsFound,
) -> ClosedSearchResults {
    let mut listings = match shown {
        ClosedSearchResults::Found { listings, .. } if continued => listings,
        _ => Vec::new(),
    };
    listings.extend(page.listings);
    ClosedSearchResults::Found {
        listings,
        next_page_token: page.next_page_token,
        loading_more: false,
    }
}

/// The results while the page after `shown`'s is on its way, and that page's token; `None`
/// without a next page or while one is on its way.
fn reading_more(shown: ClosedSearchResults) -> Option<(ClosedSearchResults, String)> {
    let ClosedSearchResults::Found {
        listings,
        next_page_token: Some(token),
        loading_more: false,
    } = shown
    else {
        return None;
    };
    Some((
        ClosedSearchResults::Found {
            listings,
            next_page_token: Some(token.clone()),
            loading_more: true,
        },
        token,
    ))
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentHostName,
            AgentOwnerEpoch, AgentSubagents, AgentTaskIds, AgentThread, AgentThreadKey,
            AgentThreadReviewState, AgentThreadVersion, AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn closed(name: &str) -> AgentThreadListing {
        let at = AgentTime::from_unix_micros(1);
        AgentThreadListing {
            thread: AgentThread {
                key: AgentThreadKey {
                    harness: AgentHarness::ClaudeCode,
                    conversation: AgentConversationId::try_new(name.to_owned()).unwrap(),
                },
                owner: AgentHostName::try_new("rig".to_owned()).unwrap(),
                version: AgentThreadVersion {
                    owner_epoch: AgentOwnerEpoch::new(1),
                    activity_revision: AgentActivityRevision::new(1),
                },
                session: SessionName::try_new(name.to_owned()).ok(),
                pane: TerminalPaneId::new(1),
                working_directory: None,
                claude_home: None,
                title: None,
                tasks: AgentTaskIds::default(),
                activity: AgentActivity::Done(None),
                typed_answer: None,
                turn_started_at: None,
                activity_changed_at: at,
                reported_at: at,
                context: None,
                context_tokens: None,
                subagents: AgentSubagents::default(),
                first_seen_at: at,
                ended: None,
            },
            state: AgentThreadReviewState::Closed { at },
            stale: false,
        }
    }

    fn page(names: &[&str], next_page_token: Option<&str>) -> ClosedThreadsFound {
        ClosedThreadsFound {
            listings: names.iter().map(|name| closed(name)).collect(),
            next_page_token: next_page_token.map(str::to_owned),
        }
    }

    fn names(results: &ClosedSearchResults) -> Vec<String> {
        match results {
            ClosedSearchResults::Found { listings, .. } => listings
                .iter()
                .map(|listing| listing.thread.key.conversation.to_string())
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_next_page_adds_to_the_rows_found_and_a_first_page_replaces_them() {
        let first = with_page(
            ClosedSearchResults::Searching,
            false,
            page(&["a", "b"], Some("2")),
        );
        assert_eq!(names(&first), ["a", "b"]);
        let (reading, token) = reading_more(first).unwrap();
        assert_eq!(token, "2");
        assert!(matches!(
            reading,
            ClosedSearchResults::Found {
                loading_more: true,
                ..
            }
        ));
        assert_eq!(reading_more(reading.clone()), None, "one page at a time");

        let more = with_page(reading.clone(), true, page(&["c"], None));
        assert_eq!(names(&more), ["a", "b", "c"]);
        assert_eq!(reading_more(more), None, "the last page offers no more");
        assert_eq!(names(&with_page(reading, false, page(&["d"], None))), ["d"]);
    }
}
