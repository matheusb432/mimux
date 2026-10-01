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
        toast::toast_context::ToastContext,
        ui::{
            disclosure::{Disclosure, use_disclosure_with_initial},
            lucide_icon::LucideIcon,
            settings_row::{SettingsRow, SettingsRowPresentation},
            tab_rail::{TabRail, TabRailItem, TabRailItemTrigger, TabRailPresentation},
        },
    },
    views::projects::{
        api::query::use_list_projects,
        workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
    },
};

#[derive(Clone, Copy)]
struct ProjectSessionActions {
    disclosure: Disclosure,
    selected: RwSignal<Option<SessionName>>,
}

impl ProjectSessionActions {
    fn open(self, name: SessionName, trigger: NodeRef<html::Button>) {
        if let Some(trigger) = trigger.get_untracked() {
            self.disclosure.trigger_ref().load(&trigger);
        }
        self.selected.set(Some(name));
        self.disclosure.open();
    }
}

#[component]
pub(in crate::views::terminal) fn ProjectContextTabs(
    project: Project,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let pending = RwSignal::new(false);
    let delete = session_deletion::use_delete_terminal_session(pending, controls);
    let projects = use_list_projects();
    let candidates = project.mux_session_name().allowed_session_names();
    let project = StoredValue::new(project);
    let actions = ProjectSessionActions {
        disclosure: use_disclosure_with_initial(false),
        selected: RwSignal::new(None),
    };
    view! {
        <div
            node_ref=actions.disclosure.container_ref()
            class="relative"
            on:keydown=move |event| actions.disclosure.close_on_escape(&event)
        >
            <TabRail
                presentation=TabRailPresentation::Embedded
                aria_label=t_string!(i18n, project_sessions.title)
            >
                <For
                    each=move || {
                        let projects = projects.get().and_then(Result::ok).unwrap_or_default();
                        candidates
                            .clone()
                            .into_iter()
                            .enumerate()
                            .filter(|(_, name)| {
                                !projects
                                    .iter()
                                    .any(|other| {
                                        other.is_active() && other.id() != project.get_value().id()
                                            && SessionName::from(other.mux_session_name().clone())
                                                == *name
                                    })
                            })
                            .collect::<Vec<_>>()
                    }
                    key=|(_, name)| name.clone()
                    children=move |(position, name)| {
                        view! {
                            <ProjectContextTab
                                project=project.get_value()
                                name
                                position
                                controls
                                pending
                                actions
                            />
                        }
                    }
                />
            </TabRail>
            <Show when=move || actions.disclosure.is_open()>
                <ProjectSessionActionsMenu actions pending delete />
            </Show>
        </div>
    }
}

#[component]
fn ProjectSessionActionsMenu(
    actions: ProjectSessionActions,
    pending: RwSignal<bool>,
    delete: Callback<SessionName>,
) -> impl IntoView {
    let i18n = use_i18n();
    let menu = NodeRef::<html::Div>::new();
    menu.on_load(|menu| {
        let _ = menu.focus();
    });
    let UseElementBoundingReturn {
        left: trigger_left,
        width: trigger_width,
        ..
    } = use_element_bounding(actions.disclosure.trigger_ref());
    let UseElementBoundingReturn {
        left: container_left,
        ..
    } = use_element_bounding(actions.disclosure.container_ref());
    let menu_left = move || {
        let preferred =
            trigger_left.get() - container_left.get() + trigger_width.get() / 2.0 - 128.0;
        format!("clamp(0.25rem, {preferred}px, calc(100% - 16.25rem))")
    };
    let menu_label = Signal::derive(move || {
        actions.selected.get().map(|name| {
            td_string!(
                i18n.get_locale(),
                project_sessions.actions,
                name = name.as_ref()
            )
            .to_owned()
        })
    });
    let delete_label = Signal::derive(move || {
        actions.selected.get().map(|name| {
            td_string!(
                i18n.get_locale(),
                project_sessions.delete,
                name = name.as_ref()
            )
            .to_owned()
        })
    });

    view! {
        <div
            node_ref=menu
            class="terminal-session-actions-menu"
            style:left=menu_left
            data-testid=test_ids::PROJECT_SESSION_ACTIONS.value()
            role="menu"
            tabindex="-1"
            aria-label=move || menu_label.get()
            aria-busy=move || pending.get().to_string()
        >
            <SettingsRow
                presentation=SettingsRowPresentation::CompactMenu
                role="menuitem"
                disabled=Signal::derive(move || pending.get())
                on_click=Callback::new(move |()| {
                    let Some(name) = actions.selected.get_untracked() else {
                        return;
                    };
                    actions.disclosure.close();
                    delete.run(name);
                })
            >
                <span class="flex min-w-0 items-center gap-3 text-danger">
                    <span aria-hidden="true">
                        <LucideIcon icon=icondata::LuTrash2 size=18 />
                    </span>
                    <span class="min-w-0 break-all">{move || delete_label.get()}</span>
                </span>
            </SettingsRow>
        </div>
    }
}

