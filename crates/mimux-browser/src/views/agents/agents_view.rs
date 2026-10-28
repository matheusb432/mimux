//! The Agents screen, after the MUX-0312 "One list, expand to answer" pick: agents that need the
//! owner, then working agents, then done agents folded into one row. An agent that needs the owner
//! shows its answers in place, one at a time; any other agent opens its session.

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
        AgentsOverview, AgentsSnapshot, HostedAgent,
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
            eyebrow::Eyebrow,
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
    working: Vec<AgentKey>,
    done: Vec<AgentKey>,
    unreachable: Vec<(RemoteHost, String)>,
}

impl AgentsSections {
    fn new(snapshot: &AgentsSnapshot) -> Self {
        let overview = AgentsOverview::new(snapshot);
        let keys = |agents: &[HostedAgent<'_>]| agents.iter().map(|agent| agent.key()).collect();
        Self {
            needs_owner: keys(&overview.needs_owner),
            working: keys(&overview.working),
            done: keys(&overview.done),
            unreachable: overview
                .unreachable
                .iter()
                .map(|(host, reason)| ((*host).clone(), (*reason).to_owned()))
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.needs_owner.is_empty()
            && self.working.is_empty()
            && self.done.is_empty()
            && self.unreachable.is_empty()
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
    let rows = AgentRows {
        feed,
        now: use_agent_clock(),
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
                <AgentsSection
                    title=Signal::derive(move || {
                        t_string!(i18n, agents.section_needs_owner).to_owned()
                    })
                    keys=Signal::derive(move || {
                        sections.with(|sections| sections.needs_owner.clone())
                    })
                    rows
                    tour_anchor=NEEDS_OWNER_ANCHOR.value()
                />
                <AgentsSection
                    title=Signal::derive(move || t_string!(i18n, agents.section_working).to_owned())
                    keys=Signal::derive(move || sections.with(|sections| sections.working.clone()))
                    rows
                />
                <DoneAgents
                    keys=Signal::derive(move || sections.with(|sections| sections.done.clone()))
                    rows
                />
                <UnreachableHosts hosts=Signal::derive(move || {
                    sections.with(|sections| sections.unreachable.clone())
                }) />
            </ScreenBody>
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

#[component]
fn AgentsSection(
    title: Signal<String>,
    keys: Signal<Vec<AgentKey>>,
    rows: AgentRows,
    #[prop(optional)] tour_anchor: Option<&'static str>,
) -> impl IntoView {
    view! {
        <Show when=move || keys.with(|keys| !keys.is_empty())>
            <section class="agents-section" data-tour=tour_anchor>
                <Eyebrow>{title} " " {move || keys.with(Vec::len)}</Eyebrow>
                <div class="agents-list">
                    <For each=move || keys.get() key=Clone::clone let:key>
                        <AgentRow key rows />
                    </For>
                </div>
            </section>
        </Show>
    }
}

/// Done agents, folded into one row until the owner shows them.
#[component]
fn DoneAgents(keys: Signal<Vec<AgentKey>>, rows: AgentRows) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    view! {
        <Show when=move || keys.with(|keys| !keys.is_empty())>
            <section class="agents-section">
                <button
                    type="button"
                    class="agents-done-toggle"
                    aria-expanded=move || open.get().to_string()
                    aria-label=move || {
                        if open.get() {
                            t_string!(i18n, agents.hide_done)
                        } else {
                            t_string!(i18n, agents.show_done)
                        }
                    }
                    on:click=move |_| open.update(|open| *open = !*open)
                >
                    <LucideIcon icon=icondata::LuCheck size=16 />
                    <span>{t_string!(i18n, agents.section_done)}</span>
                    <span class="agents-done-count">{move || keys.with(Vec::len)}</span>
                    <LucideIcon icon=icondata::LuChevronDown size=16 />
                </button>
                <Show when=move || open.get()>
                    <div class="agents-list">
                        <For each=move || keys.get() key=Clone::clone let:key>
                            <AgentRow key rows />
                        </For>
                    </div>
                </Show>
            </section>
        </Show>
    }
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
    let activity = agent.status.activity.clone();
    let needs_owner = activity.needs_owner();
    let on_click = if needs_owner {
        let key = key.clone();
        Callback::new(move |()| rows.select.run(key.clone()))
    } else {
        let session = session.clone();
        Callback::new(move |()| rows.open.run(session.clone()))
    };
    let detail = match &activity {
        AgentActivity::Working => agent.status.step.as_ref().map(step_text),
        AgentActivity::Done => None,
        AgentActivity::Waiting(_) | AgentActivity::Errored(_) => request_text(&activity),
    };
    let detail_is_command = matches!(
        activity,
        AgentActivity::Working | AgentActivity::Waiting(AgentPending::Permission(_))
    );
    let request_kind = request_kind_text(i18n.get_locale_untracked(), &activity);
    let since_activity = activity.clone();
    let task = agent.status.tasks.first().cloned();
    let context = agent.status.context.map(AgentContextUse::percent);
    view! {
        <div
            class="agents-row"
            data-tour=ROW_ANCHOR.value()
            data-state=activity_state(&activity)
            data-expanded=move || expanded.get().to_string()
        >
            <ListRow
                on_click
                attr:aria-expanded=move || needs_owner.then(|| expanded.get().to_string())
            >
                <span class="agents-row-dot" aria-hidden="true"></span>
                <span class="agents-row-main">
                    <span class="agents-row-title">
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
    let activity = agent.status.activity;
    let answering = {
        let key = key.clone();
        Signal::derive(move || rows.answering.with(|answering| answering.contains(&key)))
    };
    let answer = move |answer: AgentAnswer| {
        let key = key.clone();
        Callback::new(move |()| rows.answer.run((key.clone(), revision, answer)))
    };
    let open = Callback::new(move |()| rows.open.run(session.clone()));
    let is_command = matches!(
        activity,
        AgentActivity::Waiting(AgentPending::Permission(_))
    );
    let choices = match activity.answer_choices() {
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
        AgentActivity::Done => "done",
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
                    AgentStatuses::try_new(vec![agent("atlas", AgentActivity::Done)]).unwrap(),
                ),
            }],
        };
        let sections = AgentsSections::new(&snapshot);
        assert_eq!(sections.working.len(), 1);
        assert_eq!(sections.done[0].host, Some(host));

        let remote = ListedAgent::find(&snapshot, &sections.done[0]).unwrap();
        assert_eq!(remote.status.activity, AgentActivity::Done);
        let local = ListedAgent::find(&snapshot, &sections.working[0]).unwrap();
        assert_eq!(local.status.activity, AgentActivity::Working);
    }
}
