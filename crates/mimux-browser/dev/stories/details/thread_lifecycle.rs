//! Interactive lifecycle states with invented threads and the production presentation.

use std::collections::{HashMap, HashSet};

use holt_book::{story, variant};
use leptos::prelude::*;
use mimux_models::{
    HostSession,
    agents::{
        AgentActivity, AgentFailure, AgentHostName, AgentOwnerEpoch, AgentPending,
        AgentResumeCommand, AgentStatuses, AgentSubagents, AgentTaskIds, AgentThread,
        AgentThreadEnd, AgentThreadEndReason, AgentThreadHistory, AgentThreadHost,
        AgentThreadListing, AgentThreadReviewState, AgentThreadVersion, AgentTime,
        AgentWorkingDirectory, AgentsSnapshot,
        thread_zones::{LocalReview, LocalReviews},
    },
    apps::items::AppItemState,
    details::DetailsUrgency,
};

use super::{NOW_MICROS, agent, app_icon, minutes_ago, text};
use crate::{
    preview::ComponentPreview,
    shared::ui::{
        app_bar::AppBar,
        lucide_icon::LucideIcon,
        screen_body::{ScreenBody, ScreenBodyPresentation},
    },
    views::{
        agents::{
            agent_row::AgentRowActions,
            agent_thread_row::{AgentThreadRow, ThreadReviewActions},
            agent_threads::{ListedThread, ThreadReviewChoice, ThreadZone, list_threads},
            resume_confirmation::{ResumeConfirmation, ResumeDialogView, ResumePhase},
        },
        details::{
            app_item_row::AppItemRow,
            details_lifecycle::{ClosedThreadList, DetailsZone},
            details_project::{DetailsProject, DetailsSummarySegment, DetailsSummaryTone},
        },
    },
};

fn stored(session: &str, closed: bool) -> Option<AgentThreadListing> {
    let status = agent(session, None, AgentActivity::Working, 12)?.status;
    Some(AgentThreadListing {
        thread: AgentThread {
            key: status.thread,
            owner: AgentHostName::try_new("rig".to_owned()).ok()?,
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(1),
                activity_revision: status.activity_revision,
            },
            session: Some(status.session),
            pane: status.pane,
            working_directory: AgentWorkingDirectory::try_new("/work/harbor".to_owned()).ok(),
            claude_home: None,
            title: text("Finish the keyboard navigation audit"),
            tasks: AgentTaskIds::default(),
            activity: status.activity,
            typed_answer: None,
            turn_started_at: status.turn_started_at,
            activity_changed_at: minutes_ago(12),
            reported_at: minutes_ago(12),
            context: status.context,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: minutes_ago(30),
            ended: Some(AgentThreadEnd {
                at: minutes_ago(9),
                reason: AgentThreadEndReason::ProcessGone,
            }),
        },
        state: if closed {
            AgentThreadReviewState::Closed { at: minutes_ago(5) }
        } else {
            AgentThreadReviewState::AwaitingReview
        },
        stale: false,
    })
}

fn fixture() -> Option<(AgentsSnapshot, AgentThreadHistory)> {
    let local = vec![
        agent(
            "harbor",
            None,
            AgentActivity::Waiting(AgentPending::Input(text("Continue with the migration?")?)),
            4,
        )?
        .status,
        agent("harbor-2", None, AgentActivity::Done(None), 3)?.status,
        agent("harbor-3", None, AgentActivity::Working, 6)?.status,
        agent(
            "harbor-4",
            None,
            AgentActivity::Errored(AgentFailure {
                kind: text("Tool failed")?,
                message: text("The build could not finish."),
            }),
            7,
        )?
        .status,
    ];
    Some((
        AgentsSnapshot {
            local: AgentStatuses::try_new(local).ok()?,
            remote_hosts: Vec::new(),
        },
        AgentThreadHistory {
            unclosed: vec![stored("harbor-5", false)?],
            closed: vec![stored("birch-2", true)?],
            hosts: vec![AgentThreadHost {
                host: AgentHostName::try_new("rig".to_owned()).ok()?,
                closed_unlisted: false,
                sync: None,
            }],
        },
    ))
}

#[component]
fn ThreadDemo(
    #[prop(optional)] phase: Option<ResumePhase>,
    #[prop(optional)] wide: bool,
) -> impl IntoView {
    view! {
        <ComponentPreview wide>
            <ThreadDemoContent phase />
        </ComponentPreview>
    }
}

