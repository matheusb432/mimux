use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::apps::{AppId, items::AppIcon};
use mimux_ui_contracts::test_ids;

use super::VisibleTerminalTab;
use crate::{
    shared::ui::{
        disclosure::Disclosure,
        guided_tour::{GuidedTourControl, GuidedTourIcon, GuidedTourOverlay},
        lucide_icon::LucideIcon,
    },
    views::{
        apps::{
            api::list_apps::{ListedApp, use_listed_apps},
            app_mark::AppMark,
        },
        files::files_tour::FILES_TOUR,
        projects::{
            api::query::use_list_projects,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
        },
        terminal::{terminal_state::TerminalSessionsContext, workspace_tour},
    },
};

#[component]
pub(super) fn TerminalDrawer(
    active_tab: Memo<Option<VisibleTerminalTab>>,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let terminals = expect_context::<TerminalSessionsContext>();
    let projects = use_list_projects();
    let project = Memo::new(move |_| {
        let project_id = active_tab.get()?.project_id?;
        projects
            .get()?
            .ok()?
            .into_iter()
            .find(|project| project.id() == &project_id)
    });
    let unavailable = Signal::derive(move || project.get().is_none());
    let active_section = Memo::new(move |_| {
        terminals
            .active_terminal
            .with(|active| {
                active
                    .as_ref()
                    .map(|name| workspace.section_for.run(name.clone()))
            })
            .unwrap_or_else(|| workspace.section.get())
    });
    let tours = SectionTours::new();
    let apps = use_listed_apps();

    view! {
        <Show when=move || project.get().is_some()>
            <div class="terminal-drawer-modes">
                <TerminalDrawerMode
                    section=ProjectSection::Terminal
                    label=Signal::derive(move || t_string!(i18n, navigation.terminal).to_owned())
                    active_section
                    tour=Some(tours.terminal)
                    controls
                >
                    <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                </TerminalDrawerMode>
                <TerminalDrawerMode
                    section=ProjectSection::Files
                    label=Signal::derive(move || t_string!(i18n, navigation.files).to_owned())
                    active_section
                    tour=Some(tours.files)
                    controls
                    disabled=unavailable
                >
                    <LucideIcon icon=icondata::LuFolder size=16 />
                </TerminalDrawerMode>
                <TerminalDrawerMode
                    section=ProjectSection::Tasks
                    label=Signal::derive(move || t_string!(i18n, navigation.tasks).to_owned())
                    active_section
                    tour=None
                    controls
                    disabled=unavailable
                >
                    <LucideIcon icon=icondata::LuListTodo size=16 />
                </TerminalDrawerMode>
                <For each=move || apps.get() key=|app| app.id.clone() let:app>
                    <TerminalDrawerMode
                        section=ProjectSection::App(app.id.clone())
                        label=Signal::stored(app.name.to_string())
                        active_section
                        tour=None
                        controls
                        disabled=unavailable
                        test_id=test_ids::WORKSPACE_APP_MODE.value()
                    >
                        <AppMark icon=listed_icon(apps, app.id) size=16 />
                    </TerminalDrawerMode>
                </For>
            </div>
        </Show>
        <GuidedTourOverlay control=tours.terminal />
        <GuidedTourOverlay control=tours.files />
        {move || {
            project
                .get()
                .map(|project| {
                    let session_names = Signal::derive(move || {
                        active_tab
                            .with(|tab| tab.as_ref().map(|tab| tab.session_names.clone()))
                            .unwrap_or_default()
                    });
                    view! {
                        <super::super::project_sessions::ProjectContextTabs
                            project
                            session_names
                            controls
                        />
                    }
                })
        }}
    }
}

/// The listed app's icon, following the listing as mounts refresh it.
fn listed_icon(apps: Memo<Vec<ListedApp>>, app: AppId) -> Signal<Option<AppIcon>> {
    Signal::derive(move || {
        apps.with(|apps| {
            apps.iter()
                .find(|listed| listed.id == app)
                .and_then(|listed| listed.icon.clone())
        })
    })
}

#[derive(Clone, Copy)]
struct SectionTours {
    terminal: GuidedTourControl,
    files: GuidedTourControl,
}

impl SectionTours {
    fn new() -> Self {
        Self {
            terminal: GuidedTourControl::new(workspace_tour::WORKSPACE_TOUR),
            files: GuidedTourControl::new(FILES_TOUR),
        }
    }
}

#[component]
fn TerminalDrawerMode(
    section: ProjectSection,
    label: Signal<String>,
    active_section: Memo<ProjectSection>,
    tour: Option<GuidedTourControl>,
    controls: Disclosure,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] test_id: Option<&'static str>,
    /// The mode's icon.
    children: Children,
) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let selected_section = section.clone();
    let selected = Memo::new(move |_| active_section.with(|active| active == &selected_section));
    let section = StoredValue::new(section);
    view! {
        <div class="terminal-drawer-mode-cell">
            <button
                type="button"
                class="ui-tab-rail-control terminal-drawer-mode"
                data-testid=test_id
                aria-pressed=move || selected.get().to_string()
                data-selected=move || selected.get().to_string()
                prop:disabled=disabled
                on:click=move |_| {
                    if !disabled.get_untracked() {
                        controls.close();
                        workspace.select.run(section.get_value());
                    }
                }
            >
                {children()}
                <span class="terminal-drawer-mode-label">{move || label.get()}</span>
            </button>
            {tour
                .map(|tour| {
                    view! {
                        <Show when=move || selected.get()>
                            <button
                                type="button"
                                class="ui-tab-rail-control terminal-drawer-guide"
                                aria-label=move || t_string!(i18n, guided_tour.start)
                                on:click=move |_| {
                                    controls.close();
                                    tour.start();
                                }
                            >
                                <GuidedTourIcon control=tour />
                            </button>
                        </Show>
                    }
                })}
        </div>
    }
}
