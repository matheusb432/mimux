//! The desktop's renderer port, answered by the window shell through [`RenderRequest`]s.

use std::time::Duration;

use mimux_application::ghostty::ports::{DesktopRenderer, NativeTab, NativeTabUpdate};
use mimux_models::ghostty::ActivationToken;
use tokio::sync::{mpsc, oneshot};

use crate::window_shell::{RenderRequest, Reply, ShellCommand};

/// Bounds every request, so a window stuck closing a tab fails the request instead of stalling
/// every later desktop event.
const RENDERER_CALL_TIMEOUT: Duration = Duration::from_secs(10);

pub struct ShellRenderer {
    commands: mpsc::Sender<ShellCommand>,
}

impl ShellRenderer {
    #[must_use]
    pub const fn new(commands: mpsc::Sender<ShellCommand>) -> Self {
        Self { commands }
    }

    /// Sends a command that expects no answer; `false` when the window stayed full past the call
    /// timeout or closed, so the command was dropped.
    pub async fn notify(&self, command: ShellCommand) -> bool {
        matches!(
            tokio::time::timeout(RENDERER_CALL_TIMEOUT, self.commands.send(command)).await,
            Ok(Ok(()))
        )
    }

    async fn call<T>(&self, request: impl FnOnce(Reply<T>) -> RenderRequest) -> anyhow::Result<T> {
        let (reply, answer) = oneshot::channel();
        let answered = tokio::time::timeout(RENDERER_CALL_TIMEOUT, async {
            self.commands
                .send(ShellCommand::Render(request(reply)))
                .await
                .ok()?;
            answer.await.ok()
        })
        .await;
        match answered {
            Ok(Some(result)) => Ok(result?),
            Ok(None) => anyhow::bail!("the window closed"),
            Err(_) => anyhow::bail!("the window did not answer within {RENDERER_CALL_TIMEOUT:?}"),
        }
    }
}

impl DesktopRenderer for ShellRenderer {
    async fn tabs(&self) -> anyhow::Result<Vec<NativeTab>> {
        self.call(RenderRequest::Tabs).await
    }

    async fn update_tabs(&self, update: &NativeTabUpdate) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::UpdateTabs(update.clone(), reply))
            .await
    }

    async fn create_picker_tab(&self) -> anyhow::Result<()> {
        self.call(RenderRequest::CreatePickerTab).await
    }

    async fn close_tab(&self, id: u64) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::CloseTab(id, reply)).await
    }

    async fn focus_tab(&self, id: u64) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::FocusTab(id, reply)).await
    }

    async fn present(&self, activation_token: Option<&ActivationToken>) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::Present(activation_token.cloned(), reply))
            .await
    }

    async fn set_tab_title(&self, id: u64, title: &str) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::SetTabTitle(id, title.to_owned(), reply))
            .await
    }

    async fn reload(&self) -> anyhow::Result<()> {
        self.call(RenderRequest::Reload).await
    }
}
