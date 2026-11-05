//! One agent's row, after the MUX-0325 picks and the owner's MUX-0340 decision: its maker's mark,
//! session and host, what it asks or its step, how long its turn has run, waited, or been done, and
//! its context use. An agent that needs its owner shows its request and answers in place. Tapping
//! anything on a row but another button opens its session.

use std::collections::HashSet;

use leptos::{ev::MouseEvent, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentContextUse,
        AgentElapsed, AgentKey, AgentPending, AgentStatus, AgentTask, AgentTaskId, AgentTime,
        AgentTurnEnding, AgentsSnapshot, HostedAgent,
    },
};
use wasm_bindgen::JsCast as _;

use super::{
    agent_labels::{request_kind_text, request_text, since_text, step_text},
    harness_mark::HarnessMark,
};
use crate::shared::ui::{
    badge::{Badge, BadgeTone},
    button::{Button, ButtonVariant},
    guided_tour::GuidedTourAnchor,
    list_row::ListRow,
    lucide_icon::LucideIcon,
};

pub(crate) const NEEDS_OWNER_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-needs-owner");
pub(crate) const ANSWERS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-answers");
pub(crate) const ROW_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-row");

/// One agent as its row shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ListedAgent {
    pub(crate) host: Option<RemoteHost>,
    pub(crate) status: AgentStatus,
}

impl ListedAgent {
    pub(crate) fn find(snapshot: &AgentsSnapshot, key: &AgentKey) -> Option<Self> {
        snapshot
            .hosted_agents()
            .find(|agent| agent.host == key.host.as_ref() && agent.status.thread == key.thread)
            .map(|agent| Self {
                host: agent.host.cloned(),
                status: agent.status.clone(),
            })
    }

    pub(crate) const fn hosted(&self) -> HostedAgent<'_> {
        HostedAgent {
            host: self.host.as_ref(),
            status: &self.status,
        }
    }
}

/// What every row reads and asks of the screen that lists it.
#[derive(Clone, Copy)]
pub(crate) struct AgentRowActions {
    pub(crate) now: ReadSignal<AgentTime>,
    /// Agents whose answer is on its way.
    pub(crate) answering: Signal<HashSet<AgentKey>>,
    pub(crate) open: Callback<HostSession>,
    pub(crate) show_task: Callback<AgentTaskId>,
    pub(crate) answer: Callback<(AgentKey, AgentActivityRevision, AgentAnswer)>,
}

#[component]
pub(crate) fn AgentRow(agent: ListedAgent, key: AgentKey, rows: AgentRowActions) -> impl IntoView {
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
    let open_session = {
        let session = session.clone();
        Callback::new(move |()| rows.open.run(session.clone()))
    };
    let detail = detail_text(i18n.get_locale_untracked(), &agent.status, &activity);
    let detail_is_command = !delegating && matches!(activity, AgentActivity::Working);
    let since_activity = activity.clone();
    let ending = match activity {
        AgentActivity::Done(ending) => ending,
        AgentActivity::Working | AgentActivity::Waiting(_) | AgentActivity::Errored(_) => None,
    };
    let task = agent.status.tasks.first().cloned();
    let context = agent.status.context.map(AgentContextUse::percent);
    let harness = agent.status.thread.harness;
    view! {
        <div
            class="agents-row"
            data-tour=if needs_owner { NEEDS_OWNER_ANCHOR.value() } else { ROW_ANCHOR.value() }
            data-state=activity_state(&activity)
            on:click=move |event| {
                if click_opens_session(&event) {
                    open_session.run(());
                }
            }
        >
            <ListRow on_click=open_session>
                <AgentRowLeading ending />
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
                    {detail
                        .map(|text| {
                            view! {
                                <span
                                    class="agents-row-detail"
                                    data-command=detail_is_command.to_string()
                                >
                                    {text}
                                </span>
                            }
                        })}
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
            {task.map(|task| view! { <AgentTaskLink task rows /> })}
            {needs_owner.then(|| view! { <AgentAnswers agent key rows /> })}
        </div>
    }
}

/// What a row says under the session: the step, what it asks, or its running subagents.
fn detail_text(locale: Locale, status: &AgentStatus, activity: &AgentActivity) -> Option<String> {
    match activity {
        AgentActivity::Working if status.is_delegating() => Some(td_string!(
            locale,
            agents.subagents_running,
            count = status.live_subagents
        )),
        AgentActivity::Working => status.step.as_ref().map(step_text),
        AgentActivity::Done(_) => None,
        AgentActivity::Waiting(_) | AgentActivity::Errored(_) => {
            request_kind_text(locale, activity).map(str::to_owned)
        }
    }
}

