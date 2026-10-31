//! The Agents screen, after the MUX-0312 "One list, expand to answer" pick and the MUX-0325 picks:
//! Claude usage on top, then one list of the agents that need the owner, working agents, and done
//! agents, each saying how its turn ended. An agent that needs the owner shows its answers in
//! place, one at a time; any other agent opens its session.

use std::collections::HashSet;

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentContextUse,
        AgentElapsed, AgentKey, AgentPending, AgentStatus, AgentTask, AgentTaskId, AgentTime,
        AgentTurnEnding, AgentsOverview, AgentsSnapshot, HostedAgent,
    },
};
use mimux_wire::agents::AgentAnswerRequest;
use num_traits::ToPrimitive as _;

use super::{
    agent_expansion::AgentExpansion,
    agent_labels::{request_kind_text, request_text, since_text, step_text},
    agent_task_dialog::AgentTaskDialog,
    agents_feed::{AgentsContext, AgentsFeed},
    agents_tour::{AGENTS_TOUR, ANSWERS_ANCHOR, NEEDS_OWNER_ANCHOR, ROW_ANCHOR},
    api::answer_agent::{AnswerAgentError, answer_agent},
    harness_mark::HarnessMark,
    usage_strip::UsageStrip,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonVariant},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

/// How often elapsed times advance while the screen shows.
const CLOCK_TICK_SECONDS: u64 = 15;

/// The keys of a snapshot's agents in the order the screen lists them.
#[derive(Clone, Debug, Default, PartialEq)]
struct AgentsSections {
    needs_owner: Vec<AgentKey>,
    /// Every agent: those that need the owner, then working ones, then done ones.
    listed: Vec<AgentKey>,
    unreachable: Vec<(RemoteHost, String)>,
}