#[component]
fn ThreadDemoContent(phase: Option<ResumePhase>) -> impl IntoView {
    let data = StoredValue::new(fixture());
    let reviews = RwSignal::new(LocalReviews::default());
    let threads = Memo::new(move |_| {
        data.with_value(|data| {
            data.as_ref().map_or_else(Vec::new, |(snapshot, history)| {
                reviews.with(|reviews| list_threads(snapshot, Some(history), reviews))
            })
        })
    });
    let message = RwSignal::new(String::new());
    let rows = AgentRowActions {
        now: RwSignal::new(AgentTime::from_unix_micros(NOW_MICROS)).read_only(),
        answering: Signal::stored(HashSet::new()),
        open: Callback::new(move |session: HostSession| message.set(format!("Opened {session}"))),
        answer: Callback::new(move |_| message.set("Answered".to_owned())),
    };
    let review = ThreadReviewActions {
        pending: Signal::stored(HashSet::new()),
        errors: Signal::stored(HashMap::new()),
        review: Callback::new(
            move |(key, choice): (mimux_models::agents::AgentKey, ThreadReviewChoice)| {
                reviews.update(|reviews| {
                    reviews.record(
                        key.thread,
                        match choice {
                            ThreadReviewChoice::Close { revision } => LocalReview::Closed {
                                revision,
                                at: rows.now.get_untracked(),
                            },
                            ThreadReviewChoice::Reopen => LocalReview::Reopened,
                        },
                    );
                });
            },
        ),
    };
    let selected = RwSignal::new(None::<ResumeDialogView>);
    let open = RwSignal::new(false);
    let resume = Callback::new(move |thread: ListedThread| {
        if let Some(stored) = thread.resumable() {
            selected.set(Some(ResumeDialogView {
                title: stored.title.as_ref().map_or_else(
                    || thread.agent().status.session.to_string(),
                    ToString::to_string,
                ),
                host: stored.owner.to_string(),
                directory: stored
                    .working_directory
                    .as_ref()
                    .map_or_default(ToString::to_string),
                command: AgentResumeCommand::from_thread(stored).to_string(),
                phase: phase.unwrap_or(ResumePhase::Ready),
                error: (phase == Some(ResumePhase::CheckFailed))
                    .then(|| "Could not check the session. Try again.".to_owned()),
            }));
            open.set(true);
        }
    });
    if phase.is_some()
        && let Some(thread) = threads
            .get_untracked()
            .into_iter()
            .find(|thread| thread.resumable().is_some())
    {
        resume.run(thread);
    }
    let closed = Memo::new(move |_| {
        threads
            .get()
            .into_iter()
            .filter(|thread| matches!(thread.zone(), ThreadZone::Closed { .. }))
            .collect::<Vec<_>>()
    });
    view! {
        <div data-component-preview-fill data-details-story>
            <AppBar title="Home" />
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <ThreadStoryProject threads rows review resume />
                <ClosedThreadList count=Signal::derive(move || {
                    closed.with(Vec::len)
                })>
                    {move || {
                        closed
                            .get()
                            .into_iter()
                            .map(|thread| {
                                let project_label = Some(
                                    if thread.agent().status.session.as_ref().starts_with("birch") {
                                        "Birch"
                                    } else {
                                        "Harbor"
                                    }
                                        .to_owned(),
                                );
                                view! {
                                    <AgentThreadRow
                                        thread
                                        rows
                                        review
                                        on_resume=resume
                                        project_label
                                    />
                                }
                            })
                            .collect_view()
                    }}
                </ClosedThreadList>
                <p data-story-action>{move || message.get()}</p>
            </ScreenBody>
            <ResumeConfirmation
                view=selected.into()
                open
                on_close=Callback::new(move |()| selected.set(None))
                on_confirm=Callback::new(move |()| {
                    open.set(false);
                    message.set("Resume confirmed".to_owned());
                })
            />
        </div>
    }
}

#[component]
fn ThreadStoryProject(
    threads: Memo<Vec<ListedThread>>,
    rows: AgentRowActions,
    review: ThreadReviewActions,
    resume: Callback<ListedThread>,
) -> impl IntoView {
    view! {
        <DetailsProject
            name="Harbor".to_owned()
            mark=ViewFn::from(|| view! { <LucideIcon icon=icondata::LuFolder size=20 /> })
            summary=vec![
                DetailsSummarySegment {
                    text: "Thread lifecycle".to_owned(),
                    tone: DetailsSummaryTone::Plain,
                },
            ]
            needs_you=2
            has_entries=true
            on_open=Some(Callback::new(|()| {}))
        >
            {[DetailsUrgency::NeedsYou, DetailsUrgency::ToReview, DetailsUrgency::Working]
                .into_iter()
                .map(move |urgency| {
                    let listed = Memo::new(move |_| {
                        threads
                            .get()
                            .into_iter()
                            .filter(|thread| thread.zone().urgency() == Some(urgency))
                            .collect::<Vec<_>>()
                    });
                    view! {
                        <DetailsZone urgency count=Signal::derive(move || listed.with(Vec::len))>
                            {move || {
                                listed
                                    .get()
                                    .into_iter()
                                    .map(|thread| {
                                        view! {
                                            <AgentThreadRow thread rows review on_resume=resume />
                                        }
                                    })
                                    .collect_view()
                            }}
                        </DetailsZone>
                    }
                })
                .collect_view()}
            <DetailsZone urgency=DetailsUrgency::Settled count=Signal::stored(1)>
                <AppItemRow
                    icon=Signal::stored(app_icon())
                    title="Navigation audition".to_owned()
                    detail="Pick sent".to_owned()
                    state=AppItemState::Done
                    since=Signal::stored(Some("done 2m ago".to_owned()))
                    on_open=Callback::new(|()| {})
                />
            </DetailsZone>
        </DetailsProject>
    }
}

#[variant]
fn review_and_history() -> AnyView {
    view! { <ThreadDemo /> }.into_any()
}
#[variant]
fn desktop() -> AnyView {
    view! { <ThreadDemo wide=true /> }.into_any()
}
#[variant]
fn resume() -> AnyView {
    view! { <ThreadDemo phase=ResumePhase::Ready /> }.into_any()
}
#[variant]
fn checking() -> AnyView {
    view! { <ThreadDemo phase=ResumePhase::Checking /> }.into_any()
}
#[variant]
fn running() -> AnyView {
    view! { <ThreadDemo phase=ResumePhase::SessionRuns /> }.into_any()
}
#[variant]
fn failed_check() -> AnyView {
    view! { <ThreadDemo phase=ResumePhase::CheckFailed /> }.into_any()
}
#[variant]
fn resuming() -> AnyView {
    view! { <ThreadDemo phase=ResumePhase::Resuming /> }.into_any()
}

#[story(id = "thread-lifecycle", name = "Thread lifecycle")]
const THREAD_LIFECYCLE: () = &[
    review_and_history,
    desktop,
    resume,
    checking,
    running,
    failed_check,
    resuming,
];
