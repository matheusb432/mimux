use std::collections::{HashMap, HashSet};

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::agents::{
    AgentKey, AgentTime,
    thread_zones::{LocalReview, LocalReviews},
};

use super::{
    agent_thread_row::ThreadReviewActions,
    agent_threads::{ListedThread, ThreadReviewChoice, list_threads},
    agents_feed::AgentsFeed,
    api::threads::{ThreadRequestError, review_thread},
};
use crate::shared::grpc::report_request_error;

pub(crate) fn use_threads(
    feed: ReadSignal<AgentsFeed>,
    now: ReadSignal<AgentTime>,
) -> (Memo<Vec<ListedThread>>, ThreadReviewActions) {
    let reviews = RwSignal::new(LocalReviews::default());
    Effect::new(move |_| {
        feed.with(|feed| {
            if let AgentsFeed::Known { snapshot, history } = feed {
                reviews.update(|reviews| reviews.settle(history.as_ref(), snapshot));
            }
        });
    });
    let threads = Memo::new(move |_| {
        feed.with(|feed| match feed {
            AgentsFeed::Known { snapshot, history } => {
                reviews.with(|reviews| list_threads(snapshot, history.as_ref(), reviews))
            }
            _ => Vec::new(),
        })
    });
    let pending = RwSignal::new(HashSet::new());
    let errors = RwSignal::new(HashMap::<AgentKey, String>::new());
    Effect::new(move |_| {
        threads.with(|threads| {
            errors.update(|errors| {
                errors.retain(|key, _| threads.iter().any(|thread| thread.key() == *key));
            });
        });
    });
    let client = expect_context::<MimuxClient>();
    let i18n = use_i18n();
    let review = Callback::new(move |(key, choice): (AgentKey, ThreadReviewChoice)| {
        if !pending
            .try_update(|pending| pending.insert(key.clone()))
            .unwrap_or(false)
        {
            return;
        }
        errors.update(|errors| {
            errors.remove(&key);
        });
        let client = client.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result = review_thread(&client, &key.thread, choice).await;
            if pending.try_update(|pending| pending.remove(&key)).is_none() {
                return;
            }
            match result {
                Ok(()) => {
                    let review = match choice {
                        ThreadReviewChoice::Close { revision } => LocalReview::Closed {
                            revision,
                            at: now.get_untracked(),
                        },
                        ThreadReviewChoice::Reopen => LocalReview::Reopened,
                    };
                    reviews.update(|reviews| reviews.record(key.thread, review));
                }
                Err(error) => {
                    let message = thread_error_message(locale, &error);
                    errors.write().insert(key, message);
                }
            }
        });
    });
    (
        threads,
        ThreadReviewActions {
            pending: pending.into(),
            errors: errors.into(),
            review,
        },
    )
}

pub(super) fn thread_error_message(locale: Locale, error: &ThreadRequestError) -> String {
    match error {
        ThreadRequestError::Missing => td_string!(locale, agents.thread_missing).to_owned(),
        ThreadRequestError::Refused => td_string!(locale, agents.thread_refused).to_owned(),
        ThreadRequestError::Request(error) => report_request_error(
            "changing an agent thread failed",
            locale,
            error,
            |locale, _| td_string!(locale, agents.thread_failed).to_owned(),
        ),
    }
}
