use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};

use super::ports::DesktopClient;

#[cqrsy::query]
pub async fn execute(_query: (), client: &impl DesktopClient) -> anyhow::Result<()> {
    anyhow::ensure!(
        client.terminal_lifecycle().await?
            == TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux),
        "the managed desktop requires the server's tmux terminal lifecycle"
    );
    Ok(())
}
