use super::ports::DesktopClient;

/// Requires a multiplexer lifecycle: its sessions outlive the server, which the native windows
/// reattach to after it restarts, and the server types commands into their panes, as Ask's
/// conversations need.
#[cqrsy::query]
pub async fn execute(_query: (), client: &impl DesktopClient) -> anyhow::Result<()> {
    anyhow::ensure!(
        client.terminal_lifecycle().await?.multiplexer().is_some(),
        "the desktop requires the server's tmux or herdr-core terminal lifecycle"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};

    use crate::ghostty::test_support::Client;

    #[tokio::test]
    async fn multiplexer_lifecycles_keep_sessions_and_direct_shells_do_not() {
        let mut client = Client::new();
        for (lifecycle, accepted) in [
            (
                TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux),
                true,
            ),
            (
                TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore),
                true,
            ),
            (TerminalShellLifecycle::Shell, false),
        ] {
            client.lifecycle = lifecycle;
            assert_eq!(
                super::execute((), &client).await.is_ok(),
                accepted,
                "{lifecycle:?}"
            );
        }
    }
}