#[component]
fn ProjectContextTab(
    project: Project,
    name: SessionName,
    position: usize,
    controls: Disclosure,
    pending: RwSignal<bool>,
    actions: ProjectSessionActions,
) -> impl IntoView {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let navigation = use_app_navigation();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let name = StoredValue::new(name);
    let trigger = NodeRef::new();
    let exists = Signal::derive(move || available.contains(&name.get_value()));
    let active = Signal::derive(move || {
        sessions
            .active_terminal
            .with(|active| active.as_ref() == Some(&name.get_value()))
    });
    let label = Signal::derive(move || {
        let session_name = name.get_value();
        if exists.get() {
            name.get_value().to_string()
        } else {
            td_string!(
                i18n.get_locale(),
                project_sessions.create,
                name = session_name.as_ref()
            )
            .to_owned()
        }
    });
    let select = Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        if exists.get_untracked() {
            controls.close();
            navigation.terminal.terminal(name.get_value());
            return;
        }
        pending.set(true);
        let client = client.clone();
        let project_id = project.id().clone();
        let name = name.get_value();
        spawn_local(async move {
            let result =
                create_project_terminal_sessions(&client, &project_id, std::slice::from_ref(&name))
                    .await;
            pending.try_set(false);
            available.refetch();
            match result {
                Ok(()) => {
                    if !controls.is_open_untracked()
                        || !workspace.project.with_untracked(|project| {
                            project
                                .as_ref()
                                .is_some_and(|project| project.id() == &project_id)
                        })
                    {
                        return;
                    }
                    sessions.retry_terminal(&name);
                    controls.close();
                    navigation.terminal.terminal(name);
                }
                Err(error) => {
                    log_error("creating project terminal session failed", error);
                    toasts.error(t_string!(i18n, terminal_errors.create_session_failed).to_owned());
                }
            }
        });
    });
    view! {
        <TabRailItem active available=exists data_name=name.get_value().to_string()>
            <TabRailItemTrigger
                node_ref=trigger
                active
                available=exists
                aria_label=label
                on_click=select
                on_long_press=Some(
                    Callback::new(move |()| {
                        if exists.get_untracked() && !pending.get_untracked() {
                            actions.open(name.get_value(), trigger);
                        }
                    }),
                )
            >
                {move || {
                    view! {
                        <LucideIcon
                            size=16
                            icon=if exists.get() {
                                match workspace.section_for.run(name.get_value()) {
                                    ProjectSection::Terminal => icondata::LuSquareTerminal,
                                    ProjectSection::Files => icondata::LuFolder,
                                    ProjectSection::Settings => icondata::LuFolderGit2,
                                }
                            } else {
                                icondata::LuPlus
                            }
                        />
                    }
                }}
                <span>{position + 1}</span>
            </TabRailItemTrigger>
        </TabRailItem>
    }
}
