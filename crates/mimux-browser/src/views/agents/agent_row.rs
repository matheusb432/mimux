//! One agent's row, after the MUX-0325 picks and the owner's MUX-0340 decision: its maker's mark,
//! session and host, what it asks or its step, how long its turn has run, waited, or been done, and
//! its context use. An agent that needs its owner shows its request and answers in place, or, once
//! an answer was typed into a question dialog that stays open, says so beside a button that opens
//! its session to finish it. Tapping anything on a row but another button opens its session.

use std::collections::HashSet;

use leptos::{ev::MouseEvent, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AGENT_SILENCE_AFTER, AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices,
        AgentContextUse, AgentElapsed, AgentHarness, AgentKey, AgentPending, AgentStatus,
        AgentTask, AgentTime, AgentTurnEnding, AgentTurnQuestion, AgentTurnQuestions, HostedAgent,
    },
};
use wasm_bindgen::JsCast as _;

use super::{
    activity_since::{ActivitySince, ActivitySinceTone},
    agent_labels::{
        elapsed_text, request_kind_text, request_text, since_text, step_text, thread_end_text,
    },
    agent_threads::{ListedThread, ThreadZone},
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
    /// Opens an agent's session, as the feed names it: with no host on the box it came from.
    pub(crate) open: Callback<HostSession>,
    pub(crate) answer: Callback<(AgentKey, AgentActivityRevision, AgentAnswer)>,
}

#[component]
pub(crate) fn AgentRow(
    agent: ListedAgent,
    key: AgentKey,
    rows: AgentRowActions,
    #[prop(optional)] thread: Option<ListedThread>,
    #[prop(optional_no_strip)] controls: Option<ViewFn>,
    #[prop(optional_no_strip)] project_label: Option<String>,
    #[prop(optional, into)] notice: MaybeProp<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let hosted = agent.hosted();
    let badge_host = hosted.host.cloned();
    let session = hosted.session();
    let since = thread
        .as_ref()
        .map_or_else(|| hosted.since(), ListedThread::since);
    let closed = thread
        .as_ref()
        .is_some_and(|thread| matches!(thread.zone(), ThreadZone::Closed { .. }));
    let historical = thread.and_then(ListedThread::into_listing);
    let stale = historical.as_ref().is_some_and(|listing| listing.stale);
    let ended = historical.as_ref().and_then(|listing| listing.thread.ended);
    let delegating = agent.status.is_delegating();
    // A done agent whose subagents still work shows as working.
    let activity = if delegating {
        AgentActivity::Working
    } else {
        agent.status.activity.clone()
    };
    let live = !closed && historical.is_none();
    let needs_owner = activity.needs_owner() && live;
    let open_session = {
        let session = session.clone();
        Callback::new(move |()| rows.open.run(session.clone()))
    };
    let detail = ended
        .map(|end| thread_end_text(i18n.get_locale_untracked(), end.reason).to_owned())
        .or_else(|| detail_text(i18n.get_locale_untracked(), &agent.status, &activity));
    let detail_is_command = !delegating && matches!(activity, AgentActivity::Working);
    let since_activity = activity.clone();
    let ending = match activity {
        AgentActivity::Done(ending) => ending,
        AgentActivity::Working | AgentActivity::Waiting(_) | AgentActivity::Errored(_) => None,
    };
    let task = agent.status.tasks.first().cloned();
    let turn_questions = agent.status.turn_questions.clone().filter(|_| live);
    let context = agent.status.context.map(AgentContextUse::percent);
    let harness = agent.status.thread.harness;
    view! {
        <div
            class="agents-row"
            data-tour=if needs_owner { NEEDS_OWNER_ANCHOR.value() } else { ROW_ANCHOR.value() }
            data-state=activity_state(&activity)
            data-closed=closed.to_string()
            on:click=move |event| {
                if click_opens_session(&event) {
                    open_session.run(());
                }
            }
        >
            <div class="agents-row-heading">
                <ListRow on_click=open_session>
                    <AgentRowLeading ending />
                    <span class="agents-row-main">
                        <AgentRowTitle harness session=session.name().to_string() host=badge_host />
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
                    <AgentRowMeta since closed activity=since_activity now=rows.now context />
                </ListRow>
                {controls
                    .map(|controls| {
                        view! { <div class="agents-thread-actions">{controls.run()}</div> }
                    })}
            </div>
            {stale
                .then(|| {
                    view! {
                        <span class="agents-row-freshness">
                            {move || t_string!(i18n, agents.thread_stale)}
                        </span>
                    }
                })}
            {project_label
                .map(|project| view! { <span class="agents-row-project">{project}</span> })}
            {task.map(|task| view! { <AgentTaskContext task /> })}
            {turn_questions.map(|questions| view! { <AgentTurnQuestionList questions /> })}
            {needs_owner.then(|| view! { <AgentAnswers agent key rows open_session /> })}
            {move || {
                notice
                    .get()
                    .map(|message| {
                        view! {
                            <p class="agents-thread-error" role="alert">
                                {message}
                            </p>
                        }
                    })
            }}
        </div>
    }
}

