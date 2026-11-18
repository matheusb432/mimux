//! Remembers view choices across starts through the client's box-local state file.

use std::{path::PathBuf, time::Duration};

use pwf_client::view_state::TuiViewState;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

/// Bounds how long quitting waits for the latest choice to reach the file.
const QUIT_WRITE_WAIT: Duration = Duration::from_secs(1);

/// Writes each newly seen choice, including those sent just before the sender closed.
async fn write_latest(
    path: PathBuf,
    mut records_hidden: watch::Receiver<bool>,
    errors: mpsc::Sender<String>,
) {
    while records_hidden.changed().await.is_ok() {
        let latest = *records_hidden.borrow_and_update();
        let path = path.clone();
        let stored = tokio::task::spawn_blocking(move || {
            TuiViewState {
                records_hidden: latest,
            }
            .store_to(&path)
        })
        .await;
        if let Err(error) = stored
            .map_err(anyhow::Error::from)
            .and_then(|stored| stored.map_err(anyhow::Error::from))
        {
            let _ = errors.try_send(format!("Cannot remember the list choice: {error:#}"));
        }
    }
}

/// Writes the latest choice outside terminal event handling; quick changes coalesce.
pub(super) struct ViewStateWriter {
    records_hidden: watch::Sender<bool>,
    task: JoinHandle<()>,
    errors: mpsc::Receiver<String>,
}

impl ViewStateWriter {
    pub fn spawn(path: PathBuf, records_hidden: bool) -> Self {
        let (sender, receiver) = watch::channel(records_hidden);
        let (error_sender, errors) = mpsc::channel(1);
        let task = tokio::spawn(write_latest(path, receiver, error_sender));
        Self {
            records_hidden: sender,
            task,
            errors,
        }
    }

    pub fn remember(&self, records_hidden: bool) {
        self.records_hidden.send_replace(records_hidden);
    }

    /// Never resolves once the writer has stopped.
    pub async fn next_error(&mut self) -> String {
        match self.errors.recv().await {
            Some(error) => error,
            None => std::future::pending().await,
        }
    }

    pub async fn finish(self) {
        let Self {
            records_hidden,
            task,
            ..
        } = self;
        drop(records_hidden);
        let _ = tokio::time::timeout(QUIT_WRITE_WAIT, task).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writer_stores_the_latest_choice_before_finishing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tui.toml");
        let writer = ViewStateWriter::spawn(path.clone(), false);
        for records_hidden in [true, false, true] {
            writer.remember(records_hidden);
        }
        writer.finish().await;
        assert!(TuiViewState::load_from(&path).unwrap().records_hidden);
    }
}
