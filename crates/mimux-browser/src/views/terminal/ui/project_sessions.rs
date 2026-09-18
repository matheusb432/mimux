mod session_deletion;

use leptos::{html, prelude::*, tachys::html::node_ref::NodeRefContainer, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use leptos_use::{UseElementBoundingReturn, use_element_bounding};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::{Project, SessionName};
use mimux_ui_contracts::test_ids;

use super::super::{
    api::create_project_terminal_sessions::create_project_terminal_sessions,
    available_terminal_sessions::AvailableTerminalSessionsContext,
    terminal_state::TerminalSessionsContext,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        error::log_error,
        ui::{
            disclosure::{Disclosure, use_disclosure_with_initial},
            lucide_icon::LucideIcon,
            settings_row::{SettingsRow, SettingsRowPresentation},
        },
    },
    views::projects::api::query::use_list_projects,
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct ProjectSessionsContext {
    disclosure: Disclosure,
    tab: NodeRef<html::Div>,
    project: RwSignal<Option<Project>>,
    pending: RwSignal<bool>,
}

impl ProjectSessionsContext {
    pub(super) fn track_active_tab(
        self,
        active: Memo<bool>,
        tab: NodeRef<html::Div>,
        trigger: NodeRef<html::Button>,
    ) {
        Effect::new(move |_| {
            if !active.get() {
                return;
            }
            if let Some(tab) = tab.get() {
                self.tab.load(&tab);
            }
            if let Some(trigger) = trigger.get() {
                self.disclosure.trigger_ref().load(&trigger);
            }
        });
    }

    pub(in crate::views::terminal) fn can_open(self) -> bool {
        !self.pending.get()
    }

    pub(in crate::views::terminal) fn open(self, project: Project) {
        if self.can_open() {
            self.project.set(Some(project));
            self.disclosure.open();
        }
    }
}

pub(in crate::views::terminal) fn provide_project_sessions() {
    provide_context(ProjectSessionsContext {
        disclosure: use_disclosure_with_initial(false),
        tab: NodeRef::new(),
        project: RwSignal::new(None),
        pending: RwSignal::new(false),
    });
}

#[component]
pub(in crate::views::terminal) fn ProjectSessions() -> impl IntoView {
    let creator = expect_context::<ProjectSessionsContext>();
    view! {
        <Show when=move || {
            creator.disclosure.is_open()
        }>
            {move || creator.project.get().map(|project| view! { <ProjectSessionsMenu project /> })}
        </Show>
    }
}

#[component]
fn ProjectSessionsMenu(project: Project) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionsContext>();
    let projects = use_list_projects();
    let delete = session_deletion::use_delete_terminal_session(creator.pending, creator.disclosure);
    let candidates = StoredValue::new(project.mux_session_name().allowed_session_names());
    let project = StoredValue::new(project);
    let UseElementBoundingReturn { bottom, left, .. } = use_element_bounding(creator.tab);
    let menu = creator.disclosure.container_ref();
    menu.on_load(|menu| {
        let _ = menu.focus();
    });
    view! {
        <div
            node_ref=menu
            class="terminal-sessions-menu"
            style:top=move || format!("{}px", bottom.get())
            style:left=move || format!("clamp(0.75rem, {}px, calc(100vw - 18.75rem))", left.get())
            data-testid=test_ids::PROJECT_SESSION_CREATOR.value()
            role="group"
            tabindex="-1"
            aria-label=t_string!(i18n, project_sessions.title)
            aria-busy=move || creator.pending.get().to_string()
            on:keydown=move |event| creator.disclosure.close_on_escape(&event)
        >
            <For
                each=move || {
                    projects
                        .get()
                        .and_then(Result::ok)
                        .map(|projects| {
                            candidates
                                .get_value()
                                .into_iter()
                                .filter(|name| {
                                    !projects
                                        .iter()
                                        .any(|other| {
                                            other.is_enabled() && other.id() != project.get_value().id()
                                                && SessionName::from(other.mux_session_name().clone())
                                                    == *name
                                        })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                }
                key=SessionName::clone
                children=move |name| {
                    view! { <ProjectSessionRow project=project.get_value() name delete /> }
                }
            />
        </div>
    }
}

#[component]
fn ProjectSessionRow(
    project: Project,
    name: SessionName,
    delete: Callback<SessionName>,
) -> impl IntoView {
    let i18n = use_i18n();
    let creator = expect_context::<ProjectSessionsContext>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let navigation = use_app_navigation();
    let error = RwSignal::new(None::<String>);
    let name = StoredValue::new(name);
    let exists = Signal::derive(move || available.contains(&name.get_value()));
    let create = Callback::new(move |()| {
        if creator.pending.get_untracked() {
            return;
        }
        creator.pending.set(true);
        error.set(None);
        let grpc_client = grpc_client.clone();
        let project_id = project.id().clone();
        let session_name = name.get_value();
        spawn_local(async move {
            let result = create_project_terminal_sessions(
                &grpc_client,
                &project_id,
                std::slice::from_ref(&session_name),
            )
            .await;
            creator.pending.try_set(false);
            available.refetch();
            if !creator.disclosure.is_open_untracked() {
                return;
            }
            match result {
                Ok(()) => {
                    sessions.retry_terminal(&session_name);
                    navigation.terminal.terminal(session_name);
                }
                Err(cause) => {
                    log_error("creating project terminal session failed", cause);
                    error.try_set(Some(
                        t_string!(i18n, terminal_errors.create_session_failed).to_owned(),
                    ));
                }
            }
        });
    });
    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            disabled=Signal::derive(move || {
                creator.pending.get() || !matches!(available.session_names(), Some(Ok(_)))
            })
            on_click=Callback::new(move |()| {
                if exists.get_untracked() {
                    delete.run(name.get_value());
                } else {
                    create.run(());
                }
            })
        >
            <span class="flex items-center gap-3" class:text-danger=move || exists.get()>
                <span aria-hidden="true">
                    {move || {
                        view! {
                            <LucideIcon
                                icon=if exists.get() {
                                    icondata::LuTrash2
                                } else {
                                    icondata::LuPlus
                                }
                                size=18
                            />
                        }
                    }}
                </span>
                <span class="min-w-0 break-all">
                    {move || {
                        let name = name.get_value();
                        if exists.get() {
                            td_string!(
                                i18n.get_locale(), project_sessions.delete, name=name.as_ref()
                            )
                        } else {
                            td_string!(
                                i18n.get_locale(), project_sessions.create, name=name.as_ref()
                            )
                        }
                    }}
                </span>
            </span>
        </SettingsRow>
        {move || {
            error
                .get()
                .map(|message| {
                    view! {
                        <p role="alert" class="text-sm text-danger">
                            {message}
                        </p>
                    }
                })
        }}
    }
}