#[component]
fn AgentRowTitle(
    harness: AgentHarness,
    session: String,
    host: Option<RemoteHost>,
) -> impl IntoView {
    view! {
        <span class="agents-row-title">
            <HarnessMark harness />
            <span class="agents-row-session">{session}</span>
            {host.map(|host| view! { <Badge tone=BadgeTone::Muted>{host.to_string()}</Badge> })}
        </span>
    }
}

#[component]
fn AgentRowMeta(
    since: AgentTime,
    closed: bool,
    activity: AgentActivity,
    now: ReadSignal<AgentTime>,
    context: Option<u8>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <span class="agents-row-meta">
            <ActivitySince
                tone=ActivitySinceTone::from_agent(&activity, closed)
                text=Signal::derive(move || {
                    let elapsed = AgentElapsed::between(since, now.get());
                    if closed {
                        td_string!(
                            i18n.get_locale(), agents.thread_closed_ago, elapsed = elapsed_text(i18n.get_locale(), elapsed)
                        )
                    } else {
                        since_text(i18n.get_locale(), &activity, elapsed)
                    }
                })
            />
            {context.map(|percent| view! { <AgentContextUse percent /> })}
        </span>
    }
}

/// What a row says under the session: the step, what it asks, or its running subagents.
fn detail_text(locale: Locale, status: &AgentStatus, activity: &AgentActivity) -> Option<String> {
    match activity {
        _ if status.silent_since.is_some() => Some(td_string!(
            locale,
            agents.silent,
            minutes = AGENT_SILENCE_AFTER.as_secs() / 60
        )),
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
fn AgentAnswers(
    agent: ListedAgent,
    key: AgentKey,
    rows: AgentRowActions,
    open_session: Callback<()>,
) -> impl IntoView {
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
                    {move || t_string!(i18n, agents.retry_turn)}
                </Button>
            </div>
        }
        .into_any(),
        Some(AgentAnswerChoices::Typed) => view! {
            <p class="agents-answer-hint">
                {td_string!(i18n.get_locale_untracked(), agents.answer_typed)}
            </p>
            <div class="agents-answer-actions">
                <Button variant=ButtonVariant::Secondary on_click=open_session>
                    <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                    {t_string!(i18n, agents.open_terminal)}
                </Button>
            </div>
        }
        .into_any(),
        Some(AgentAnswerChoices::InSession) | None => {
            let hint = matches!(activity, AgentActivity::Waiting(_))
                .then(|| td_string!(i18n.get_locale_untracked(), agents.answer_in_session));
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

/// What the final message of the agent's finished turn asks, each question under its kind,
/// with a choice's options.
#[component]
fn AgentTurnQuestionList(questions: AgentTurnQuestions) -> impl IntoView {
    let i18n = use_i18n();
    let items = questions
        .as_slice()
        .iter()
        .map(|question| {
            let kind = match question {
                AgentTurnQuestion::Confirmation(_) => {
                    t_string!(i18n, agents.turn_question_confirmation).to_owned()
                }
                AgentTurnQuestion::Choice { .. } => {
                    t_string!(i18n, agents.turn_question_choice).to_owned()
                }
                AgentTurnQuestion::Open(_) => t_string!(i18n, agents.turn_question_open).to_owned(),
            };
            let options = question
                .options()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            let options = (!options.is_empty()).then(|| options.join(" · "));
            view! {
                <li class="agents-turn-question">
                    <span class="agents-turn-question-kind">{kind}</span>
                    <span class="agents-turn-question-text">{question.text().to_string()}</span>
                    {options
                        .map(|options| {
                            view! { <span class="agents-turn-question-options">{options}</span> }
                        })}
                </li>
            }
        })
        .collect::<Vec<_>>();
    view! {
        <ul class="agents-turn-questions" aria-label=move || t_string!(i18n, agents.turn_questions)>
            {items}
        </ul>
    }
}

/// The agent's first task as context: its ID and, once resolved, its title.
#[component]
fn AgentTaskContext(task: AgentTask) -> impl IntoView {
    let title = task.summary.map(|summary| summary.title.to_string());
    view! {
        <p class="agents-task">
            <span class="agents-task-id">{task.id.to_string()}</span>
            {title.map(|title| view! { <span class="agents-task-title">{title}</span> })}
        </p>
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
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
