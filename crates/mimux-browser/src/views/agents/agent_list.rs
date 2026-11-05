//! What a screen that lists agents needs beyond each row: rows that follow their agent through the
//! feed, a clock for their elapsed times, answering, and hosts that are reconnecting.

use std::{collections::HashSet, time::Duration};

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_i18n::td_string;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    RemoteHostTime,
    agents::{AgentActivityRevision, AgentAnswer, AgentKey, AgentTime},
};
use mimux_wire::agents::AgentAnswerRequest;
use num_traits::ToPrimitive as _;

use super::{
    agent_row::{AgentRow, AgentRowActions, ListedAgent},
    agents_feed::AgentsFeed,
    api::answer_agent::{AnswerAgentError, answer_agent},
};
use crate::shared::{
    grpc::report_request_error, toast::toast_context::ToastContext, ui::lucide_icon::LucideIcon,
};

/// How often elapsed times advance while a list shows.
const CLOCK_TICK_SECONDS: u64 = 15;

/// The row of the agent `key` names, following it through `feed` while it is known.
#[component]
pub(crate) fn AgentListRow(
    key: AgentKey,
    feed: ReadSignal<AgentsFeed>,
    rows: AgentRowActions,
) -> impl IntoView {
    let agent = Memo::new({
        let key = key.clone();
        move |_| {
            feed.with(|feed| match feed {
                AgentsFeed::Known(snapshot) => ListedAgent::find(snapshot, &key),
                AgentsFeed::Loading | AgentsFeed::Summarized(_) | AgentsFeed::Unavailable => None,
            })
        }
    });
    move || {
        agent
            .get()
            .map(|agent| view! { <AgentRow agent key=key.clone() rows /> })
    }
}

/// Answers an agent once at a time per agent, and says why an answer failed; `answering` holds the
/// agents whose answer is on its way.
pub(crate) fn use_answer_agent(
    answering: RwSignal<HashSet<AgentKey>>,
) -> Callback<(AgentKey, AgentActivityRevision, AgentAnswer)> {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    Callback::new(
        move |(key, revision, answer): (AgentKey, AgentActivityRevision, AgentAnswer)| {
            if !answering
                .try_update(|answering| answering.insert(key.clone()))
                .unwrap_or(false)
            {
                return;
            }
            let request = AgentAnswerRequest {
                host: key.host.clone(),
                thread: key.thread.clone(),
                revision,
                answer,
            };
            let grpc_client = grpc_client.clone();
            let locale = i18n.get_locale_untracked();
            spawn_local(async move {
                let result = answer_agent(&grpc_client, &request).await;
                answering.try_update(|answering| answering.remove(&key));
                if let Err(error) = result {
                    toasts.error(answer_error_message(locale, &error));
                }
            });
        },
    )
}

fn answer_error_message(locale: Locale, error: &AnswerAgentError) -> String {
    match error {
        AnswerAgentError::Refused => td_string!(locale, agents.answer_refused).to_owned(),
        AnswerAgentError::Gone => td_string!(locale, agents.answer_gone).to_owned(),
        AnswerAgentError::Request(error) => {
            report_request_error("answering an agent failed", locale, error, |locale, _| {
                td_string!(locale, agents.answer_failed).to_owned()
            })
        }
    }
}

/// A recent disconnection appears briefly; its original outage time survives stream retries.
#[component]
pub(crate) fn ReconnectingHosts(feed: ReadSignal<AgentsFeed>) -> impl IntoView {
    let i18n = use_i18n();
    let now = RwSignal::new(remote_host_now());
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let notices_enabled = RwSignal::new(true);
    let hosts = Memo::new(move |_| {
        if !notices_enabled.get() {
            return Vec::new();
        }
        now.get();
        let now = remote_host_now();
        feed.with(|feed| match feed {
            AgentsFeed::Known(snapshot) => snapshot
                .remote_hosts
                .iter()
                .filter(|host| host.connection.disconnected_recently(now))
                .map(|host| host.host.clone())
                .collect::<Vec<_>>(),
            AgentsFeed::Loading | AgentsFeed::Summarized(_) | AgentsFeed::Unavailable => Vec::new(),
        })
    });
    Effect::new(move |_| {
        now.get();
        if let Some(handle) = timer.try_update_value(Option::take).flatten() {
            handle.clear();
        }
        if !hosts.with(Vec::is_empty) {
            match set_timeout_with_handle(
                move || {
                    now.try_set(remote_host_now());
                },
                Duration::from_secs(1),
            ) {
                Ok(handle) => timer.set_value(Some(handle)),
                Err(_) => notices_enabled.set(false),
            }
        }
    });
    on_cleanup(move || {
        if let Some(handle) = timer.try_update_value(Option::take).flatten() {
            handle.clear();
        }
    });
    view! {
        <For each=move || hosts.get() key=Clone::clone let:host>
            <div class="agents-reconnecting" role="status">
                <LucideIcon icon=icondata::LuRefreshCw size=16 />
                <span class="agents-reconnecting-text">
                    {move || {
                        td_string!(i18n.get_locale(), agents.reconnecting, host = host.to_string())
                    }}
                </span>
            </div>
        </For>
    }
}

fn remote_host_now() -> RemoteHostTime {
    RemoteHostTime::from_unix_millis(js_sys::Date::now().to_i64().unwrap_or_default())
}

/// The current time, advancing while the calling view lives.
pub(crate) fn use_agent_clock() -> ReadSignal<AgentTime> {
    let now = RwSignal::new(current_agent_time());
    let timer = set_interval_with_handle(
        move || now.set(current_agent_time()),
        Duration::from_secs(CLOCK_TICK_SECONDS),
    )
    .ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    now.read_only()
}

/// This device's clock, which the agents' and apps' machines share closely enough for elapsed
/// minutes.
fn current_agent_time() -> AgentTime {
    let micros = (js_sys::Date::now() * 1_000.0).to_i64().unwrap_or(0);
    AgentTime::from_unix_micros(micros)
}
