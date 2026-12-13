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

use super::{
    agents_feed::AgentsFeed,
    api::answer_agent::{AnswerAgentError, answer_agent},
};
use crate::shared::{
    grpc::report_request_error, toast::toast_context::ToastContext, ui::lucide_icon::LucideIcon,
    wall_clock,
};

/// How often elapsed times advance while a list shows.
const AGENT_CLOCK_TICK_DURATION: Duration = Duration::from_secs(15);

/// Answers an agent once at a time per agent, and says why an answer failed; `answering` holds the
/// agents whose answer is on its way.
pub(crate) fn use_answer_agent(
    answering: RwSignal<HashSet<AgentKey>>,
) -> Callback<(AgentKey, AgentActivityRevision, AgentAnswer)> {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let agents = expect_context::<super::agents_feed::AgentsContext>();
    Callback::new(
        move |(key, revision, answer): (AgentKey, AgentActivityRevision, AgentAnswer)| {
            if !answering
                .try_update(|answering| answering.insert(key.clone()))
                .unwrap_or(false)
            {
                return;
            }
            // The key names the feed's own box with no host; the answer goes to the box the app
            // calls now.
            let host = agents.gateway_untracked().absolute_host(key.host.clone());
            let request = AgentAnswerRequest {
                host: grpc_client.gateway_machine().relative_host(host.as_ref()),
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
        AnswerAgentError::DialogNotShown => {
            td_string!(locale, agents.answer_dialog_not_shown).to_owned()
        }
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
    let now = RwSignal::new(RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms()));
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let notices_enabled = RwSignal::new(true);
    let hosts = Memo::new(move |_| {
        if !notices_enabled.get() {
            return Vec::new();
        }
        now.get();
        let now = RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms());
        feed.with(|feed| match feed {
            AgentsFeed::Known { snapshot, .. } => snapshot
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
                    now.try_set(RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms()));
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

/// This device's clock, which the agents' and apps' machines share closely enough for elapsed
/// minutes, advancing while the calling view lives.
pub(crate) fn use_agent_clock() -> Signal<AgentTime> {
    let clock = wall_clock::use_wall_clock(AGENT_CLOCK_TICK_DURATION);
    Signal::derive(move || AgentTime::from_unix_micros(clock.get().as_microsecond()))
}