impl AgentsSections {
    fn new(snapshot: &AgentsSnapshot) -> Self {
        let overview = AgentsOverview::new(snapshot);
        let keys = |agents: &[HostedAgent<'_>]| agents.iter().map(|agent| agent.key()).collect();
        let needs_owner: Vec<_> = keys(&overview.needs_owner);
        let listed = needs_owner
            .iter()
            .cloned()
            .chain(
                overview
                    .working
                    .iter()
                    .chain(&overview.done)
                    .map(|agent| agent.key()),
            )
            .collect();
        Self {
            needs_owner,
            listed,
            unreachable: overview
                .unreachable
                .iter()
                .map(|(host, reason)| ((*host).clone(), (*reason).to_owned()))
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.listed.is_empty() && self.unreachable.is_empty()
    }
}

/// One agent as its row shows it.
#[derive(Clone, Debug, PartialEq)]
struct ListedAgent {
    host: Option<RemoteHost>,
    status: AgentStatus,
}

impl ListedAgent {
    fn find(snapshot: &AgentsSnapshot, key: &AgentKey) -> Option<Self> {
        snapshot
            .hosted_agents()
            .find(|agent| {
                agent.host == key.host.as_ref() && agent.status.conversation == key.conversation
            })
            .map(|agent| Self {
                host: agent.host.cloned(),
                status: agent.status.clone(),
            })
    }

    const fn hosted(&self) -> HostedAgent<'_> {
        HostedAgent {
            host: self.host.as_ref(),
            status: &self.status,
        }
    }
}

/// What every row reads and asks of the screen.
#[derive(Clone, Copy)]
struct AgentRows {
    feed: ReadSignal<AgentsFeed>,
    now: ReadSignal<AgentTime>,
    expanded: Memo<Option<AgentKey>>,
    answering: RwSignal<HashSet<AgentKey>>,
    select: Callback<AgentKey>,
    open: Callback<HostSession>,
    show_task: Callback<AgentTaskId>,
    answer: Callback<(AgentKey, AgentActivityRevision, AgentAnswer)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AgentsScreenState {
    Loading,
    Unavailable,
    Empty,
    Listed,
}

#[component]
pub(crate) fn AgentsView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let feed = expect_context::<AgentsContext>().feed();
    let sections = Memo::new(move |_| {
        feed.with(|feed| match feed {
            AgentsFeed::Known(snapshot) => AgentsSections::new(snapshot),
            AgentsFeed::Loading | AgentsFeed::Unavailable => AgentsSections::default(),
        })
    });
    let screen_state = Memo::new(move |_| {
        feed.with(|feed| match feed {
            AgentsFeed::Loading => AgentsScreenState::Loading,
            AgentsFeed::Unavailable => AgentsScreenState::Unavailable,
            AgentsFeed::Known(_) if sections.with(AgentsSections::is_empty) => {
                AgentsScreenState::Empty
            }
            AgentsFeed::Known(_) => AgentsScreenState::Listed,
        })
    });
    let expansion = RwSignal::new(AgentExpansion::default());
    let task = RwSignal::new(None);
    let task_open = RwSignal::new(false);
    let answering = RwSignal::new(HashSet::new());
    let now = use_agent_clock();
    let rows = AgentRows {
        feed,
        now,
        expanded: Memo::new(move |_| {
            sections.with(|sections| {
                expansion.with(|expansion| expansion.expanded(&sections.needs_owner).cloned())
            })
        }),
        answering,
        select: Callback::new(move |key: AgentKey| {
            let next = sections.with_untracked(|sections| {
                expansion.with_untracked(|expansion| expansion.select(&key, &sections.needs_owner))
            });
            expansion.set(next);
        }),
        open: Callback::new(move |session| navigation.terminal.terminal(session)),
        show_task: Callback::new(move |id| {
            task.set(Some(id));
            task_open.set(true);
        }),
        answer: answer_callback(answering),
    };
    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, agents.title)
                on_back=Callback::new(move |()| navigation.terminal.picker())
                guide=AGENTS_TOUR
            />
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Show when=move || screen_state.get() == AgentsScreenState::Loading>
                    <StatusState
                        message=t_string!(i18n, agents.loading)
                        variant=StatusStateVariant::Loading
                    />
                </Show>
                <Show when=move || screen_state.get() == AgentsScreenState::Unavailable>
                    <StatusState
                        message=t_string!(i18n, agents.unavailable)
                        variant=StatusStateVariant::Error
                    />
                </Show>
                <Show when=move || screen_state.get() == AgentsScreenState::Empty>
                    <StatusState message=t_string!(i18n, agents.none) />
                </Show>
                <div class="agents-list">
                    <For
                        each=move || sections.with(|sections| sections.listed.clone())
                        key=Clone::clone
                        let:key
                    >
                        <AgentRow key rows />
                    </For>
                </div>
                <UnreachableHosts hosts=Signal::derive(move || {
                    sections.with(|sections| sections.unreachable.clone())
                }) />
            </ScreenBody>
            <UsageStrip now />
            <AgentTaskDialog task open=task_open />
        </Screen>
    }
}

/// Answers an agent once at a time per agent, and says why an answer failed.
fn answer_callback(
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
                conversation: key.conversation.clone(),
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

/// Configured hosts whose agents are unknown, and why.
#[component]
fn UnreachableHosts(hosts: Signal<Vec<(RemoteHost, String)>>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <For each=move || hosts.get() key=Clone::clone let:unreachable>
            <div class="agents-unreachable" role="status">
                <LucideIcon icon=icondata::LuCloudOff size=16 />
                <span class="agents-unreachable-text">
                    <span>
                        {td_string!(
                            i18n.get_locale_untracked(), agents.unreachable, host = unreachable.0.to_string()
                        )}
                    </span>
                    <span class="agents-unreachable-reason">{unreachable.1}</span>
                </span>
            </div>
        </For>
    }
}

