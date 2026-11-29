mod session_deletion;
mod session_tab_feedback;

use gloo_timers::future::TimeoutFuture;
use leptos::{
    html, leptos_dom::helpers::request_animation_frame, prelude::*,
    tachys::html::node_ref::NodeRefContainer, task::spawn_local,
};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{host_away_drawer_row_label, use_i18n};
use mimux_models::{HostSession, Project, ProjectId, ProjectSessionIndex, RemoteHost};
use mimux_ui_contracts::test_ids;

use self::session_tab_feedback::SessionTabFeedback;
use super::{
    super::{
        api::create_project_terminal_sessions::{self, create_project_terminal_sessions},
        available_terminal_sessions::AvailableTerminalSessionsContext,
        close_session_tab::use_close_session_tab,
        profile_terminal_tabs::ProfileTerminalTabsContext,
        terminal_activity::TerminalActivityContext,
        terminal_model::{
            project_sessions::{
                RemoteSessionOffer, project_drawer_sessions, remote_session_offers,
            },
            terminal_tabs::terminal_tab_accessible_name,
        },
        terminal_state::TerminalSessionsContext,
    },
    host_shelf::{HostMarkGlyph, HostMarkSize, HostShelfMark, SessionHostMark},
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        error::log_error,
        text_presentation::request_text_presentation,
        toast::toast_context::ToastContext,
        ui::{
            disclosure::{Disclosure, use_disclosure_with_initial},
            lucide_icon::LucideIcon,
            settings_row::{SettingsRow, SettingsRowPresentation},
            tab_rail::{TabRail, TabRailItem, TabRailItemTrigger, TabRailPresentation},
        },
    },
    views::{
        apps::{api::list_apps::use_listed_apps, app_mark::AppMark},
        projects::{
            api::query::use_list_projects,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
        },
        settings::system_settings::SystemSettingsContext,
    },
};

