use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;

use crate::shared::ui::{
    dialog::{DialogActions, DialogModal, DialogRoot},
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ResumePhase {
    Checking,
    Ready,
    SessionRuns,
    Resuming,
    CheckFailed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResumeDialogView {
    pub(crate) title: String,
    pub(crate) host: String,
    pub(crate) directory: String,
    pub(crate) command: String,
    pub(crate) phase: ResumePhase,
    pub(crate) error: Option<String>,
}

#[component]
pub(crate) fn ResumeConfirmation(
    view: Signal<Option<ResumeDialogView>>,
    open: RwSignal<bool>,
    on_confirm: Callback<()>,
    on_close: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let phase = Signal::derive(move || view.with(|view| view.as_ref().map(|view| view.phase)));
    let busy = Signal::derive(move || {
        matches!(
            phase.get(),
            Some(ResumePhase::Checking | ResumePhase::Resuming)
        )
    });
    let label = Signal::derive(move || match phase.get() {
        Some(ResumePhase::SessionRuns) => t_string!(i18n, agents.thread_open).to_owned(),
        Some(ResumePhase::CheckFailed) => t_string!(i18n, agents.thread_retry).to_owned(),
        _ => t_string!(i18n, agents.thread_resume).to_owned(),
    });
    view! {
        <DialogRoot open>
            <DialogModal
                title=Signal::derive(move || {
                    if phase.get() == Some(ResumePhase::SessionRuns) {
                        t_string!(i18n, agents.thread_session_runs).to_owned()
                    } else {
                        t_string!(i18n, agents.thread_resume_title).to_owned()
                    }
                })
                description=""
                close_label=td_string!(i18n.get_locale_untracked(), common.close)
                close_disabled=Signal::derive(move || phase.get() == Some(ResumePhase::Resuming))
                on_close
            >
                <div class="agents-resume">
                    <strong class="agents-resume-title">
                        {move || view.with(|view| view.as_ref().map(|view| view.title.clone()))}
                    </strong>
                    <p>
                        {move || {
                            if phase.get() == Some(ResumePhase::SessionRuns) {
                                t_string!(i18n, agents.thread_session_runs_description).to_owned()
                            } else {
                                t_string!(i18n, agents.thread_resume_description).to_owned()
                            }
                        }}
                    </p>
                    <dl>
                        <dt>{t_string!(i18n, agents.thread_host)}</dt>
                        <dd>
                            {move || view.with(|view| view.as_ref().map(|view| view.host.clone()))}
                        </dd>
                        <dt>{t_string!(i18n, agents.thread_directory)}</dt>
                        <dd class="agents-resume-directory">
                            {move || {
                                view.with(|view| view.as_ref().map(|view| view.directory.clone()))
                            }}
                        </dd>
                        <Show when=move || phase.get() != Some(ResumePhase::SessionRuns)>
                            <dt>{t_string!(i18n, agents.thread_command)}</dt>
                            <dd>
                                <code>
                                    {move || {
                                        view.with(|view| {
                                            view.as_ref().map(|view| view.command.clone())
                                        })
                                    }}
                                </code>
                            </dd>
                        </Show>
                    </dl>
                    <Show when=move || phase.get() == Some(ResumePhase::Checking)>
                        <p role="status">{t_string!(i18n, agents.thread_checking)}</p>
                    </Show>
                    {move || {
                        view.with(|view| view.as_ref().and_then(|view| view.error.clone()))
                            .map(|error| {
                                view! {
                                    <p class="agents-thread-error" role="alert">
                                        {error}
                                    </p>
                                }
                            })
                    }}
                </div>
                <DialogActions slot:actions>
                    <IconButton
                        on_click=on_confirm
                        aria_label_signal=label
                        aria_busy=busy
                        variant=IconButtonVariant::Primary
                    >
                        <LucideIcon icon=icondata::LuRotateCcw size=20 />
                    </IconButton>
                </DialogActions>
            </DialogModal>
        </DialogRoot>
    }
}
