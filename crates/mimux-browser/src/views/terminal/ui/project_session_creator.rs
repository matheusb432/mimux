//! Project-local terminal session creation that opens the first selected session.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::{Project, SessionName};
use mimux_ui_contracts::test_ids;

use super::super::{
    api::create_project_terminal_sessions::create_project_terminal_sessions,
    available_terminal_sessions::AvailableTerminalSessionsContext,
};
use crate::shared::{
    error::log_error,
    toast::toast_context::ToastContext,
    ui::{
        button::{Button, ButtonSize, ButtonVariant},
        checkbox::Checkbox,
        selection_dropdown::SelectionDropdown,
    },
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct ProjectSessionCreatorContext {
    open: RwSignal<bool>,
    project: RwSignal<Option<Project>>,
    selected: RwSignal<Vec<SessionName>>,
    creating: RwSignal<bool>,
}

impl ProjectSessionCreatorContext {
    pub(in crate::views::terminal) fn can_open(
        self,
        project: &Project,
        available_session_names: &[SessionName],
    ) -> bool {
        !self.creating.get()
            && project
                .mux_session_name()
                .additional_session_names()
                .iter()
                .any(|session_name| !available_session_names.contains(session_name))
    }

    pub(in crate::views::terminal) fn open(
        self,
        project: Project,
        available_session_names: &[SessionName],
    ) {
        if !self.can_open(&project, available_session_names) {
            return;
        }
        self.selected.set(Vec::new());
        self.project.set(Some(project));
        self.open.set(true);
    }

    fn dismiss(self) {
        if self.creating.get_untracked() {
            return;
        }
        self.open.set(false);
        self.project.set(None);
        self.selected.set(Vec::new());
    }

    fn contains_selected(self, session_name: &SessionName) -> bool {
        self.selected
            .with(|selected| selected.contains(session_name))
    }

    fn update_selection(
        selection: &mut Vec<SessionName>,
        session_name: SessionName,
        selected: bool,
    ) {
        match (selected, selection.contains(&session_name)) {
            (true, false) => selection.push(session_name),
            (false, _) => selection.retain(|existing| existing != &session_name),
            (true, true) => {}
        }
    }

    fn select(self, session_name: SessionName, selected: bool) {
        self.selected.update(|selection| {
            Self::update_selection(selection, session_name, selected);
        });
    }
}

pub(in crate::views::terminal) fn provide_project_session_creator() {
    provide_context(ProjectSessionCreatorContext {
        open: RwSignal::new(false),
        project: RwSignal::new(None),
        selected: RwSignal::new(Vec::new()),
        creating: RwSignal::new(false),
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
                creator
                    .project
                    .get()
                    .map(|project| view! { <ProjectSessionCreatorPanel project /> })
            }}
        </Show>
    }
}

#[component]
fn ProjectSessionCreatorPanel(project: Project) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionCreatorContext>();
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let app_navigation = crate::app::application_navigation::use_app_navigation();
    let [first_candidate, second_candidate] = project.mux_session_name().additional_session_names();
    let first_exists_name = first_candidate.clone();
    let second_exists_name = second_candidate.clone();
    let first_exists =
        Signal::derive(move || available_terminal_sessions.contains(&first_exists_name));
    let second_exists =
        Signal::derive(move || available_terminal_sessions.contains(&second_exists_name));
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
    let project_id = project.id().clone();
    let submit = Callback::new(move |()| {
        if creator.creating.get_untracked() {
            return;
        }
        let selected = creator.selected.get_untracked();
        let Some(created_session) = selected.first().cloned() else {
            return;
        };
        creator.creating.set(true);
        let grpc_client = grpc_client.clone();
        let project_id = project_id.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result =
                create_project_terminal_sessions(&grpc_client, &project_id, &selected).await;
            creator.creating.set(false);
            available_terminal_sessions.refetch();
            match result {
                Ok(()) => {
                    creator.dismiss();
                    let separator = td_string!(locale, project_session_creator.joiner).to_owned();
                    let sessions = selected
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(&separator);
                    toasts.success(td_string!(
                        locale,
                        project_session_creator.created,
                        sessions = sessions.as_str()
                    ));
                    app_navigation.terminal.terminal(created_session);
                }
                Err(error) => {
                    log_error("creating project terminal sessions failed", error);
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
            <SelectionDropdown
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
            </SelectionDropdown>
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
fn ProjectSessionCreationOption(name: SessionName, exists: Signal<bool>) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionCreatorContext>();
    let checked_name = name.clone();
    let changed_name = name.clone();
    let accessible_name = name.to_string();
    let test_id = test_ids::project_session_creation_option(name.as_ref());
    let checked = Signal::derive(move || exists.get() || creator.contains_selected(&checked_name));
    let disabled = Signal::derive(move || exists.get() || creator.creating.get());

    view! {
        <Checkbox
            attr:data-testid=test_id
            checked
            disabled
            aria_label=accessible_name
            on_change=Callback::new(move |selected| {
                if !exists.get_untracked() {
                    creator.select(changed_name.clone(), selected);
                }
            })
        >
            <span class="min-w-0 flex-1">
                <span class="block font-mono text-sm font-semibold">{name.to_string()}</span>
                <span class="mt-0.5 block text-xs text-faint">
                    {move || {
                        if exists.get() {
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
