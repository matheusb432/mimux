use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::agents::{AgentActivity, AgentKey};

use super::{
    agent_row::{AgentRow, AgentRowActions},
    agent_threads::{ListedThread, ThreadReviewChoice, ThreadZone},
};
use crate::shared::ui::{icon_button::IconButton, lucide_icon::LucideIcon};

#[derive(Clone, Copy)]
pub(crate) struct ThreadReviewActions {
    pub(crate) pending: Signal<HashSet<AgentKey>>,
    pub(crate) errors: Signal<HashMap<AgentKey, String>>,
    pub(crate) review: Callback<(AgentKey, ThreadReviewChoice)>,
}

#[component]
pub(crate) fn AgentThreadRow(
    thread: ListedThread,
    rows: AgentRowActions,
    review: ThreadReviewActions,
    on_resume: Callback<ListedThread>,
    #[prop(optional_no_strip)] project_label: Option<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let key = thread.key();
    let choice = match thread.zone() {
        ThreadZone::Closed { .. } => Some(ThreadReviewChoice::Reopen),
        ThreadZone::ToReview => Some(ThreadReviewChoice::Close {
            revision: thread.agent().status.activity_revision,
        }),
        ThreadZone::NeedsOwner
            if matches!(thread.agent().status.activity, AgentActivity::Errored(_))
                && thread.agent().status.live_subagents == 0 =>
        {
            Some(ThreadReviewChoice::Close {
                revision: thread.agent().status.activity_revision,
            })
        }
        ThreadZone::NeedsOwner | ThreadZone::Working => None,
    };
    let busy = {
        let key = key.clone();
        Signal::derive(move || review.pending.with(|pending| pending.contains(&key)))
    };
    let notice = {
        let key = key.clone();
        Signal::derive(move || review.errors.with(|errors| errors.get(&key).cloned()))
    };
    let can_resume = thread.resumable().is_some();
    let controls = (choice.is_some() || can_resume).then(|| {
        let key = key.clone();
        let resumed = thread.clone();
        ViewFn::from(move || {
            let key = key.clone();
            let resumed = resumed.clone();
            view! {
                {can_resume
                    .then(|| {
                        view! {
                            <IconButton
                                subdued=true
                                disabled=busy
                                aria_label_signal=Signal::derive(move || {
                                    t_string!(i18n, agents.thread_resume).to_owned()
                                })
                                attr:data-thread-action="resume"
                                on_click=Callback::new(move |()| on_resume.run(resumed.clone()))
                            >
                                <LucideIcon icon=icondata::LuRotateCcw size=18 />
                            </IconButton>
                        }
                    })}
                {choice
                    .map(|choice| {
                        view! {
                            <IconButton
                                subdued=true
                                aria_busy=busy
                                aria_label_signal=Signal::derive(move || {
                                    if choice == ThreadReviewChoice::Reopen {
                                        t_string!(i18n, agents.thread_reopen).to_owned()
                                    } else {
                                        t_string!(i18n, agents.thread_close).to_owned()
                                    }
                                })
                                on_click=Callback::new(move |()| {
                                    review.review.run((key.clone(), choice));
                                })
                            >
                                <LucideIcon
                                    icon=if choice == ThreadReviewChoice::Reopen {
                                        icondata::LuUndo2
                                    } else {
                                        icondata::LuCheck
                                    }
                                    size=18
                                />
                            </IconButton>
                        }
                    })}
            }
        })
    });
    view! { <AgentRow agent=thread.agent().clone() key rows thread controls project_label notice /> }
}
