//! Release-application prerequisite, browser lifetime, and journey evidence.

use std::path::PathBuf;

use anyhow::Result;

use crate::{
    app,
    browser::{self, Session},
    evidence::Recording,
};

/// A running spec, keeping its server alive through capture and browser shutdown.
pub struct Spec {
    /// The isolated context and page this spec drives.
    pub session: Session,
    /// The isolated application this spec drives.
    pub server: app::ServerProcess,
    recording: Recording,
}

impl Spec {
    /// Starts the isolated application and browser for `name`.
    ///
    /// # Errors
    ///
    /// Returns an error when the built application or browser cannot be started.
    pub async fn start(name: &str, server_options: app::ServerOptions) -> Result<Self> {
        Self::start_with(name, server_options, |options| options).await
    }

    /// Starts the isolated application and a configured browser for `name`.
    ///
    /// # Errors
    ///
    /// Returns an error when the built application or browser cannot be started.
    pub async fn start_with<F>(
        name: &str,
        server_options: app::ServerOptions,
        configure: F,
    ) -> Result<Self>
    where
        F: FnOnce(
            playwright_rs::protocol::BrowserContextOptionsBuilder,
        ) -> playwright_rs::protocol::BrowserContextOptionsBuilder,
    {
        let engine = browser::Engine::from_env()?;
        let recording = Recording::new(engine, name)?;
        if let Some(reason) = app::built_app_missing_reason() {
            anyhow::bail!("{reason}");
        }
        let server = app::start(server_options).await?;
        let session = browser::open_with_engine(engine, configure).await?;
        Ok(Self {
            session,
            server,
            recording,
        })
    }

    /// Writes the spec's evidence according to `outcome` and returns it.
    ///
    /// Call this instead of propagating with `?` from the spec body, so a
    /// failure still leaves evidence behind.
    ///
    /// # Errors
    ///
    /// Returns the journey error, or a capture or cleanup error after a passing journey.
    pub async fn finish(self, outcome: Result<()>) -> Result<()> {
        let saved = self
            .recording
            .finish(&self.session.page, outcome.is_ok())
            .await;
        let closed = self.session.close().await;
        match (outcome, saved) {
            (Err(failure), Ok(written)) if !written.is_empty() => {
                Err(failure.context(format!("evidence saved to {}", join_paths(&written))))
            }
            (Err(failure), _) => Err(failure),
            (Ok(()), Ok(_)) => closed,
            (Ok(()), Err(evidence_failure)) => Err(evidence_failure),
        }
    }
}

/// Renders written evidence paths as one comma-separated line.
fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
