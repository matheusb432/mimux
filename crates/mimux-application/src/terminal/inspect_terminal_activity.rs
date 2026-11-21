use mimux_models::terminal_activity::{
    TerminalActivitySessionName, TerminalForeground, TerminalPaneScan, TerminalSessionScan,
    TerminalTitle, TerminalTool,
};

use crate::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError, TerminalPaneInspection,
};

#[derive(Debug)]
pub struct InspectTerminalActivity;

#[cqrsy::query]
pub async fn execute(
    _: InspectTerminalActivity,
    client: &impl TerminalActivityClient,
) -> Result<TerminalSessionScan, TerminalActivityInspectionError> {
    scan_from_panes(client.inspect_panes().await?)
}

/// The activity scan of the panes a tmux server listed, as when another host's listing already
/// read them.
///
/// # Errors
///
/// Rejects panes whose session names exceed the activity protocol's limit.
pub fn scan_from_panes(
    panes: Vec<TerminalPaneInspection>,
) -> Result<TerminalSessionScan, TerminalActivityInspectionError> {
    let panes = panes
        .into_iter()
        .map(|pane| {
            Ok(TerminalPaneScan {
                session_title: pane.displayed.then(|| session_title(&pane)).flatten(),
                session_tool: pane
                    .displayed
                    .then(|| TerminalTool::from_process_name(&pane.foreground_process_name))
                    .flatten(),
                foreground: TerminalForeground::from_process_name(&pane.foreground_process_name),
                pane_id: pane.pane_id,
                session_name: TerminalActivitySessionName::try_from(pane.session_name)?,
            })
        })
        .collect::<Result<Vec<_>, mimux_models::terminal_activity::TerminalActivitySessionNameError>>()
        .map_err(|_| TerminalActivityInspectionError::InvalidOutput)?;
    TerminalSessionScan::try_new(panes).map_err(|_| TerminalActivityInspectionError::InvalidOutput)
}

/// Names an untitled pane after its foreground process, as a shell prompt is still informative.
fn session_title(pane: &TerminalPaneInspection) -> Option<TerminalTitle> {
    TerminalTitle::from_text(&pane.title).or_else(|| {
        let process = &pane.foreground_process_name;
        TerminalTitle::from_text(process.trim_prefix('-'))
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{SessionName, terminal_activity::TerminalPaneId};

    use super::*;
    use crate::{
        ports::terminal_activity_client::{TerminalOutputEvent, TerminalOutputObserver},
        terminal::inspect_terminal_activity,
    };

    struct Panes(Vec<TerminalPaneInspection>);

    struct NoObserver;

    impl TerminalOutputObserver for NoObserver {
        fn next_event(
            &mut self,
        ) -> impl Future<Output = Result<TerminalOutputEvent, TerminalActivityInspectionError>> + Send
        {
            std::future::ready(Err(TerminalActivityInspectionError::InvalidOutput))
        }

        async fn shutdown(self) {}
    }

    impl TerminalActivityClient for Panes {
        type Observer = NoObserver;

        fn inspect_panes(
            &self,
        ) -> impl Future<
            Output = Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError>,
        > + Send {
            std::future::ready(Ok(self.0.clone()))
        }

        fn observe_output(
            &self,
            _name: &SessionName,
        ) -> Result<Self::Observer, TerminalActivityInspectionError> {
            Ok(NoObserver)
        }
    }

    fn pane(
        session: &str,
        id: u32,
        process: &str,
        displayed: bool,
        title: &str,
    ) -> TerminalPaneInspection {
        TerminalPaneInspection {
            session_name: SessionName::try_new(session.to_owned()).unwrap(),
            pane_id: TerminalPaneId::new(id),
            foreground_process_name: process.to_owned(),
            displayed,
            title: title.to_owned(),
        }
    }

    #[tokio::test]
    async fn sessions_take_their_displayed_pane_title_or_its_process_name() {
        let scan = inspect_terminal_activity::execute(
            InspectTerminalActivity,
            &Panes(vec![
                pane("work", 0, "zsh", false, "Hidden pane"),
                pane("work", 1, "claude", true, "\u{2733} Fix bug"),
                pane("idle", 2, "-zsh", true, ""),
                pane("blank", 3, "", true, " "),
            ]),
        )
        .await
        .unwrap();
        let title = |session: &str| {
            scan.title(&SessionName::try_new(session.to_owned()).unwrap())
                .map(ToString::to_string)
        };
        assert_eq!(title("work").as_deref(), Some("\u{2733} Fix bug"));
        assert_eq!(title("idle").as_deref(), Some("zsh"));
        assert_eq!(title("blank"), None);
    }

    #[tokio::test]
    async fn sessions_take_the_tool_their_displayed_pane_runs() {
        let scan = inspect_terminal_activity::execute(
            InspectTerminalActivity,
            &Panes(vec![
                pane("tasks", 0, "pwf", true, ""),
                pane("changes", 1, "pwf", false, ""),
                pane("changes", 2, "gtl", true, ""),
                pane("hidden", 3, "git-tools", false, ""),
            ]),
        )
        .await
        .unwrap();
        let tool = |session: &str| scan.tool(&SessionName::try_new(session.to_owned()).unwrap());
        assert_eq!(tool("tasks"), Some(TerminalTool::Pwf));
        assert_eq!(tool("changes"), Some(TerminalTool::Gtl));
        assert_eq!(tool("hidden"), None);
    }
}
