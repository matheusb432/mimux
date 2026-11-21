//! What a tool's action does from the shown tab: open the project's tab for the tool, or return
//! from it to the tab it opened from.

use mimux_models::{
    HostSession, Project, ProjectSessionSlot, SessionName, terminal_activity::TerminalTool,
};

/// Tool tabs whose origin the page remembers; older ones fall back to their project's session.
const TOOL_TAB_ORIGINS_MAX: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum ToolTabStep {
    /// Find or start the project's tab for the tool on the shown tab's machine.
    Open,
    /// Show this tab instead of the tool's.
    Return(HostSession),
}

/// Whether `shown` is `project`'s tab for `tool`.
pub(in crate::views::terminal) fn shows_tool_tab(
    project: &Project,
    shown: &HostSession,
    tool: TerminalTool,
) -> bool {
    project.mux_session_name().session_slot(shown.name()) == Some(ProjectSessionSlot::Tool(tool))
}

/// Opens the tool's tab from any other tab; from the tool's own tab, returns to the tab it was
/// opened from, or to the project's main session on the same machine when the page does not know
/// that tab, as after a reload or a link straight to the tool's tab.
pub(in crate::views::terminal) fn tool_tab_step(
    project: &Project,
    shown: &HostSession,
    tool: TerminalTool,
    origins: &ToolTabOrigins,
) -> ToolTabStep {
    if !shows_tool_tab(project, shown, tool) {
        return ToolTabStep::Open;
    }
    let main = || {
        let name = SessionName::from(project.mux_session_name().clone());
        match shown.host() {
            Some(host) => HostSession::remote(host.clone(), name),
            None => HostSession::local(name),
        }
    };
    ToolTabStep::Return(
        origins
            .origin(shown)
            .filter(|origin| *origin != shown)
            .cloned()
            .unwrap_or_else(main),
    )
}

/// The tab each tool tab was last opened from, for this page.
#[derive(Clone, Debug, Default)]
pub(in crate::views::terminal) struct ToolTabOrigins(Vec<(HostSession, HostSession)>);

impl ToolTabOrigins {
    pub(in crate::views::terminal) fn remember(
        &mut self,
        tool_tab: HostSession,
        origin: HostSession,
    ) {
        self.0.retain(|(tab, _)| *tab != tool_tab);
        self.0.insert(0, (tool_tab, origin));
        self.0.truncate(TOOL_TAB_ORIGINS_MAX);
    }

    fn origin(&self, tool_tab: &HostSession) -> Option<&HostSession> {
        self.0
            .iter()
            .find(|(tab, _)| tab == tool_tab)
            .map(|(_, origin)| origin)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus};

    use super::*;

    fn project() -> Project {
        Project::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("mux".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mux".to_owned()).unwrap(),
            ProjectPath::try_new("/projects/mux".into()).unwrap(),
            None,
            ProjectStatus::Active,
        )
    }

    fn session(key: &str) -> HostSession {
        HostSession::from_key(key).unwrap()
    }

    #[test]
    fn a_tool_s_action_opens_its_tab_from_any_other_tab() {
        let origins = ToolTabOrigins::default();
        for shown in ["mux", "mux-2", "mux-gtl", "tower:mux-pwf-1"] {
            assert_eq!(
                tool_tab_step(&project(), &session(shown), TerminalTool::Pwf, &origins),
                ToolTabStep::Open,
                "{shown}"
            );
        }
    }

    #[test]
    fn the_tool_s_tab_returns_to_the_tab_it_opened_from() {
        let mut origins = ToolTabOrigins::default();
        origins.remember(session("tower:mux-pwf"), session("tower:mux-3"));
        origins.remember(session("mux-pwf"), session("mux-2"));
        origins.remember(session("mux-pwf"), session("mux-gtl"));

        assert_eq!(
            tool_tab_step(&project(), &session("mux-pwf"), TerminalTool::Pwf, &origins),
            ToolTabStep::Return(session("mux-gtl")),
            "the latest opening counts"
        );
        assert_eq!(
            tool_tab_step(
                &project(),
                &session("tower:mux-pwf"),
                TerminalTool::Pwf,
                &origins
            ),
            ToolTabStep::Return(session("tower:mux-3"))
        );
    }

    #[test]
    fn a_tool_s_tab_without_a_known_origin_returns_to_the_main_session_on_its_machine() {
        let origins = ToolTabOrigins::default();
        assert_eq!(
            tool_tab_step(&project(), &session("mux-gtl"), TerminalTool::Gtl, &origins),
            ToolTabStep::Return(session("mux"))
        );
        assert_eq!(
            tool_tab_step(
                &project(),
                &session("tower:mux-gtl"),
                TerminalTool::Gtl,
                &origins
            ),
            ToolTabStep::Return(session("tower:mux"))
        );
    }

    #[test]
    fn remembered_origins_stay_bounded() {
        let mut origins = ToolTabOrigins::default();
        for index in 0..=TOOL_TAB_ORIGINS_MAX {
            origins.remember(
                session(&format!("p{index}-pwf")),
                session(&format!("p{index}")),
            );
        }
        assert_eq!(origins.0.len(), TOOL_TAB_ORIGINS_MAX);
        assert_eq!(origins.origin(&session("p0-pwf")), None);
        assert_eq!(
            origins.origin(&session(&format!("p{TOOL_TAB_ORIGINS_MAX}-pwf"))),
            Some(&session(&format!("p{TOOL_TAB_ORIGINS_MAX}")))
        );
    }
}
