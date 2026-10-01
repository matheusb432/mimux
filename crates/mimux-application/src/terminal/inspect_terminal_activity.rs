use mimux_models::terminal_activity::{TerminalForeground, TerminalSessionForegrounds};

use crate::ports::terminal_activity_client::{
    TerminalActivityClient, TerminalActivityInspectionError,
};

#[derive(Debug)]
pub struct InspectTerminalActivity;

#[cqrsy::query]
pub async fn execute(
    _: InspectTerminalActivity,
    client: &impl TerminalActivityClient,
) -> Result<TerminalSessionForegrounds, TerminalActivityInspectionError> {
    TerminalSessionForegrounds::try_new(client.inspect_panes().await?.into_iter().map(|pane| {
        (
            pane.session_name,
            pane.pane_id,
            TerminalForeground::from_process_name(&pane.foreground_process_name),
        )
    }))
    .map_err(|_| TerminalActivityInspectionError::InvalidOutput)
}
