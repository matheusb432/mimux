//! The desktop's renderer port, answered by the window shell through [`RenderRequest`]s.

use std::time::Duration;

use mimux_application::ghostty::ports::{DesktopRenderer, NativeTab, NativeTabUpdate};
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

    /// Whether the window shows a local shell tab, which [`DesktopRenderer::tabs`] leaves out.
    pub async fn shows_local_shell(&self) -> anyhow::Result<bool> {
        self.call(RenderRequest::ShowsLocalShell).await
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

    async fn set_tab_title(&self, id: u64, title: &str) -> anyhow::Result<()> {
        self.call(|reply| RenderRequest::SetTabTitle(id, title.to_owned(), reply))
            .await
    }

    async fn reload(&self) -> anyhow::Result<()> {
        self.call(RenderRequest::Reload).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        test_fixtures::HeadlessWindow,
        window_capabilities::WindowCapabilities,
        window_shell::{RenderError, WindowEffect},
    };

    /// Asks `window` to reload through the port, answering as the window's command loop does.
    fn reload(window: &mut HeadlessWindow) -> anyhow::Result<()> {
        let (shell, runtime) = (&mut window.shell, &window.runtime);
        let (commands, mut receiver) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        runtime.block_on(async {
            let (reloaded, ()) = tokio::join!(renderer.reload(), async {
                shell.handle(receiver.recv().await.unwrap());
            });
            reloaded
        })
    }

    #[test]
    fn a_reload_has_the_window_load_its_configuration_until_it_closes() {
        let mut window = HeadlessWindow::new(WindowCapabilities::MAIN);
        window.shell.take_effects();

        reload(&mut window).unwrap();
        assert_eq!(window.shell.take_effects(), [WindowEffect::ReloadConfig]);

        window.shell.teardown();
        window.shell.take_effects();
        assert_eq!(
            reload(&mut window).unwrap_err().to_string(),
            "the window is closing"
        );
        assert_eq!(window.shell.take_effects(), []);
    }

    #[tokio::test]
    async fn a_closed_window_or_a_request_it_drops_fails_the_call() {
        let (commands, receiver) = mpsc::channel(1);
        drop(receiver);
        let closed = ShellRenderer::new(commands).reload().await.unwrap_err();
        assert_eq!(closed.to_string(), "the window closed");

        let (commands, mut receiver) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        let (dropped, ()) = tokio::join!(renderer.reload(), async {
            drop(receiver.recv().await);
        });
        assert_eq!(dropped.unwrap_err().to_string(), "the window closed");
    }

    /// Answers the next command with `answer` when it asks to focus tab 7, and drops it otherwise.
    async fn answer_focus(
        receiver: &mut mpsc::Receiver<ShellCommand>,
        answer: Result<(), RenderError>,
    ) {
        if let Some(ShellCommand::Render(RenderRequest::FocusTab(7, reply))) = receiver.recv().await
        {
            let _ = reply.send(answer);
        }
    }

    #[tokio::test]
    async fn the_windows_answer_ends_the_call() {
        let (commands, mut receiver) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        let (focused, ()) =
            tokio::join!(renderer.focus_tab(7), answer_focus(&mut receiver, Ok(())));
        focused.unwrap();
        let (refused, ()) = tokio::join!(
            renderer.focus_tab(7),
            answer_focus(&mut receiver, Err(RenderError::Closing))
        );
        assert_eq!(refused.unwrap_err().to_string(), "the window is closing");
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_the_window_holds_unanswered_fails_the_call_at_the_timeout() {
        let (commands, mut receiver) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        let started = tokio::time::Instant::now();

        let (focused, held) = tokio::join!(renderer.focus_tab(7), receiver.recv());

        assert_eq!(
            focused.unwrap_err().to_string(),
            format!("the window did not answer within {RENDERER_CALL_TIMEOUT:?}")
        );
        assert_eq!(started.elapsed(), RENDERER_CALL_TIMEOUT);
        // The window still holds the request and may apply it later, which the desktop learns
        // when it next reads the tabs.
        assert!(matches!(
            held,
            Some(ShellCommand::Render(RenderRequest::FocusTab(7, _)))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_notice_the_window_does_not_take_in_time_or_after_closing_is_dropped() {
        let (commands, receiver) = mpsc::channel(1);
        let renderer = ShellRenderer::new(commands);
        let notice = || ShellCommand::MoveFailed("not saved".to_owned());
        assert!(renderer.notify(notice()).await);

        let started = tokio::time::Instant::now();
        assert!(!renderer.notify(notice()).await);
        assert_eq!(started.elapsed(), RENDERER_CALL_TIMEOUT);

        drop(receiver);
        assert!(!renderer.notify(notice()).await);
    }
}
