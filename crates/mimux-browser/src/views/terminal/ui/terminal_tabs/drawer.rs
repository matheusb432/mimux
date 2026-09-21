use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use super::VisibleTerminalTab;
use crate::{
    shared::ui::{disclosure::Disclosure, lucide_icon::LucideIcon},
    views::{
        projects::{api::query::use_list_projects, workspace_navigation::ProjectSection},
        terminal::terminal_state::TerminalSessionsContext,
    },
};

#[component]
pub(super) fn TerminalDrawer(
    active_tab: Memo<Option<VisibleTerminalTab>>,
    controls: Disclosure,
) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = expect_context::<
        crate::views::projects::workspace_navigation::ProjectWorkspaceNavigation,
    >();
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
    let unavailable = move || project.get().is_none();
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

    view! {
        <Show when=move || project.get().is_some()>
            <div class="terminal-drawer-modes">
                <button
                    type="button"
                    class="ui-tab-rail-control terminal-drawer-mode"
                    aria-pressed=move || {
                        (active_section.get() == ProjectSection::Terminal).to_string()
                    }
                    data-selected=move || {
                        (active_section.get() == ProjectSection::Terminal).to_string()
                    }
                    on:click=move |_| {
                        controls.close();
                        workspace.select.run(ProjectSection::Terminal);
                    }
                >
                    <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                    {move || t_string!(i18n, navigation.terminal)}
                </button>
                <button
                    type="button"
                    class="ui-tab-rail-control terminal-drawer-mode"
                    aria-pressed=move || {
                        (active_section.get() == ProjectSection::Files).to_string()
                    }
                    data-selected=move || {
                        (active_section.get() == ProjectSection::Files).to_string()
                    }
                    prop:disabled=unavailable
                    on:click=move |_| {
                        if project.get_untracked().is_some() {
                            controls.close();
                            workspace.select.run(ProjectSection::Files);
                        }
                    }
                >
                    <LucideIcon icon=icondata::LuFolder size=16 />
                    {move || t_string!(i18n, navigation.files)}
                </button>
                <button
                    type="button"
                    class="ui-tab-rail-control terminal-drawer-mode"
                    aria-pressed=move || {
                        (active_section.get() == ProjectSection::Settings).to_string()
                    }
                    data-selected=move || {
                        (active_section.get() == ProjectSection::Settings).to_string()
                    }
                    prop:disabled=unavailable
                    on:click=move |_| {
                        if project.get_untracked().is_some() {
                            controls.close();
                            workspace.select.run(ProjectSection::Settings);
                        }
                    }
                >
                    <LucideIcon icon=icondata::LuSettings2 size=16 />
                    {move || t_string!(i18n, common.settings)}
                </button>
            </div>
        </Show>
        {move || {
            project
                .get()
                .map(|project| {
                    view! {
                        <super::super::project_sessions::ProjectContextTabs project controls />
                    }
                })
        }}
    }
}
