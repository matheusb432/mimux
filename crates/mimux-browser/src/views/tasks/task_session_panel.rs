//! The panel that starts tasks as one `pwf session`: the tasks, the session's choices, the exact
//! command they make, and Start, over the bottom of the tasks sheet.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession, ProjectId,
    task_session::{AgentModelNameError, TaskSession},
};
use pwf_models::task::TaskId;

use super::{
    session_choices::SessionChoicesError,
    session_choices_control::{SessionChoicesControl, SessionOptionsReading},
    session_choices_form::{SessionChoiceMenu, SessionChoicesRows},
    start_task::{session_tasks, start_session},
};
use crate::shared::{
    grpc::module_status_message,
    toast::toast_context::ToastContext,
    ui::{button::Button, lucide_icon::LucideIcon},
};

/// Where started tasks run, what opens their session, and pwf's options as the sheet last read
/// them.
#[derive(Clone)]
pub(super) struct TaskStart {
    pub(super) project: ProjectId,
    pub(super) context: HostSession,
    pub(super) on_started: Callback<HostSession>,
    pub(super) session_options: SessionOptionsReading,
}

/// A task the panel starts, as its list names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SessionTask {
    pub(super) id: TaskId,
    pub(super) title: String,
}

/// Why the panel runs no command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CommandUnavailable {
    /// pwf could not take the tasks together, such as tasks of several projects.
    Tasks,
    Choices(SessionChoicesError),
}

impl CommandUnavailable {
    fn message(self, locale: Locale) -> &'static str {
        match self {
            Self::Tasks => td_string!(locale, tasks.session_unavailable),
            Self::Choices(SessionChoicesError::Model(AgentModelNameError::LeadingDash)) => {
                td_string!(locale, tasks.model_leading_dash)
            }
            Self::Choices(SessionChoicesError::Model(AgentModelNameError::NotOneLine)) => {
                td_string!(locale, tasks.model_not_one_line)
            }
            Self::Choices(SessionChoicesError::PromptNotOneLine) => {
                td_string!(locale, tasks.prompt_not_one_line)
            }
        }
    }
}

#[component]
pub(super) fn TaskSessionPanel(
    /// In the command's order.
    #[prop(into)]
    tasks: Signal<Vec<SessionTask>>,
    /// Unmarks a task; a panel without it keeps its tasks.
    #[prop(optional)]
    unmark: Option<Callback<TaskId>>,
    #[prop(into)] title: Signal<String>,
    /// Names what starts, beside Start.
    #[prop(into)]
    summary: Signal<String>,
    start: TaskStart,
    /// Closes the panel; a running start keeps it open.
    on_close: Callback<()>,
    /// Runs once the session starts, before it opens.
    #[prop(optional)]
    on_started: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let control = SessionChoicesControl::new(start.session_options);
    control.begin(client, i18n.get_locale_untracked());
    let menu = RwSignal::new(None);
    let starting = RwSignal::new(false);
    let session = Memo::new(move |_| {
        let ids = tasks.with(|tasks| tasks.iter().map(|task| task.id.clone()).collect::<Vec<_>>());
        let tasks = session_tasks(&ids).ok_or(CommandUnavailable::Tasks)?;
        let choices = control.choices().map_err(CommandUnavailable::Choices)?;
        Ok(TaskSession { tasks, choices })
    });
    let close = move || {
        if !starting.get_untracked() {
            on_close.run(());
        }
    };
    let on_started = on_started.unwrap_or_else(|| Callback::new(|()| {}));
    let run = start_tasks(session, control, starting, start, on_started);
    view! {
        <div class="task-session-scrim" aria-hidden="true" on:click=move |_| close()></div>
        <section class="task-session-panel" role="dialog" aria-label=move || title.get()>
            <header class="task-session-head">
                <h3 class="task-session-title">{move || title.get()}</h3>
                <button
                    type="button"
                    class="task-session-close"
                    aria-label=move || t_string!(i18n, common.close)
                    disabled=move || starting.get()
                    on:click=move |_| close()
                >
                    <LucideIcon icon=icondata::LuX size=18 />
                </button>
            </header>
            <div class="task-session-body" on:scroll=move |_| menu.set(None)>
                <ul class="task-session-tasks">
                    <For
                        each=move || tasks.get()
                        key=|task| task.id.clone()
                        children=move |task| view! { <PanelTask task unmark starting /> }
                    />
                </ul>
                <Show when=move || control.failure.with(Option::is_some)>
                    <p class="task-session-note" role="status">
                        {move || {
                            control
                                .failure
                                .get()
                                .map(|reason| {
                                    t_string!(i18n, tasks.choices_failed, reason = reason)
                                })
                        }}
                    </p>
                </Show>
                <SessionChoicesRows control menu disabled=starting />
                <pre
                    class="task-session-command"
                    class:task-session-command-unavailable=move || session.with(Result::is_err)
                >
                    <span class="task-session-prompt" aria-hidden="true">
                        "$ "
                    </span>
                    {move || {
                        let locale = i18n.get_locale();
                        session
                            .with(|session| match session {
                                Ok(session) => session.shell_line(),
                                Err(reason) => reason.message(locale).to_owned(),
                            })
                    }}
                </pre>
            </div>
            <footer class="task-session-foot">
                <span class="task-session-summary">
                    <b>{move || summary.get()}</b>
                    <span>{move || t_string!(i18n, tasks.session_where)}</span>
                </span>
                <Button
                    loading=starting
                    disabled=Signal::derive(move || session.with(Result::is_err))
                    on_click=run
                >
                    <LucideIcon icon=icondata::LuPlay size=16 />
                    {move || t_string!(i18n, tasks.start)}
                </Button>
            </footer>
            <SessionChoiceMenu control menu />
        </section>
    }
}

