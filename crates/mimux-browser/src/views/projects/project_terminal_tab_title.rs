use leptos::prelude::*;
use mimux_models::{
    ProjectAppearance, ProjectMuxSessionName, ProjectName,
    project::terminal_tab_title::ProjectTerminalTabTitle,
};

use super::project_appearance::{ProjectAppearanceMark, ProjectAppearanceMarkPresentation};
use crate::shared::ui::tab_rail::TabRailLabel;

#[component]
pub(crate) fn ProjectTerminalTabTitleContent(
    appearance: ProjectAppearance,
    project_name: ProjectName,
    session_name: ProjectMuxSessionName,
) -> impl IntoView {
    let (show_icon, label) = match appearance.terminal_tab_title() {
        ProjectTerminalTabTitle::IconSessionName => (true, Some(session_name.into_inner())),
        ProjectTerminalTabTitle::IconProjectName => (true, Some(project_name.into_inner())),
        ProjectTerminalTabTitle::SessionName => (false, Some(session_name.into_inner())),
        ProjectTerminalTabTitle::ProjectName => (false, Some(project_name.into_inner())),
        ProjectTerminalTabTitle::Icon => (true, None),
    };
    view! {
        {show_icon
            .then(|| {
                view! {
                    <ProjectAppearanceMark
                        appearance
                        size=15
                        presentation=ProjectAppearanceMarkPresentation::Bare
                    />
                }
            })}
        {label.map(|label| view! { <TabRailLabel>{label}</TabRailLabel> })}
    }
}