#[component]
fn AgentRow(key: AgentKey, rows: AgentRows) -> impl IntoView {
    let agent = Memo::new({
        let key = key.clone();
        move |_| {
            rows.feed.with(|feed| match feed {
                AgentsFeed::Known(snapshot) => ListedAgent::find(snapshot, &key),
                AgentsFeed::Loading | AgentsFeed::Unavailable => None,
            })
        }
    });
    let expanded = Memo::new({
        let key = key.clone();
        move |_| {
            rows.expanded
                .with(|expanded| expanded.as_ref() == Some(&key))
        }
    });
    move || {
        agent
            .get()
            .map(|agent| view! { <AgentRowContent agent key=key.clone() expanded rows /> })
    }
}

#[component]
fn AgentRowContent(
    agent: ListedAgent,
    key: AgentKey,
    expanded: Memo<bool>,
    rows: AgentRows,
) -> impl IntoView {
    let i18n = use_i18n();
    let hosted = agent.hosted();
    let session = hosted.session();
    let since = hosted.since();
    let delegating = agent.status.is_delegating();
    // A done agent whose subagents still work shows as working.
    let activity = if delegating {
        AgentActivity::Working
    } else {
        agent.status.activity.clone()
    };
    let needs_owner = activity.needs_owner();
    let on_click = if needs_owner {
        let key = key.clone();
        Callback::new(move |()| rows.select.run(key.clone()))
    } else {
        let session = session.clone();
        Callback::new(move |()| rows.open.run(session.clone()))
    };
    let detail = match &activity {
        AgentActivity::Working if delegating => Some(td_string!(
            i18n.get_locale_untracked(),
            agents.subagents_running,
            count = agent.status.live_subagents
        )),
        AgentActivity::Working => agent.status.step.as_ref().map(step_text),
        AgentActivity::Done(_) => None,
        AgentActivity::Waiting(_) | AgentActivity::Errored(_) => request_text(&activity),
    };
    let detail_is_command = !delegating
        && matches!(
            activity,
            AgentActivity::Working | AgentActivity::Waiting(AgentPending::Permission(_))
        );
    let request_kind = request_kind_text(i18n.get_locale_untracked(), &activity);
    let since_activity = activity.clone();
    let ending = match activity {
        AgentActivity::Done(ending) => ending,
        AgentActivity::Working | AgentActivity::Waiting(_) | AgentActivity::Errored(_) => None,
    };
    let task = agent.status.tasks.first().cloned();
    let context = agent.status.context.map(AgentContextUse::percent);
    let harness = agent.status.harness;
    view! {
        <div
            class="agents-row"
            data-tour=if needs_owner { NEEDS_OWNER_ANCHOR.value() } else { ROW_ANCHOR.value() }
            data-state=activity_state(&activity)
            data-expanded=move || expanded.get().to_string()
        >
            <ListRow
                on_click
                attr:aria-expanded=move || needs_owner.then(|| expanded.get().to_string())
            >
                {match ending {
                    Some(AgentTurnEnding::Answered) => {
                        view! {
                            <span
                                class="agents-row-ending"
                                data-ending="answered"
                                aria-hidden="true"
                            >
                                <LucideIcon icon=icondata::LuCheck size=14 />
                            </span>
                        }
                            .into_any()
                    }
                    Some(AgentTurnEnding::Aborted) => {
                        view! {
                            <span
                                class="agents-row-ending"
                                data-ending="aborted"
                                aria-hidden="true"
                            >
                                <span class="agents-row-stopped"></span>
                            </span>
                        }
                            .into_any()
                    }
                    None => {
                        view! { <span class="agents-row-dot" aria-hidden="true"></span> }.into_any()
                    }
                }}
                <span class="agents-row-main">
                    <span class="agents-row-title">
                        <HarnessMark harness />
                        <span class="agents-row-session">{session.name().to_string()}</span>
                        {session
                            .host()
                            .cloned()
                            .map(|host| {
                                view! { <Badge tone=BadgeTone::Muted>{host.to_string()}</Badge> }
                            })}
                    </span>
                    {move || {
                        let text = if expanded.get() {
                            request_kind.map(str::to_owned)
                        } else {
                            detail.clone()
                        };
                        text.map(|text| {
                            view! {
                                <span
                                    class="agents-row-detail"
                                    data-command=(detail_is_command && !expanded.get()).to_string()
                                >
                                    {text}
                                </span>
                            }
                        })
                    }}
                </span>
                <span class="agents-row-meta">
                    <span class="agents-row-since">
                        {move || {
                            since_text(
                                i18n.get_locale(),
                                &since_activity,
                                AgentElapsed::between(since, rows.now.get()),
                            )
                        }}
                    </span>
                    {context.map(|percent| view! { <AgentContextUse percent /> })}
                </span>
            </ListRow>
            {task.filter(|_| !needs_owner).map(|task| view! { <AgentTaskLink task rows /> })}
            <Show when=move || expanded.get()>
                <AgentAnswers agent=agent.clone() key=key.clone() rows />
            </Show>
        </div>
    }
}