/// Whether a click on a row asks for its session. The row's buttons do their own thing, and a drag
/// over its text selects that text.
fn click_opens_session(event: &MouseEvent) -> bool {
    let on_button = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .is_some_and(|target| target.closest("button").ok().flatten().is_some());
    let selecting = window()
        .get_selection()
        .ok()
        .flatten()
        .is_some_and(|selection| !selection.is_collapsed());
    !on_button && !selecting
}

/// A done agent's ending, after the MUX-0325 How each turn ended pick, or the state's dot.
#[component]
fn AgentRowLeading(ending: Option<AgentTurnEnding>) -> impl IntoView {
    match ending {
        Some(AgentTurnEnding::Answered) => view! {
            <span class="agents-row-ending" data-ending="answered" aria-hidden="true">
                <LucideIcon icon=icondata::LuCheck size=14 />
            </span>
        }
        .into_any(),
        Some(AgentTurnEnding::Aborted) => view! {
            <span class="agents-row-ending" data-ending="aborted" aria-hidden="true">
                <span class="agents-row-stopped"></span>
            </span>
        }
        .into_any(),
        None => view! { <span class="agents-row-dot" aria-hidden="true"></span> }.into_any(),
    }
}

#[component]
fn AgentAnswers(agent: ListedAgent, key: AgentKey, rows: AgentRowActions) -> impl IntoView {
    let i18n = use_i18n();
    let revision = agent.status.activity_revision;
    let activity = agent.status.activity.clone();
    let answering = {
        let key = key.clone();
        Signal::derive(move || rows.answering.with(|answering| answering.contains(&key)))
    };
    let answer = move |answer: AgentAnswer| {
        let key = key.clone();
        Callback::new(move |()| rows.answer.run((key.clone(), revision, answer.clone())))
    };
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
            </div>
        }
        .into_any(),
        Some(AgentAnswerChoices::InSession) | None => {
            let hint = matches!(activity, AgentActivity::Waiting(_))
                .then(|| t_string!(i18n, agents.answer_in_session));
            hint.map(|hint| view! { <p class="agents-answer-hint">{hint}</p> })
                .into_any()
        }
    };
    view! {
        <div class="agents-answers" data-tour=ANSWERS_ANCHOR.value()>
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
fn AgentTaskLink(task: AgentTask, rows: AgentRowActions) -> impl IntoView {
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

/// An agent of `session` doing `activity`, for tests of what lists agents.
#[cfg(test)]
pub(crate) fn test_agent(session: &str, activity: AgentActivity) -> AgentStatus {
    use mimux_models::{
        SessionName,
        agents::{AgentConversationId, AgentHarness, AgentThreadKey},
        terminal_activity::TerminalPaneId,
    };

    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("conversation-{session}")).unwrap(),
        },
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
        claude_home: None,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{
        AgentConversationId, AgentHarness, AgentStatuses, AgentThreadKey, RemoteHostAgents,
        RemoteHostAgentsObservation,
    };

    use super::*;

    #[test]
    fn a_row_finds_its_agent_on_the_host_its_key_names() {
        let host = RemoteHost::try_new("gus".to_owned()).unwrap();
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![test_agent("atlas", AgentActivity::Working)])
                .unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                host: host.clone(),
                connection: mimux_models::RemoteHostConnection::default(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![test_agent("atlas", AgentActivity::Done(None))])
                        .unwrap(),
                ),
            }],
        };
        let key = |host: Option<RemoteHost>| AgentKey {
            host,
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation-atlas".to_owned())
                    .unwrap(),
            },
        };
        let remote = ListedAgent::find(&snapshot, &key(Some(host))).unwrap();
        assert_eq!(remote.status.activity, AgentActivity::Done(None));
        let local = ListedAgent::find(&snapshot, &key(None)).unwrap();
        assert_eq!(local.status.activity, AgentActivity::Working);
    }

    #[test]
    fn a_row_needing_its_owner_says_what_it_asks_and_leaves_the_request_to_its_answers() {
        let activity = AgentActivity::Waiting(AgentPending::Input(
            mimux_models::agents::AgentText::from_text("Continue?").unwrap(),
        ));
        let status = test_agent("atlas", activity.clone());
        assert_eq!(
            detail_text(Locale::en, &status, &activity).as_deref(),
            request_kind_text(Locale::en, &activity)
        );
    }
}