/// Runs the session once at a time: a started session's choices are remembered and it opens, and
/// a failure says why while the panel stays.
fn start_tasks(
    session: Memo<Result<TaskSession, CommandUnavailable>>,
    control: SessionChoicesControl,
    starting: RwSignal<bool>,
    start: TaskStart,
    on_started: Callback<()>,
) -> Callback<()> {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    Callback::new(move |()| {
        if starting.get_untracked() {
            return;
        }
        let Ok(session) = session.get_untracked() else {
            return;
        };
        starting.set(true);
        let (client, start) = (client.clone(), start.clone());
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let started = start_session(&client, &start.context, &start.project, &session).await;
            starting.try_set(false);
            match started {
                Ok(opened) => {
                    control.remember(&session.choices);
                    // Leaving the sheet while the session starts disposes the panel and what
                    // showed it.
                    on_started.try_run(());
                    start.on_started.try_run(opened);
                }
                Err(status) => {
                    let ids = session
                        .tasks
                        .ids()
                        .iter()
                        .map(AsRef::as_ref)
                        .collect::<Vec<&str>>()
                        .join(", ");
                    let reason = module_status_message(locale, &status);
                    toasts.error(td_string!(
                        locale,
                        tasks.start_failed,
                        id = ids,
                        reason = reason
                    ));
                }
            }
        });
    })
}

/// A task in the panel, with a button that unmarks it when the panel can.
#[component]
fn PanelTask(
    task: SessionTask,
    unmark: Option<Callback<TaskId>>,
    starting: RwSignal<bool>,
) -> impl IntoView {
    let shown_id = task.id.to_string();
    let id = task.id;
    view! {
        <li class="task-session-task">
            <span class="task-session-task-id">{shown_id}</span>
            <span class="task-session-task-title">{task.title}</span>
            {unmark.map(|unmark| view! { <UnmarkButton id=id.clone() unmark starting /> })}
        </li>
    }
}

#[component]
fn UnmarkButton(id: TaskId, unmark: Callback<TaskId>, starting: RwSignal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let label_id = id.to_string();
    view! {
        <button
            type="button"
            class="task-session-unmark"
            aria-label=move || t_string!(i18n, tasks.unmark, id = label_id.clone())
            disabled=move || starting.get()
            on:click=move |_| unmark.run(id.clone())
        >
            <LucideIcon icon=icondata::LuX size=15 />
        </button>
    }
}
