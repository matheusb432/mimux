mod session_deletion;
mod session_tab_feedback;

use gloo_timers::future::TimeoutFuture;
use leptos::{
    html, leptos_dom::helpers::request_animation_frame, prelude::*,
    tachys::html::node_ref::NodeRefContainer, task::spawn_local,
};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::{Project, SessionName};
use mimux_ui_contracts::test_ids;

use self::session_tab_feedback::SessionTabFeedback;
use super::super::{
    api::create_project_terminal_sessions::create_project_terminal_sessions,
    available_terminal_sessions::AvailableTerminalSessionsContext,
    terminal_activity::TerminalActivityContext,
    terminal_model::terminal_tabs::terminal_tab_accessible_name,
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
    views::{
        projects::{
            api::query::use_list_projects,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
        },
        settings::system_settings::SystemSettingsContext,
    },
};

/// Names a session for assistive technology with the program title its tab would show.
fn use_session_accessible_name() -> Callback<SessionName, String> {
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    Callback::new(move |name: SessionName| {
        terminal_tab_accessible_name(
            title_mode.get(),
            name.as_ref(),
            activity.title(&name).as_ref(),
        )
    })
}

const SESSION_ACTIONS_MENU_INSET_PX: f64 = 4.0;
const SESSION_CREATED_REVEAL_DURATION_MS: u32 = 240;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SessionActionsMenuPlacement {
    left_px: f64,
    origin_x_px: f64,
}

/// Centers the menu below its trigger inside the container and grows it from the trigger.
fn session_actions_menu_placement(
    trigger_center_x_px: f64,
    container_width_px: f64,
    menu_width_px: f64,
) -> SessionActionsMenuPlacement {
    let left_px = (trigger_center_x_px - menu_width_px / 2.0)
        .min(container_width_px - menu_width_px - SESSION_ACTIONS_MENU_INSET_PX)
        .max(SESSION_ACTIONS_MENU_INSET_PX);
    SessionActionsMenuPlacement {
        left_px,
        origin_x_px: trigger_center_x_px - left_px,
    }
}

#[derive(Clone, Copy)]
struct ProjectSessionActions {
    disclosure: Disclosure,
    selected: RwSignal<Option<SessionName>>,
    menu: NodeRef<html::Div>,
    placement: RwSignal<SessionActionsMenuPlacement>,
}

impl ProjectSessionActions {
    fn new() -> Self {
        Self {
            disclosure: use_disclosure_with_initial(false),
            selected: RwSignal::new(None),
            menu: NodeRef::new(),
            placement: RwSignal::new(SessionActionsMenuPlacement::default()),
        }
    }

    fn open(self, name: SessionName, trigger: NodeRef<html::Button>) {
        if let Some(trigger) = trigger.get_untracked() {
            self.disclosure.trigger_ref().load(&trigger);
            if let Some(container) = self.disclosure.container_ref().get_untracked()
                && let Some(menu) = self.menu.get_untracked()
            {
                let trigger_bounds = trigger.get_bounding_client_rect();
                let container_bounds = container.get_bounding_client_rect();
                self.placement.set(session_actions_menu_placement(
                    trigger_bounds.left() + trigger_bounds.width() / 2.0 - container_bounds.left(),
                    container_bounds.width(),
                    f64::from(menu.offset_width()),
                ));
            }
        }
        self.selected.set(Some(name));
        self.disclosure.open();
    }

    fn is_open_for(self, name: &SessionName) -> bool {
        self.disclosure.is_open()
            && self
                .selected
                .with(|selected| selected.as_ref() == Some(name))
    }
}

#[component]
pub(in crate::views::terminal) fn ProjectContextTabs(
    project: Project,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let pending = RwSignal::new(false);
    let feedback = RwSignal::new(None);
    let delete = session_deletion::use_delete_terminal_session(pending, feedback);
    let projects = use_list_projects();
    let candidates = project.mux_session_name().allowed_session_names();
    let project = StoredValue::new(project);
    let actions = ProjectSessionActions::new();
    Effect::new(move |_| {
        if !controls.is_open() {
            actions.disclosure.close();
        }
    });
    view! {
        <div
            node_ref=actions.disclosure.container_ref()
            class="terminal-project-sessions"
            data-actions-open=move || actions.disclosure.is_open().to_string()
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
                                feedback
                                actions
                            />
                        }
                    }
                />
            </TabRail>
            <ProjectSessionActionsMenu actions pending delete />
        </div>
    }
}

