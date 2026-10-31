//! What the session window remembers about itself between launches, as JSON in the port's
//! directory beside the desktop's settings: whether its Agents sidebar is open, and the sessions
//! pinned to its top.

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_models::{HostSession, connections::ConfiguredServerPort};

use crate::port_directory;

const AGENTS_PANEL_OPEN_KEY: &str = "agents_panel_open";
const PINNED_AGENT_SESSIONS_KEY: &str = "pinned_agent_sessions";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionWindowState {
    pub agents_panel_open: bool,
    /// Earliest first, each as its [`HostSession::key`].
    pub pinned_agent_sessions: Vec<HostSession>,
}

#[derive(Clone, Debug)]
pub struct SessionWindowStateFile {
    path: PathBuf,
}

impl SessionWindowStateFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            path: port_directory::path(configuration, port).join("window.json"),
        }
    }

    /// Reads the remembered state; a missing file, or a key it lacks, keeps the default, and a
    /// pinned session that no longer names one is skipped.
    pub fn load(&self) -> anyhow::Result<SessionWindowState> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(SessionWindowState::default());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("reading `{}`", self.path.display()));
            }
        };
        let saved: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("reading `{}`", self.path.display()))?;
        Ok(SessionWindowState {
            agents_panel_open: saved
                .get(AGENTS_PANEL_OPEN_KEY)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or_default(),
            pinned_agent_sessions: saved
                .get(PINNED_AGENT_SESSIONS_KEY)
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .filter_map(HostSession::from_key)
                .collect(),
        })
    }

    /// Replaces the file whole, so a crash leaves the previous state or the new one.
    pub fn save(&self, state: &SessionWindowState) -> anyhow::Result<()> {
        let pinned: Vec<String> = state
            .pinned_agent_sessions
            .iter()
            .map(HostSession::key)
            .collect();
        let saved = serde_json::json!({
            AGENTS_PANEL_OPEN_KEY: state.agents_panel_open,
            PINNED_AGENT_SESSIONS_KEY: pinned,
        });
        let persist = || -> anyhow::Result<()> {
            let directory = self.path.parent().context("the window has no directory")?;
            fs::create_dir_all(directory)?;
            let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
            temporary.write_all(&serde_json::to_vec_pretty(&saved)?)?;
            temporary.as_file().sync_all()?;
            temporary.persist(&self.path)?;
            Ok(())
        };
        persist().with_context(|| format!("writing `{}`", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_and_its_pins_survive_a_relaunch_and_start_closed_and_empty() {
        let directory = tempfile::tempdir().unwrap();
        let file = SessionWindowStateFile::new(
            &directory.path().join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        );
        assert_eq!(file.load().unwrap(), SessionWindowState::default());
        let open = SessionWindowState {
            agents_panel_open: true,
            pinned_agent_sessions: vec![
                HostSession::from_key("atlas").unwrap(),
                HostSession::from_key("gus:quill").unwrap(),
            ],
        };
        file.save(&open).unwrap();
        assert_eq!(file.load().unwrap(), open);
        assert!(directory.path().join("gui/7681/window.json").is_file());
    }
}
