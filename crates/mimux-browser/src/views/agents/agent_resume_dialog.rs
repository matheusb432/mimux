use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    HostSession,
    agents::{AgentKey, AgentResumeCommand},
};
use mimux_wire::agents::AgentResumeRequest;

use super::{
    agent_threads::ListedThread,
    api::threads::resume_thread,
    resume_confirmation::{ResumeConfirmation, ResumeDialogView, ResumePhase},
    thread_review::thread_error_message,
};
use crate::{
    shared::grpc::report_request_error,
    views::terminal::api::check_terminal_session::check_terminal_session,
};

type SessionCheck = LocalResource<Option<(AgentKey, Result<bool, String>)>>;

#[derive(Clone, Copy)]
struct ResumeAttempt {
    selected: RwSignal<Option<ListedThread>>,
    open: RwSignal<bool>,
    resuming: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    liveness: SessionCheck,
}

impl ResumeAttempt {
    fn start(
        self,
        client: MimuxClient,
        key: AgentKey,
        locale: Locale,
        on_created: Callback<HostSession>,
    ) {
        self.error.set(None);
        self.resuming.set(true);
        // The key names the feed's own box with no host; the resume goes to the box the app calls.
        let host = expect_context::<super::agents_feed::AgentsContext>()
            .gateway_untracked()
            .absolute_host(key.host.clone());
        spawn_local(async move {
            let request = AgentResumeRequest {
                host: client.gateway_machine().relative_host(host.as_ref()),
                thread: key.thread.clone(),
            };
            let result = resume_thread(&client, &request).await;
            if !self
                .selected
                .try_with_untracked(|selected| {
                    selected.as_ref().is_some_and(|thread| thread.key() == key)
                })
                .unwrap_or(false)
            {
                return;
            }
            self.resuming.try_set(false);
            match result {
                Ok(resumed) => {
                    let session = match host {
                        Some(host) => HostSession::remote(host, resumed.session),
                        None => HostSession::local(resumed.session),
                    };
                    self.open.set(false);
                    on_created.run(session);
                }
                Err(failure) => {
                    self.error.set(Some(thread_error_message(locale, &failure)));
                    self.liveness.set(None);
                    self.liveness.refetch();
                }
            }
        });
    }
}

/// Names a listed thread's session absolutely, as the feed that lists it names its own box's
/// sessions with no host.
fn thread_session_opener() -> impl Fn(&ListedThread) -> HostSession + Copy {
    let agents = expect_context::<super::agents_feed::AgentsContext>();
    move |thread| {
        agents
            .gateway_untracked()
            .absolute_session(thread.agent().hosted().session())
    }
}

#[component]
pub(crate) fn AgentResumeDialog(
    selected: RwSignal<Option<ListedThread>>,
    open: RwSignal<bool>,
    on_open: Callback<HostSession>,
    on_created: Callback<HostSession>,
) -> impl IntoView {
    let i18n = use_i18n();
    let (client, thread_session) = (expect_context::<MimuxClient>(), thread_session_opener());
    let checking_client = client.clone();
    let liveness = LocalResource::new(move || {
        let selected = selected.get();
        let client = checking_client.clone();
        let locale = i18n.get_locale_untracked();
        async move {
            let thread = selected?;
            let result = check_terminal_session(&client, &thread_session(&thread))
                .await
                .map_err(|error| {
                    report_request_error(
                        "checking a thread's session failed",
                        locale,
                        &error,
                        |locale, _| td_string!(locale, agents.thread_check_failed).to_owned(),
                    )
                });
            Some((thread.key(), result))
        }
    });
    let resuming = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let checked = Memo::new(move |_| {
        let thread = selected.get()?;
        let (key, result) = liveness.get().flatten()?;
        (key == thread.key()).then_some(result)
    });
    let view = Signal::derive(move || {
        let selected = selected.get()?;
        let thread = selected.resumable()?;
        let phase = if resuming.get() {
            ResumePhase::Resuming
        } else {
            match checked.get() {
                None => ResumePhase::Checking,
                Some(Ok(false)) => ResumePhase::Ready,
                Some(Ok(true)) => ResumePhase::SessionRuns,
                Some(Err(_)) => ResumePhase::CheckFailed,
            }
        };
        Some(ResumeDialogView {
            title: thread.title.as_ref().map_or_else(
                || selected.agent().status.session.to_string(),
                ToString::to_string,
            ),
            host: thread.owner.to_string(),
            directory: thread.working_directory.as_ref()?.to_string(),
            command: AgentResumeCommand::from_thread(thread).to_string(),
            phase,
            error: error.get().or_else(|| checked.get().and_then(Result::err)),
        })
    });
    let attempt = ResumeAttempt {
        selected,
        open,
        resuming,
        error,
        liveness,
    };
    let confirm = Callback::new(move |()| {
        if resuming.get_untracked() {
            return;
        }
        let Some(thread) = selected.get_untracked() else {
            return;
        };
        match checked.get_untracked() {
            None => {}
            Some(Err(_)) => {
                liveness.set(None);
                liveness.refetch();
            }
            Some(Ok(true)) => {
                open.set(false);
                on_open.run(thread_session(&thread));
            }
            Some(Ok(false)) => {
                attempt.start(
                    client.clone(),
                    thread.key(),
                    i18n.get_locale_untracked(),
                    on_created,
                );
            }
        }
    });
    view! {
        <ResumeConfirmation
            view
            open
            on_confirm=confirm
            on_close=Callback::new(move |()| {
                selected.set(None);
                error.set(None);
                liveness.set(None);
            })
        />
    }
}
