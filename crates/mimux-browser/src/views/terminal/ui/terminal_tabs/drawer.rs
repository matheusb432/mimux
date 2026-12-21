use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    Project,
    apps::{AppId, items::AppIcon},
};
use mimux_ui_contracts::test_ids;

use super::{
    VisibleTerminalTab,
    drawer_modes::{DrawerMode, DrawerModes},
};
use crate::{
    shared::ui::{
        disclosure::Disclosure,
        guided_tour::{GuidedTourControl, GuidedTourOverlay},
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

/// What the drawer shows of the active tab, whose guide its closed handle marks too.
#[derive(Clone, Copy)]
pub(super) struct TerminalDrawerContent {
    active_tab: Memo<Option<VisibleTerminalTab>>,
    project: Memo<Option<Project>>,
    active_section: Memo<ProjectSection>,
    tours: SectionTours,
}

impl TerminalDrawerContent {
    pub(super) fn new(active_tab: Memo<Option<VisibleTerminalTab>>) -> Self {
        let workspace = expect_context::<ProjectWorkspaceNavigation>();
        let terminals = expect_context::<TerminalSessionsContext>();
        let projects = use_list_projects();
        let project = Memo::new(move |_| {
            let project_id = active_tab.with(|tab| tab.as_ref()?.project_id.clone())?;
            projects.with(|projects| {
                projects
                    .as_ref()?
                    .as_ref()
                    .ok()?
                    .iter()
                    .find(|project| project.id() == &project_id)
                    .cloned()
            })
        });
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
        Self {
            active_tab,
            project,
            active_section,
            tours: SectionTours::new(),
        }
    }

    /// The shown section's guide.
    fn guide(self) -> Option<GuidedTourControl> {
        match self.active_section.get() {
            ProjectSection::Terminal => Some(self.tours.terminal),
            ProjectSection::Files => Some(self.tours.files),
            ProjectSection::Settings | ProjectSection::App(_) => None,
        }
    }

    /// Whether the drawer offers a guide the user never opened.
    pub(super) fn guide_unseen(self) -> bool {
        self.project.with(Option::is_some) && self.guide().is_some_and(GuidedTourControl::unseen)
    }
}

#[component]
pub(super) fn TerminalDrawer(
    content: TerminalDrawerContent,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let TerminalDrawerContent {
        active_tab,
        project,
        active_section,
        tours,
    } = content;
    let apps = use_listed_apps();
    let guide = Signal::derive(move || content.guide());

    view! {
        <Show when=move || project.get().is_some()>
            <DrawerModes guide on_guide=Callback::new(move |()| controls.close())>
                <TerminalDrawerMode
                    section=ProjectSection::Terminal
                    label=Signal::derive(move || t_string!(i18n, navigation.terminal).to_owned())
                    active_section
                    controls
                >
                    <LucideIcon icon=icondata::LuSquareTerminal size=17 />
                </TerminalDrawerMode>
                <TerminalDrawerMode
                    section=ProjectSection::Files
                    label=Signal::derive(move || t_string!(i18n, navigation.files).to_owned())
                    active_section
                    controls
                >
                    <LucideIcon icon=icondata::LuFolder size=17 />
                </TerminalDrawerMode>
                <For each=move || apps.get() key=|app| app.id.clone() let:app>
                    <TerminalDrawerMode
                        section=ProjectSection::App(app.id.clone())
                        label=Signal::stored(app.name.to_string())
                        active_section
                        controls
                        test_id=test_ids::WORKSPACE_APP_MODE.value()
                    >
                        <AppMark icon=listed_icon(apps, app.id) size=17 />
                    </TerminalDrawerMode>
                </For>
            </DrawerModes>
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
                    let away_session_names = Signal::derive(move || {
                        active_tab
                            .with(|tab| tab.as_ref().map(|tab| tab.away_session_names.clone()))
                            .unwrap_or_default()
                    });
                    view! {
                        <super::super::project_sessions::ProjectContextTabs
                            project
                            session_names
                            away_session_names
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
            terminal: GuidedTourControl::new(workspace_tour::use_workspace_tour()),
            files: GuidedTourControl::new(FILES_TOUR),
        }
    }
}

/// One section of the row, which shows it in the current context.
#[component]
fn TerminalDrawerMode(
    section: ProjectSection,
    label: Signal<String>,
    active_section: Memo<ProjectSection>,
    controls: Disclosure,
    #[prop(optional)] test_id: Option<&'static str>,
    /// The mode's icon.
    children: Children,
) -> impl IntoView {
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let selected_section = section.clone();
    let selected =
        Signal::derive(move || active_section.with(|active| active == &selected_section));
    let section = StoredValue::new(section);
    view! {
        <DrawerMode
            label
            selected
            test_id
            on_select=Callback::new(move |()| {
                controls.close();
                workspace.select.run(section.get_value());
            })
        >
            {children()}
        </DrawerMode>
    }
}
