//! What the session window remembers about itself between launches, as JSON in the port's
//! directory beside the desktop's settings: whether its Agents sidebar is open, how wide, the
//! sessions pinned to its top, whether its Closed list is open, and whether its Branches zone is
//! folded.

use std::path::Path;

use mimux_models::{HostSession, connections::ConfiguredServerPort};
use mimux_wire::session_window::SavedSessionWindow;

use crate::port_state_file::{PortStateFile, PortStateWriter};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionWindowState {
    pub agents_panel_open: bool,
    /// In logical pixels; `None` until the sidebar was first shown.
    pub agents_panel_width: Option<u32>,
    /// Earliest first, each as its [`HostSession::key`].
    pub pinned_agent_sessions: Vec<HostSession>,
    /// Whether the sidebar's Closed list shows its rows; it starts folded.
    pub agents_closed_open: bool,
    /// Whether the sidebar's Branches zone is folded; it starts open.
    pub agents_branches_folded: bool,
}

#[derive(Clone, Debug)]
pub struct SessionWindowStateFile {
    file: PortStateFile<SavedSessionWindow>,
}

impl SessionWindowStateFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "window.json"),
        }
    }

    /// Reads the remembered state; a missing file keeps the defaults, fields it does not know are
    /// ignored, a field holding a value of another type keeps its default, and a pinned session
    /// that no longer names one is skipped.
    pub fn load(&self) -> anyhow::Result<SessionWindowState> {
        let saved = self.file.load_or_default()?;
        Ok(SessionWindowState {
            agents_panel_open: saved.agents_panel_open,
            agents_panel_width: saved.agents_panel_width,
            pinned_agent_sessions: saved
                .pinned_agent_sessions
                .iter()
                .filter_map(|key| HostSession::from_key(key))
                .collect(),
            agents_closed_open: saved.agents_closed_open,
            agents_branches_folded: saved.agents_branches_folded,
        })
    }

    /// Saves from here on through a thread of its own, so the window does not wait for the disk.
    #[must_use]
    pub fn into_writer(self) -> SessionWindowStateWriter {
        SessionWindowStateWriter(PortStateWriter::start(self.file))
    }
}

/// Saves the session window's state in the order the window changed it, logging failures; once
/// dropped, the file holds the last state saved.
pub struct SessionWindowStateWriter(PortStateWriter<SavedSessionWindow>);

impl SessionWindowStateWriter {
    pub fn save(&self, state: &SessionWindowState) {
        self.0.save(SavedSessionWindow {
            agents_panel_open: state.agents_panel_open,
            agents_panel_width: state.agents_panel_width,
            pinned_agent_sessions: state
                .pinned_agent_sessions
                .iter()
                .map(HostSession::key)
                .collect(),
            agents_closed_open: state.agents_closed_open,
            agents_branches_folded: state.agents_branches_folded,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn file(directory: &Path) -> SessionWindowStateFile {
        SessionWindowStateFile::new(
            &directory.join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        )
    }

    #[test]
    fn the_sidebar_its_pins_and_its_closed_list_survive_a_relaunch_and_start_closed_and_empty() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        assert_eq!(file.load().unwrap(), SessionWindowState::default());
        let open = SessionWindowState {
            agents_panel_open: true,
            agents_panel_width: Some(520),
            pinned_agent_sessions: vec![
                HostSession::from_key("atlas").unwrap(),
                HostSession::from_key("gus:quill").unwrap(),
            ],
            agents_closed_open: true,
            agents_branches_folded: true,
        };
        let writer = file.clone().into_writer();
        writer.save(&open);
        drop(writer);
        assert_eq!(file.load().unwrap(), open);
        assert!(directory.path().join("gui/7681/window.json").is_file());
    }

    #[test]
    fn a_file_the_previous_window_wrote_reads() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        let saved = directory.path().join("gui/7681/window.json");
        fs::create_dir_all(saved.parent().unwrap()).unwrap();
        fs::write(
            &saved,
            r#"{
  "agents_closed_open": false,
  "agents_panel_open": true,
  "agents_panel_width": null,
  "pinned_agent_sessions": [
    "atlas",
    "bad name",
    "gus:quill"
  ],
  "later": 1
}"#,
        )
        .unwrap();
        assert_eq!(
            file.load().unwrap(),
            SessionWindowState {
                agents_panel_open: true,
                agents_panel_width: None,
                pinned_agent_sessions: vec![
                    HostSession::from_key("atlas").unwrap(),
                    HostSession::from_key("gus:quill").unwrap(),
                ],
                agents_closed_open: false,
                agents_branches_folded: false,
            }
        );
    }

    #[test]
    fn a_field_of_another_type_keeps_its_default_alone_and_the_pins_survive_it() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        let saved = directory.path().join("gui/7681/window.json");
        fs::create_dir_all(saved.parent().unwrap()).unwrap();
        fs::write(
            &saved,
            r#"{
  "agents_closed_open": true,
  "agents_panel_open": "yes",
  "agents_panel_width": -40,
  "pinned_agent_sessions": ["atlas", 7, "gus:quill"]
}"#,
        )
        .unwrap();
        assert_eq!(
            file.load().unwrap(),
            SessionWindowState {
                agents_panel_open: false,
                agents_panel_width: None,
                pinned_agent_sessions: vec![
                    HostSession::from_key("atlas").unwrap(),
                    HostSession::from_key("gus:quill").unwrap(),
                ],
                agents_closed_open: true,
                agents_branches_folded: false,
            }
        );

        fs::write(
            &saved,
            r#"{"agents_panel_open": true, "pinned_agent_sessions": "atlas"}"#,
        )
        .unwrap();
        assert_eq!(
            file.load().unwrap(),
            SessionWindowState {
                agents_panel_open: true,
                ..SessionWindowState::default()
            }
        );
    }
}