/// Names a session for assistive technology with the program title its tab would show.
fn use_session_accessible_name() -> Callback<HostSession, String> {
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    Callback::new(move |name: HostSession| {
        terminal_tab_accessible_name(
            title_mode.get(),
            &gateway.session_label(&name),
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

/// What the open menu acts on: one session, or starting one on another host.
#[derive(Clone, Debug, Eq, PartialEq)]
enum SessionMenuSubject {
    Session(HostSession),
    OtherHosts,
}

#[derive(Clone, Copy)]
struct ProjectSessionActions {
    disclosure: Disclosure,
    selected: RwSignal<Option<SessionMenuSubject>>,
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

    fn open(self, subject: SessionMenuSubject, trigger: NodeRef<html::Button>) {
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
        self.selected.set(Some(subject));
        self.disclosure.open();
    }

    fn is_open_for(self, subject: &SessionMenuSubject) -> bool {
        self.disclosure.is_open()
            && self
                .selected
                .with(|selected| selected.as_ref() == Some(subject))
    }

    fn selected_session(self) -> Option<HostSession> {
        self.selected.with(|selected| match selected {
            Some(SessionMenuSubject::Session(name)) => Some(name.clone()),
            Some(SessionMenuSubject::OtherHosts) | None => None,
        })
    }

    fn selected_session_untracked(self) -> Option<HostSession> {
        self.selected.with_untracked(|selected| match selected {
            Some(SessionMenuSubject::Session(name)) => Some(name.clone()),
            Some(SessionMenuSubject::OtherHosts) | None => None,
        })
    }
}

#[component]
pub(in crate::views::terminal) fn ProjectContextTabs(
    project: Project,
    /// The project's sessions in rail order: those with a saved tab first, in the saved order.
    #[prop(into)]
    session_names: Signal<Vec<HostSession>>,
    /// The project's sessions on away hosts, which leave the chips for one mark per host, except
    /// the shown one, opened on purpose.
    #[prop(into)]
    away_session_names: Signal<Vec<HostSession>>,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let pending = RwSignal::new(false);
    let feedback = RwSignal::new(None);
    let delete = session_deletion::use_delete_terminal_session(pending, feedback);
    let start = use_start_project_session(&project, controls, pending, feedback);
    let projects = use_list_projects();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let terminal = expect_context::<TerminalSessionsContext>();
    let project = StoredValue::new(project);
    let actions = ProjectSessionActions::new();
    let chip_names = Signal::derive(move || {
        let mut names = session_names.get();
        if let Some(shown_away) = terminal
            .active_terminal
            .get()
            .filter(|active| away_session_names.with(|away| away.contains(active)))
        {
            names.push(shown_away);
        }
        names
    });
    let away_host_counts = Memo::new(move |_| {
        let away = available.away_hosts();
        away_session_names.with(|names| {
            away.session_counts(names)
                .into_iter()
                .map(|(host, count)| (host.host().clone(), count))
                .collect::<Vec<_>>()
        })
    });
    let offers = Memo::new(move |_| {
        let projects = projects.get().and_then(Result::ok).unwrap_or_default();
        let shown = session_names.get();
        let remote_hosts = available.remote_hosts();
        project
            .with_value(|project| remote_session_offers(project, &projects, &shown, &remote_hosts))
    });
    Effect::new(move |_| {
        let remote_menu_empty = actions
            .selected
            .with(|selected| selected == &Some(SessionMenuSubject::OtherHosts))
            && offers.with(Vec::is_empty);
        if !controls.is_open() || remote_menu_empty {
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
                        let shown = chip_names.get();
                        let saved_tabs = profile_tabs
                            .tabs()
                            .map_or_default(|tabs| tabs.sessions().cloned().collect::<Vec<_>>());
                        project
                            .with_value(|project| {
                                project_drawer_sessions(
                                    project,
                                    &projects,
                                    &shown,
                                    &saved_tabs,
                                    &gateway.machine(),
                                )
                            })
                    }
                    key=|(_, name)| name.clone()
                    children=move |(place, name)| {
                        view! {
                            <ProjectContextTab name place controls pending feedback actions start />
                        }
                    }
                />
                <Show when=move || offers.with(|offers| !offers.is_empty())>
                    <OtherHostsTab offers pending feedback actions start />
                </Show>
                <For
                    each=move || away_host_counts.get()
                    key=Clone::clone
                    children=move |(host, count)| {
                        view! { <ProjectSessionHostMark host count controls /> }
                    }
                />
            </TabRail>
            <ProjectSessionActionsMenu actions pending delete offers start />
        </div>
    }
}

/// Starts a project session and opens it once the server confirms it, while the drawer still
/// shows the same project.
fn use_start_project_session(
    project: &Project,
    controls: Disclosure,
    pending: RwSignal<bool>,
    feedback: RwSignal<Option<SessionTabFeedback>>,
) -> Callback<HostSession> {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let navigation = use_app_navigation();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let project_id = project.id().clone();
    let project_name = project.display_name().clone();
    Callback::new(move |name: HostSession| {
        if pending.get_untracked() {
            return;
        }
        pending.set(true);
        let client = client.clone();
        let project_id = project_id.clone();
        let project_name = project_name.clone();
        feedback.set(Some(SessionTabFeedback::Creating(name.clone())));
        spawn_local(async move {
            let result = create_project_terminal_sessions(
                &client,
                &project_id,
                name.host(),
                std::slice::from_ref(name.name()),
            )
            .await;
            pending.try_set(false);
            if let Err(error) = result {
                feedback.try_set(None);
                available.refetch();
                toasts.error(create_project_terminal_sessions::creation_failure_message(
                    i18n.get_locale_untracked(),
                    &project_name,
                    &error,
                ));
                log_error("creating project terminal session failed", error);
                return;
            }
            available.insert_created_session(&name);
            feedback.try_set(Some(SessionTabFeedback::Created(name.clone())));
            TimeoutFuture::new(SESSION_CREATED_REVEAL_DURATION_MS).await;
            if controls.is_open_untracked() && shows_project(workspace, &project_id) {
                sessions.retry_terminal(&name);
                controls.close();
                navigation.terminal.terminal(name);
            }
        });
    })
}

fn shows_project(workspace: ProjectWorkspaceNavigation, project_id: &ProjectId) -> bool {
    workspace.project.with_untracked(|project| {
        project
            .as_ref()
            .is_some_and(|project| project.id() == project_id)
    })
}

/// Stays mounted so opening and closing animate; it keeps the last subject while closing.
#[component]
fn ProjectSessionActionsMenu(
    actions: ProjectSessionActions,
    pending: RwSignal<bool>,
    delete: Callback<HostSession>,
    offers: Memo<Vec<RemoteSessionOffer>>,
    start: Callback<HostSession>,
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
        actions.selected.get().map(|subject| match subject {
            SessionMenuSubject::Session(name) => {
                let name = accessible_name.run(name);
                td_string!(
                    i18n.get_locale(),
                    project_sessions.actions,
                    name = name.as_str()
                )
                .to_owned()
            }
            SessionMenuSubject::OtherHosts => {
                t_string!(i18n, project_sessions.other_hosts).to_owned()
            }
        })
    });
    let program_title = move || {
        actions
            .selected_session()
            .and_then(|name| activity.title(&name))
            .map(|title| request_text_presentation(title.as_ref()))
    };
    let shows_other_hosts = move || {
        actions
            .selected
            .with(|selected| selected == &Some(SessionMenuSubject::OtherHosts))
    };
    let terminal = expect_context::<TerminalSessionsContext>();
    let close_session_tab = use_close_session_tab();
    let selected_has_tab = move || {
        actions.selected_session().is_some_and(|name| {
            terminal
                .sessions
                .with(|sessions| sessions.find(&name).is_some())
        })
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
                    {move || {
                        view! {
                            <LucideIcon
                                icon=if shows_other_hosts() {
                                    icondata::LuServer
                                } else {
                                    icondata::LuSquareTerminal
                                }
                                size=16
                            />
                        }
                    }}
                </span>
                <span class="terminal-session-actions-identity">
                    <span class="terminal-session-actions-name">
                        {move || {
                            if shows_other_hosts() {
                                Some(t_string!(i18n, project_sessions.other_hosts).to_owned())
                            } else {
                                actions.selected_session().map(|name| name.to_string())
                            }
                        }}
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
            <Show
                when=shows_other_hosts
                fallback=move || {
                    view! {
                        <Show when=selected_has_tab>
                            <SettingsRow
                                presentation=SettingsRowPresentation::CompactMenu
                                role="menuitem"
                                disabled=Signal::derive(move || pending.get())
                                on_click=Callback::new(move |()| {
                                    let Some(name) = actions.selected_session_untracked() else {
                                        return;
                                    };
                                    actions.disclosure.close();
                                    let closing = close_session_tab.close(name);
                                    spawn_local(async move {
                                        closing.await;
                                    });
                                })
                                {..}
                                data-tone="neutral"
                            >
                                <span class="terminal-session-actions-item">
                                    <span class="terminal-session-actions-item-label">
                                        {move || t_string!(i18n, project_sessions.close_tab)}
                                    </span>
                                    <span aria-hidden="true">
                                        <LucideIcon icon=icondata::LuX size=18 />
                                    </span>
                                </span>
                            </SettingsRow>
                        </Show>
                        <SettingsRow
                            presentation=SettingsRowPresentation::CompactMenu
                            role="menuitem"
                            disabled=Signal::derive(move || pending.get())
                            on_click=Callback::new(move |()| {
                                let Some(name) = actions.selected_session_untracked() else {
                                    return;
                                };
                                actions.disclosure.close();
                                delete.run(name);
                            })
                        >
                            <span class="terminal-session-actions-item">
                                <span class="terminal-session-actions-item-label">
                                    {move || t_string!(i18n, project_sessions.delete)}
                                </span>
                                <span aria-hidden="true">
                                    <LucideIcon icon=icondata::LuTrash2 size=18 />
                                </span>
                            </span>
                        </SettingsRow>
                    }
                }
            >
                <For
                    each=move || offers.get()
                    key=|offer| offer.clone()
                    children=move |offer| {
                        view! { <OtherHostRow offer actions pending start /> }
                    }
                />
            </Show>
        </div>
    }
}

/// Offers one host; only a host whose latest listing succeeded can start a session.
#[component]
fn OtherHostRow(
    offer: RemoteSessionOffer,
    actions: ProjectSessionActions,
    pending: RwSignal<bool>,
    start: Callback<HostSession>,
) -> impl IntoView {
    let session = offer.session;
    let detail = session.name().to_string();
    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            role="menuitem"
            disabled=Signal::derive(move || pending.get())
            on_click=Callback::new(move |()| {
                actions.disclosure.close();
                start.run(session.clone());
            })
        >
            <span class="terminal-other-host">
                <span class="terminal-other-host-identity">
                    <span class="terminal-other-host-name">{offer.host.to_string()}</span>
                    <span class="terminal-other-host-detail">{detail}</span>
                </span>
                <span aria-hidden="true">
                    <LucideIcon icon=icondata::LuPlus size=18 />
                </span>
            </span>
        </SettingsRow>
    }
}

/// Starts a session on the only other host at once, or lets the user pick among several.
#[component]
fn OtherHostsTab(
    offers: Memo<Vec<RemoteSessionOffer>>,
    pending: RwSignal<bool>,
    feedback: RwSignal<Option<SessionTabFeedback>>,
    actions: ProjectSessionActions,
    start: Callback<HostSession>,
) -> impl IntoView {
    let i18n = use_i18n();
    let trigger = NodeRef::new();
    let only_offer = Memo::new(move |_| {
        offers.with(|offers| match offers.as_slice() {
            [offer] => Some(offer.clone()),
            _ => None,
        })
    });
    let only_session = Memo::new(move |_| only_offer.get().map(|offer| offer.session));
    let startable = Signal::derive(move || offers.with(|offers| !offers.is_empty()));
    let label = Signal::derive(move || match only_session.get() {
        Some(session) => td_string!(
            i18n.get_locale(),
            project_sessions.create,
            name = session.to_string()
        )
        .to_owned(),
        None => t_string!(i18n, project_sessions.other_hosts).to_owned(),
    });
    let feedback_state = move || {
        let session = only_session.get()?;
        feedback.with(|feedback| feedback.as_ref()?.tab_state(&session))
    };
    let select = Callback::new(move |()| {
        if actions.disclosure.is_open_untracked() {
            actions.disclosure.close();
            return;
        }
        if pending.get_untracked() {
            return;
        }
        match only_session.get_untracked() {
            Some(session) => start.run(session),
            None => actions.open(SessionMenuSubject::OtherHosts, trigger),
        }
    });
    view! {
        <TabRailItem
            active=Signal::stored(false)
            available=startable
            data_name="other-hosts"
            {..}
            data-session-feedback=feedback_state
            data-actions-open=move || {
                actions.is_open_for(&SessionMenuSubject::OtherHosts).to_string()
            }
        >
            <TabRailItemTrigger
                node_ref=trigger
                active=Signal::stored(false)
                available=startable
                aria_label=label
                on_click=select
            >
                <span class="terminal-session-tab-content">
                    <LucideIcon size=16 icon=icondata::LuServer />
                    {move || {
                        only_offer
                            .get()
                            .map(|offer| view! { <span>{offer.host.to_string()}</span> })
                    }}
                </span>
            </TabRailItemTrigger>
            <span aria-hidden="true" class="terminal-session-change-progress"></span>
        </TabRailItem>
    }
}

/// The mark that ends the chips for an away host that runs `count` of the project's sessions,
/// which opens the host's sheet.
#[component]
fn ProjectSessionHostMark(host: RemoteHost, count: usize, controls: Disclosure) -> impl IntoView {
    let i18n = use_i18n();
    let labelled = host.clone();
    let aria_label = Signal::derive(move || {
        host_away_drawer_row_label(i18n.get_locale(), labelled.as_ref(), count)
    });
    view! {
        <HostShelfMark
            host
            count=Signal::stored(count)
            aria_label
            size=HostMarkSize::Small
            test_id=test_ids::PROJECT_SESSION_HOST_MARK
            on_open=Callback::new(move |()| controls.close())
        />
    }
}

#[component]
fn ProjectContextTab(
    name: HostSession,
    /// Where the session sits among the project's: its number, or the tool whose tab it is.
    place: ProjectSessionIndex,
    controls: Disclosure,
    pending: RwSignal<bool>,
    feedback: RwSignal<Option<SessionTabFeedback>>,
    actions: ProjectSessionActions,
    start: Callback<HostSession>,
) -> impl IntoView {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let apps = use_listed_apps();
    let navigation = use_app_navigation();
    let name = StoredValue::new(name);
    let subject = SessionMenuSubject::Session(name.get_value());
    let trigger = NodeRef::new();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let exists = Signal::derive(move || available.contains(&name.get_value()));
    // A session of a host that is not answering opens its tab, which says why it cannot attach.
    let unavailable = Signal::derive(move || available.is_unavailable(&name.get_value()));
    let away_host = Memo::new(move |_| {
        available
            .away_hosts()
            .running(&name.get_value())
            .map(|away| away.host().clone())
    });
    let represented = Signal::derive(move || {
        exists.get()
            || unavailable.get()
            || (name.with_value(|name| !gateway.machine().runs(name.host()))
                && sessions
                    .sessions
                    .with(|sessions| sessions.find(&name.get_value()).is_some()))
    });
    let active = Signal::derive(move || {
        sessions
            .active_terminal
            .with(|active| active.as_ref() == Some(&name.get_value()))
    });
    let accessible_name = use_session_accessible_name();
    let label = Signal::derive(move || {
        let session_name = name.get_value();
        if let Some(host) = away_host.get() {
            td_string!(
                i18n.get_locale(),
                host_away.session,
                name = accessible_name.run(session_name),
                host = host.to_string()
            )
            .to_owned()
        } else if unavailable.get() {
            td_string!(
                i18n.get_locale(),
                project_sessions.unavailable,
                name = accessible_name.run(session_name)
            )
            .to_owned()
        } else if represented.get() {
            accessible_name.run(session_name)
        } else {
            td_string!(
                i18n.get_locale(),
                project_sessions.create,
                name = gateway.session_label(&session_name)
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
        if represented.get_untracked() {
            controls.close();
            navigation.terminal.terminal(name.get_value());
            return;
        }
        start.run(name.get_value());
    });
    let subject = StoredValue::new(subject);
    view! {
        <TabRailItem
            active
            available=exists
            data_name=name.get_value().to_string()
            {..}
            data-session-feedback=feedback_state
            data-unavailable=move || unavailable.get().to_string()
            data-actions-open=move || {
                subject.with_value(|subject| actions.is_open_for(subject)).to_string()
            }
        >
            <TabRailItemTrigger
                node_ref=trigger
                active
                available=exists
                aria_label=label
                on_click=select
                on_long_press=Some(
                    Callback::new(move |()| {
                        if represented.get_untracked() && !pending.get_untracked() {
                            actions.open(subject.get_value(), trigger);
                        }
                    }),
                )
            >
                <span
                    class="terminal-session-tab-content"
                    on:animationend=move |_| finish_confirmation_feedback()
                >
                    {move || {
                        if let Some(host) = away_host.get() {
                            return view! { <HostMarkGlyph host size=HostMarkSize::Small /> }
                                .into_any();
                        }
                        let icon = if unavailable.get() {
                            icondata::LuServerOff
                        } else if represented.get() {
                            match workspace.section_for.run(name.get_value()) {
                                ProjectSection::Terminal => icondata::LuSquareTerminal,
                                ProjectSection::Files => icondata::LuFolder,
                                ProjectSection::Settings => icondata::LuSettings,
                                ProjectSection::App(app) => {
                                    let icon = Signal::derive(move || {
                                        apps.with(|apps| {
                                            apps.iter()
                                                .find(|listed| listed.id == app)
                                                .and_then(|listed| listed.icon.clone())
                                        })
                                    });
                                    return view! { <AppMark icon size=16 /> }.into_any();
                                }
                            }
                        } else {
                            icondata::LuPlus
                        };
                        view! { <LucideIcon size=16 icon /> }.into_any()
                    }}
                    {move || {
                        away_host
                            .with(Option::is_none)
                            .then(|| view! { <SessionHostMark session=name.get_value() /> })
                    }}
                    <span>{move || (u64::from(place.get()) + 1).to_string()}</span>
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
