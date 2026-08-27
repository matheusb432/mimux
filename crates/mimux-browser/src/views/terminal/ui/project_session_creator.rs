//! Project-local multiplexer session creation without terminal navigation.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::{ProjectMuxSessions, SessionName};
use mimux_ui_contracts::test_ids;

use super::super::{
    api::project_mux_sessions::create_project_mux_sessions,
    project_mux_sessions::ProjectMuxSessionsContext,
};
use crate::shared::{
    grpc::log_request_error,
    toast::toast_context::ToastContext,
    ui::{
        button::{Button, ButtonSize, ButtonVariant},
        checkbox::Checkbox,
        checkbox_dropdown::CheckboxDropdown,
    },
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct ProjectSessionCreatorContext {
    open: RwSignal<bool>,
    group: RwSignal<Option<ProjectMuxSessions>>,
    selected: RwSignal<Vec<SessionName>>,
    creating: RwSignal<bool>,
    active_session: RwSignal<Option<SessionName>>,
}

impl ProjectSessionCreatorContext {
    pub(in crate::views::terminal) fn can_open(self, group: &ProjectMuxSessions) -> bool {
        !self.creating.get()
            && group
                .creation_session_names()
                .iter()
                .any(|session_name| !group.contains(session_name))
    }

    pub(in crate::views::terminal) fn open(
        self,
        group: ProjectMuxSessions,
        active_session: SessionName,
    ) {
        if !self.can_open(&group) {
            return;
        }
        self.selected.set(Vec::new());
        self.active_session.set(Some(active_session));
        self.group.set(Some(group));
        self.open.set(true);
    }

    fn dismiss(self) {
        if self.creating.get_untracked() {
            return;
        }
        self.open.set(false);
        self.group.set(None);
        self.selected.set(Vec::new());
        self.active_session.set(None);
    }

    fn contains_selected(self, session_name: &SessionName) -> bool {
        self.selected
            .with(|selected| selected.contains(session_name))
    }

    fn select(self, session_name: SessionName, selected: bool) {
        self.selected.update(|selection| {
            if selected {
                if !selection.contains(&session_name) {
                    selection.push(session_name);
                }
            } else {
                selection.retain(|existing| existing != &session_name);
            }
        });
    }
}

pub(in crate::views::terminal) fn provide_project_session_creator() {
    provide_context(ProjectSessionCreatorContext {
        open: RwSignal::new(false),
        group: RwSignal::new(None),
        selected: RwSignal::new(Vec::new()),
        creating: RwSignal::new(false),
        active_session: RwSignal::new(None),
    });
}

#[component]
pub(in crate::views::terminal) fn ProjectSessionCreator() -> impl IntoView {
    let creator = expect_context::<ProjectSessionCreatorContext>();

    view! {
        <Show when=move || {
            creator.open.get()
        }>
            {move || {
                creator.group.get().map(|group| view! { <ProjectSessionCreatorPanel group /> })
            }}
        </Show>
    }
}

#[component]
fn ProjectSessionCreatorPanel(group: ProjectMuxSessions) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionCreatorContext>();
    let project_mux_sessions = expect_context::<ProjectMuxSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let [first_candidate, second_candidate] = group.creation_session_names();
    let first_exists = group.contains(&first_candidate);
    let second_exists = group.contains(&second_candidate);
    let selection_summary = Signal::derive(move || {
        let count = creator.selected.with(Vec::len);
        if count == 0 {
            t_string!(i18n, project_session_creator.selected_empty).to_owned()
        } else {
            td_string!(
                i18n.get_locale(),
                project_session_creator.selected,
                count = count
            )
        }
    });
    let selection_empty = Signal::derive(move || creator.selected.with(Vec::is_empty));
    let creating = Signal::derive(move || creator.creating.get());
    let create_label = move || {
        let count = creator.selected.with(Vec::len);
        if count == 0 {
            t_string!(i18n, project_session_creator.create_selected).to_owned()
        } else {
            td_string!(
                i18n.get_locale(),
                project_session_creator.create_count,
                count = count
            )
        }
    };
    let project_id = group.project_id().clone();
    let canonical_name = SessionName::from(group.canonical_session_name().clone());
    let submit = Callback::new(move |()| {
        if creator.creating.get_untracked() {
            return;
        }
        let selected = creator.selected.get_untracked();
        if selected.is_empty() {
            return;
        }
        creator.creating.set(true);
        let grpc_client = grpc_client.clone();
        let project_id = project_id.clone();
        let active_session = creator
            .active_session
            .get_untracked()
            .unwrap_or_else(|| canonical_name.clone());
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result =
                create_project_mux_sessions(&grpc_client, &project_id, selected.clone()).await;
            creator.creating.set(false);
            match result {
                Ok(()) => {
                    creator.dismiss();
                    project_mux_sessions.refetch();
                    let separator = td_string!(locale, project_session_creator.joiner).to_owned();
                    let sessions = selected
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(&separator);
                    toasts.success(td_string!(
                        locale,
                        project_session_creator.created,
                        sessions = sessions.as_str(),
                        active_session = active_session.as_ref()
                    ));
                }
                Err(error) => {
                    log_request_error("creating project multiplexer sessions failed", &error);
                    toasts.error(
                        td_string!(locale, terminal_errors.create_session_failed).to_owned(),
                    );
                }
            }
        });
    });

    view! {
        <div
            data-testid=test_ids::PROJECT_SESSION_CREATOR.value()
            class="absolute inset-x-3 top-16 z-(--z-popover) rounded-2xl border border-line bg-bg p-3 shadow-dialog"
        >
            <div class="mb-3">
                <h3 class="text-sm font-bold text-text">
                    {move || t_string!(i18n, project_session_creator.title)}
                </h3>
                <p class="mt-1 text-xs text-dim">
                    {move || t_string!(i18n, project_session_creator.description)}
                </p>
            </div>
            <CheckboxDropdown
                label=t_string!(i18n, project_session_creator.sessions)
                selection_summary
                open_initial=true
                disabled=creating
            >
                <div class="flex flex-col gap-1.5 p-2.5">
                    <ProjectSessionCreationOption
                        name=first_candidate.clone()
                        exists=first_exists
                    />
                    <ProjectSessionCreationOption
                        name=second_candidate.clone()
                        exists=second_exists
                    />
                </div>
            </CheckboxDropdown>
            <div class="mt-3 flex justify-end gap-2">
                <Button
                    size=ButtonSize::Compact
                    variant=ButtonVariant::Ghost
                    disabled=creating
                    on_click=Callback::new(move |()| creator.dismiss())
                >
                    {move || t_string!(i18n, common.cancel)}
                </Button>
                <Button
                    size=ButtonSize::Compact
                    disabled=selection_empty
                    loading=creating
                    on_click=submit
                >
                    {create_label}
                </Button>
            </div>
        </div>
    }
}

#[component]
fn ProjectSessionCreationOption(name: SessionName, exists: bool) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionCreatorContext>();
    let checked_name = name.clone();
    let changed_name = name.clone();
    let accessible_name = name.to_string();
    let test_id = test_ids::project_session_creation_option(name.as_ref());
    let checked = Signal::derive(move || exists || creator.contains_selected(&checked_name));
    let disabled = Signal::derive(move || exists || creator.creating.get());

    view! {
        <Checkbox
            attr:data-testid=test_id
            checked
            disabled
            aria_label=accessible_name
            on_change=Callback::new(move |selected| {
                if !exists {
                    creator.select(changed_name.clone(), selected);
                }
            })
        >
            <span class="min-w-0 flex-1">
                <span class="block font-mono text-sm font-semibold">{name.to_string()}</span>
                <span class="mt-0.5 block text-xs text-faint">
                    {move || {
                        if exists {
                            t_string!(i18n, project_session_creator.already_exists)
                        } else {
                            t_string!(i18n, project_session_creator.available)
                        }
                    }}
                </span>
            </span>
        </Checkbox>
    }
}
