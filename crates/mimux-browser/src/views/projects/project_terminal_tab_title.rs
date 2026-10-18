use leptos::prelude::*;
use mimux_models::{
    HostSession, ProjectAppearance, ProjectName, TerminalTabTitleMode,
    project::terminal_tab_title::ProjectTerminalTabTitle, terminal_activity::TerminalTitle,
};

use super::project_appearance::{ProjectAppearanceMark, ProjectAppearanceMarkPresentation};
use crate::shared::ui::tab_rail::TabRailLabel;

/// The text beside a project tab's icon, or `None` for an icon-only tab. The title mode shapes
/// whichever name the project's tab title shows.
pub(crate) fn project_tab_text(
    tab_title: ProjectTerminalTabTitle,
    title_mode: TerminalTabTitleMode,
    project_name: &str,
    session_name: &str,
    terminal_title: Option<&TerminalTitle>,
) -> Option<String> {
    let name = match tab_title {
        ProjectTerminalTabTitle::IconSessionName | ProjectTerminalTabTitle::SessionName => {
            session_name
        }
        ProjectTerminalTabTitle::IconProjectName | ProjectTerminalTabTitle::ProjectName => {
            project_name
        }
        ProjectTerminalTabTitle::Icon => return None,
    };
    Some(title_mode.label(name, terminal_title))
}

#[component]
pub(crate) fn ProjectTerminalTabTitleContent(
    #[prop(into)] appearance: Signal<ProjectAppearance>,
    project_name: ProjectName,
    session_name: HostSession,
    #[prop(optional, into)] title_mode: Signal<TerminalTabTitleMode>,
    #[prop(optional, into)] terminal_title: Signal<Option<TerminalTitle>>,
) -> impl IntoView {
    let tab_title = Memo::new(move |_| appearance.with(ProjectAppearance::terminal_tab_title));
    let show_icon = move || {
        matches!(
            tab_title.get(),
            ProjectTerminalTabTitle::IconSessionName
                | ProjectTerminalTabTitle::IconProjectName
                | ProjectTerminalTabTitle::Icon
        )
    };
    let text = Memo::new(move |_| {
        terminal_title.with(|terminal_title| {
            project_tab_text(
                tab_title.get(),
                title_mode.get(),
                project_name.as_ref(),
                &session_name.to_string(),
                terminal_title.as_ref(),
            )
        })
    });
    view! {
        <Show when=show_icon>
            <ProjectAppearanceMark
                appearance
                size=15
                presentation=ProjectAppearanceMarkPresentation::Bare
            />
        </Show>
        {move || text.get().map(|text| view! { <TabRailLabel>{text}</TabRailLabel> })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_mode_shapes_the_name_the_project_tab_shows() {
        let title = TerminalTitle::from_text("\u{2733} Fix bug");
        let text = |tab_title, title_mode| {
            project_tab_text(tab_title, title_mode, "Mimux", "work-2", title.as_ref())
        };
        assert_eq!(
            text(
                ProjectTerminalTabTitle::IconSessionName,
                TerminalTabTitleMode::NameAndTerminal
            )
            .as_deref(),
            Some("work-2 | \u{2733} Fix bug")
        );
        assert_eq!(
            text(
                ProjectTerminalTabTitle::ProjectName,
                TerminalTabTitleMode::NameAndTerminal
            )
            .as_deref(),
            Some("Mimux | \u{2733} Fix bug")
        );
        assert_eq!(
            text(
                ProjectTerminalTabTitle::IconProjectName,
                TerminalTabTitleMode::Terminal
            )
            .as_deref(),
            Some("\u{2733} Fix bug")
        );
        assert_eq!(
            text(
                ProjectTerminalTabTitle::SessionName,
                TerminalTabTitleMode::Name
            )
            .as_deref(),
            Some("work-2")
        );
        for title_mode in TerminalTabTitleMode::ALL {
            assert_eq!(text(ProjectTerminalTabTitle::Icon, title_mode), None);
        }
    }
}
