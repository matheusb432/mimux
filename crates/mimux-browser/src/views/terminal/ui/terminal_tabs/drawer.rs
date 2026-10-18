use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use super::VisibleTerminalTab;
use crate::{
    shared::ui::{
        disclosure::Disclosure,
        guided_tour::{GuidedTourControl, GuidedTourIcon, GuidedTourOverlay},
        lucide_icon::LucideIcon,
    },
    views::{
        files::files_tour::FILES_TOUR,
        projects::{
            api::query::use_list_projects,
            project_settings_view::project_detail_tour::PROJECT_DETAIL_TOUR,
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

    view! {
        <Show when=move || project.get().is_some()>
            <div class="terminal-drawer-modes">
                <TerminalDrawerMode
                    section=ProjectSection::Terminal
                    icon=icondata::LuSquareTerminal
                    label=Signal::derive(move || t_string!(i18n, navigation.terminal).to_owned())
                    active_section
                    tour=tours.terminal
                    controls
                />
                <TerminalDrawerMode
                    section=ProjectSection::Files
                    icon=icondata::LuFolder
                    label=Signal::derive(move || t_string!(i18n, navigation.files).to_owned())
                    active_section
                    tour=tours.files
                    controls
                    disabled=unavailable
                />
                <TerminalDrawerMode
                    section=ProjectSection::Settings
                    icon=icondata::LuFolderGit2
                    label=Signal::derive(move || t_string!(i18n, workspace.project).to_owned())
                    active_section
                    tour=tours.project
                    controls
                    disabled=unavailable
                />
            </div>
        </Show>
        <GuidedTourOverlay control=tours.terminal />
        <GuidedTourOverlay control=tours.files />
        <GuidedTourOverlay control=tours.project />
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

#[derive(Clone, Copy)]
struct SectionTours {
    terminal: GuidedTourControl,
    files: GuidedTourControl,
    project: GuidedTourControl,
}

impl SectionTours {
    fn new() -> Self {
        Self {
            terminal: GuidedTourControl::new(workspace_tour::WORKSPACE_TOUR),
            files: GuidedTourControl::new(FILES_TOUR),
            project: GuidedTourControl::new(PROJECT_DETAIL_TOUR),
        }
    }
}

#[component]
fn TerminalDrawerMode(
    section: ProjectSection,
    icon: icondata::Icon,
    label: Signal<String>,
    active_section: Memo<ProjectSection>,
    tour: GuidedTourControl,
    controls: Disclosure,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let selected = move || active_section.get() == section;
    view! {
        <div class="terminal-drawer-mode-cell">
            <button
                type="button"
                class="ui-tab-rail-control terminal-drawer-mode"
                aria-pressed=move || selected().to_string()
                data-selected=move || selected().to_string()
                prop:disabled=disabled
                on:click=move |_| {
                    if !disabled.get_untracked() {
                        controls.close();
                        workspace.select.run(section);
                    }
                }
            >
                <LucideIcon icon size=16 />
                {move || label.get()}
            </button>
            <Show when=selected>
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
        </div>
    }
}