#[component]
fn AgentAnswers(agent: ListedAgent, key: AgentKey, rows: AgentRows) -> impl IntoView {
    let i18n = use_i18n();
    let revision = agent.status.activity_revision;
    let session = agent.hosted().session();
    let activity = agent.status.activity.clone();
    let answering = {
        let key = key.clone();
        Signal::derive(move || rows.answering.with(|answering| answering.contains(&key)))
    };
    let answer = move |answer: AgentAnswer| {
        let key = key.clone();
        Callback::new(move |()| rows.answer.run((key.clone(), revision, answer.clone())))
    };
    let open = Callback::new(move |()| rows.open.run(session.clone()));
    let is_command = matches!(
        activity,
        AgentActivity::Waiting(AgentPending::Permission(_))
    );
    let choices = match agent.status.answer_choices() {
        Some(AgentAnswerChoices::Permission) => view! {
            <div class="agents-answer-actions">
                <Button on_click=answer(AgentAnswer::AllowOnce) disabled=answering>
                    <LucideIcon icon=icondata::LuCheck size=16 />
                    {t_string!(i18n, agents.allow_once)}
                </Button>
                <Button
                    variant=ButtonVariant::Secondary
                    on_click=answer(AgentAnswer::Deny)
                    disabled=answering
                >
                    <LucideIcon icon=icondata::LuX size=16 />
                    {t_string!(i18n, agents.deny)}
                </Button>
                <Button variant=ButtonVariant::Ghost on_click=open>
                    {t_string!(i18n, agents.open)}
                </Button>
            </div>
        }
        .into_any(),
        Some(AgentAnswerChoices::Options(options)) => {
            let options: Vec<_> = (0_u8..)
                .zip(options.iter().map(ToString::to_string))
                .collect();
            view! {
                <div class="agents-answer-options">
                    {options
                        .into_iter()
                        .map(|(index, option)| {
                            view! {
                                <Button
                                    variant=ButtonVariant::Secondary
                                    on_click=answer(AgentAnswer::Option(index))
                                    disabled=answering
                                >
                                    <span class="agents-answer-option-key">{index + 1}</span>
                                    <span class="agents-answer-option-label">{option}</span>
                                </Button>
                            }
                        })
                        .collect_view()}
                </div>
                <div class="agents-answer-actions">
                    <Button variant=ButtonVariant::Ghost on_click=open>
                        {t_string!(i18n, agents.open_session)}
                    </Button>
                </div>
            }
            .into_any()
        }
        Some(AgentAnswerChoices::Retry) => view! {
            <div class="agents-answer-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    on_click=answer(AgentAnswer::Retry)
                    disabled=answering
                >
                    <LucideIcon icon=icondata::LuRotateCcw size=16 />
                    {t_string!(i18n, agents.retry_turn)}
                </Button>
                <Button variant=ButtonVariant::Ghost on_click=open>
                    {t_string!(i18n, agents.open)}
                </Button>
            </div>
        }
        .into_any(),
        Some(AgentAnswerChoices::InSession) | None => view! {
            <div class="agents-answer-actions">
                <Button on_click=open>
                    <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                    {t_string!(i18n, agents.open_session)}
                </Button>
            </div>
        }
        .into_any(),
    };
    view! {
        <div class="agents-answers" data-tour=ANSWERS_ANCHOR.value()>
            {agent.status.tasks.first().cloned().map(|task| view! { <AgentTaskLink task rows /> })}
            {request_text(&activity)
                .map(|request| {
                    view! {
                        <p class="agents-request" data-command=is_command.to_string()>
                            {request}
                        </p>
                    }
                })}
            {choices}
        </div>
    }
}