/// Stays mounted so opening and closing animate; it keeps the last session while closing.
#[component]
fn ProjectSessionActionsMenu(
    actions: ProjectSessionActions,
    pending: RwSignal<bool>,
    delete: Callback<SessionName>,
) -> impl IntoView {
    let i18n = use_i18n();
    let activity = expect_context::<TerminalActivityContext>();
    Effect::new(move |_| {
        if actions.disclosure.is_open() {
            // A hidden menu cannot take focus, so wait until its open state reaches the DOM.
            request_animation_frame(move || {
                if let Some(menu) = actions.menu.try_get_untracked().flatten()
                    && menu.get_attribute("data-open").as_deref() == Some("true")
                {
                    let _ = menu.focus();
                }
            });
        }
    });
    let accessible_name = use_session_accessible_name();
    let menu_label = Signal::derive(move || {
        actions.selected.get().map(|name| {
            let name = accessible_name.run(name);
            td_string!(
                i18n.get_locale(),
                project_sessions.actions,
                name = name.as_str()
            )
            .to_owned()
        })
    });
    let program_title = move || {
        actions
            .selected
            .with(|name| name.as_ref().and_then(|name| activity.title(name)))
            .map(|title| title.to_string())
    };

    view! {
        <div
            node_ref=actions.menu
            class="terminal-session-actions-menu"
            style:left=move || format!("{}px", actions.placement.get().left_px)
            style:transform-origin=move || {
                format!("{}px 0", actions.placement.get().origin_x_px)
            }
            data-open=move || actions.disclosure.is_open().to_string()
            data-testid=test_ids::PROJECT_SESSION_ACTIONS.value()
            role="menu"
            tabindex="-1"
            aria-label=move || menu_label.get()
            aria-busy=move || pending.get().to_string()
        >
            <div class="terminal-session-actions-header" aria-hidden="true">
                <span class="terminal-session-actions-icon">
                    <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                </span>
                <span class="terminal-session-actions-identity">
                    <span class="terminal-session-actions-name">
                        {move || actions.selected.get().map(|name| name.to_string())}
                    </span>
                    {move || {
                        program_title()
                            .map(|title| {
                                view! {
                                    <span class="terminal-session-actions-title">{title}</span>
                                }
                            })
                    }}
                </span>
            </div>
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
                <span class="terminal-session-actions-delete">
                    <span class="terminal-session-actions-delete-label">
                        {move || t_string!(i18n, project_sessions.delete)}
                    </span>
                    <span aria-hidden="true">
                        <LucideIcon icon=icondata::LuTrash2 size=18 />
                    </span>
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
    feedback: RwSignal<Option<SessionTabFeedback>>,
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
    let accessible_name = use_session_accessible_name();
    let label = Signal::derive(move || {
        let session_name = name.get_value();
        if exists.get() {
            accessible_name.run(session_name)
        } else {
            td_string!(
                i18n.get_locale(),
                project_sessions.create,
                name = session_name.as_ref()
            )
            .to_owned()
        }
    });
    let feedback_state = move || {
        feedback.with(|feedback| {
            feedback
                .as_ref()
                .and_then(|feedback| feedback.tab_state(&name.get_value()))
        })
    };
    let finish_confirmation_feedback = move || {
        if feedback.with_untracked(|feedback| {
            feedback
                .as_ref()
                .is_some_and(|feedback| feedback.is_confirmation_for(&name.get_value()))
        }) {
            feedback.set(None);
        }
    };
    let select = Callback::new(move |()| {
        if actions.disclosure.is_open_untracked() {
            actions.disclosure.close();
            return;
        }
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
        feedback.set(Some(SessionTabFeedback::Creating(name.clone())));
        spawn_local(async move {
            let result =
                create_project_terminal_sessions(&client, &project_id, std::slice::from_ref(&name))
                    .await;
            pending.try_set(false);
            match result {
                Ok(()) => {
                    available.insert_created_session(&name);
                    feedback.try_set(Some(SessionTabFeedback::Created(name.clone())));
                    TimeoutFuture::new(SESSION_CREATED_REVEAL_DURATION_MS).await;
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
                    feedback.try_set(None);
                    available.refetch();
                    log_error("creating project terminal session failed", error);
                    toasts.error(t_string!(i18n, terminal_errors.create_session_failed).to_owned());
                }
            }
        });
    });
    view! {
        <TabRailItem
            active
            available=exists
            data_name=name.get_value().to_string()
            {..}
            data-session-feedback=feedback_state
            data-actions-open=move || actions.is_open_for(&name.get_value()).to_string()
        >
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
                <span
                    class="terminal-session-tab-content"
                    on:animationend=move |_| finish_confirmation_feedback()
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
                </span>
            </TabRailItemTrigger>
            <span aria-hidden="true" class="terminal-session-change-progress"></span>
        </TabRailItem>
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionActionsMenuPlacement, session_actions_menu_placement};

    #[test]
    fn menu_centers_below_a_trigger_with_room_on_both_sides() {
        assert_eq!(
            session_actions_menu_placement(200.0, 400.0, 240.0),
            SessionActionsMenuPlacement {
                left_px: 80.0,
                origin_x_px: 120.0,
            }
        );
    }

    #[test]
    fn menu_stays_inside_the_container_and_grows_from_an_edge_trigger() {
        assert_eq!(
            session_actions_menu_placement(50.0, 400.0, 240.0),
            SessionActionsMenuPlacement {
                left_px: 4.0,
                origin_x_px: 46.0,
            }
        );
        assert_eq!(
            session_actions_menu_placement(370.0, 400.0, 240.0),
            SessionActionsMenuPlacement {
                left_px: 156.0,
                origin_x_px: 214.0,
            }
        );
    }

    #[test]
    fn menu_wider_than_its_container_keeps_the_leading_inset() {
        assert_eq!(
            session_actions_menu_placement(100.0, 200.0, 240.0).left_px,
            4.0
        );
    }
}
