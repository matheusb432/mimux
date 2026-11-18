use std::{io::Write, process::Stdio, time::Duration};

use anyhow::Context as _;
use ratatui::crossterm::{clipboard::CopyToClipboard, execute};
use tokio::{io::AsyncWriteExt as _, process::Command, task::JoinHandle};

const COPY_WAIT_MAX: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Clipboard {
    tmux: bool,
    pending: Option<String>,
    task: Option<JoinHandle<anyhow::Result<()>>>,
}

impl Clipboard {
    pub fn new() -> Self {
        Self {
            tmux: std::env::var_os("TMUX").is_some_and(|value| !value.is_empty()),
            pending: None,
            task: None,
        }
    }

    pub fn copy(&mut self, output: &mut impl Write, text: String) -> anyhow::Result<()> {
        if self.tmux {
            self.pending = Some(text);
            self.start_pending();
        } else {
            execute!(output, CopyToClipboard::to_clipboard_from(text))?;
        }
        Ok(())
    }

    pub const fn busy(&self) -> bool {
        self.task.is_some()
    }

    fn start_pending(&mut self) {
        if self.task.is_none()
            && let Some(text) = self.pending.take()
        {
            self.task = Some(tokio::spawn(async move {
                tokio::time::timeout(COPY_WAIT_MAX, copy_tmux(text))
                    .await
                    .context("tmux clipboard timed out")?
            }));
        }
    }

    pub async fn completed(&mut self) -> anyhow::Result<()> {
        let result = match &mut self.task {
            Some(task) => match task.await {
                Ok(result) => result,
                Err(error) => Err(error.into()),
            },
            None => std::future::pending().await,
        };
        self.task = None;
        self.start_pending();
        result
    }

    pub async fn finish(&mut self) -> anyhow::Result<()> {
        while self.busy() {
            self.completed().await?;
        }
        Ok(())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

async fn copy_tmux(text: String) -> anyhow::Result<()> {
    let mut child = Command::new("tmux")
        .args(["load-buffer", "-w", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("start tmux clipboard command")?;
    let mut input = child.stdin.take().context("open tmux clipboard input")?;
    input.write_all(text.as_bytes()).await?;
    drop(input);
    let status = child.wait().await?;
    anyhow::ensure!(status.success(), "tmux load-buffer -w failed: {status}");
    Ok(())
}