#[component]
fn AgentTaskLink(task: AgentTask, rows: AgentRows) -> impl IntoView {
    let label = match &task.summary {
        Some(summary) => summary.title.to_string(),
        None => task.id.to_string(),
    };
    let id = task.id;
    view! {
        <button
            type="button"
            class="agents-task-link"
            on:click=move |_| rows.show_task.run(id.clone())
        >
            <span class="agents-task-link-id">{id.to_string()}</span>
            <span class="agents-task-link-title">{label}</span>
        </button>
    }
}

#[component]
fn AgentContextUse(percent: u8) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <span
            class="agents-context"
            role="img"
            aria-label=td_string!(
                i18n.get_locale_untracked(), agents.context_use, percent = percent
            )
        >
            <span class="agents-context-bar" data-high=(percent >= 75).to_string()>
                <span style:width=format!("{percent}%")></span>
            </span>
            {format!("{percent}%")}
        </span>
    }
}

const fn activity_state(activity: &AgentActivity) -> &'static str {
    match activity {
        AgentActivity::Working => "working",
        AgentActivity::Waiting(_) => "waiting",
        AgentActivity::Done(_) => "done",
        AgentActivity::Errored(_) => "errored",
    }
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

/// The current time, advancing while the calling view lives.
fn use_agent_clock() -> ReadSignal<AgentTime> {
    let now = RwSignal::new(current_agent_time());
    let timer = set_interval_with_handle(
        move || now.set(current_agent_time()),
        std::time::Duration::from_secs(CLOCK_TICK_SECONDS),
    )
    .ok();
    on_cleanup(move || {
        if let Some(timer) = timer {
            timer.clear();
        }
    });
    now.read_only()
}

/// This device's clock, which the agents' machines share closely enough for elapsed minutes.
fn current_agent_time() -> AgentTime {
    let micros = (js_sys::Date::now() * 1_000.0).to_i64().unwrap_or(0);
    AgentTime::from_unix_micros(micros)
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{
            AgentConversationId, AgentStatuses, RemoteHostAgents, RemoteHostAgentsObservation,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn agent(session: &str, activity: AgentActivity) -> AgentStatus {
        AgentStatus {
            conversation: AgentConversationId::try_new(format!("conversation-{session}")).unwrap(),
            session: SessionName::try_new(session.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(1),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            prompt_cache: None,
            context_tokens: None,
            title: None,
            harness: mimux_models::agents::AgentHarness::ClaudeCode,
            claude_home: None,
        }
    }

    #[test]
    fn a_row_finds_its_agent_on_the_host_its_key_names() {
        let host = RemoteHost::try_new("gus".to_owned()).unwrap();
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![agent("atlas", AgentActivity::Working)]).unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                host: host.clone(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![agent("atlas", AgentActivity::Done(None))])
                        .unwrap(),
                ),
            }],
        };
        let sections = AgentsSections::new(&snapshot);
        // The working agent comes before the done one, in one list.
        assert_eq!(sections.listed.len(), 2);
        assert_eq!(sections.listed[1].host, Some(host));

        let remote = ListedAgent::find(&snapshot, &sections.listed[1]).unwrap();
        assert_eq!(remote.status.activity, AgentActivity::Done(None));
        let local = ListedAgent::find(&snapshot, &sections.listed[0]).unwrap();
        assert_eq!(local.status.activity, AgentActivity::Working);
    }
}
