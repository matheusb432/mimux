//! Each Ask conversation's session, kept as JSON in the port's directory beside the quake's.

use std::{collections::HashMap, path::Path};

use mimux_models::{ScratchSessionBase, SessionName, connections::ConfiguredServerPort};
use mimux_wire::ask::SavedAskSessions;

use crate::port_state_file::PortStateFile;

/// Each conversation's session, keyed by the conversation's scratch session name base.
pub(super) type AskSessions = HashMap<ScratchSessionBase, SessionName>;

pub(super) struct AskSessionsFile {
    file: PortStateFile<SavedAskSessions>,
}

impl AskSessionsFile {
    pub(super) fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "ask.json"),
        }
    }

    /// Reads the saved sessions, skipping entries that are no longer valid names; a missing file
    /// holds none, and fields it does not know are ignored.
    pub(super) fn load(&self) -> anyhow::Result<AskSessions> {
        let saved = self.file.load_or_default()?;
        Ok(saved
            .sessions
            .into_iter()
            .filter_map(|(base, session)| {
                let base = ScratchSessionBase::try_new(SessionName::try_new(base).ok()?).ok()?;
                Some((base, SessionName::try_new(session).ok()?))
            })
            .collect())
    }

    /// Replaces the file whole, so a crash leaves the previous sessions or the new ones, and leaves
    /// a file that already holds `sessions` untouched.
    pub(super) fn save(&self, sessions: &AskSessions) -> anyhow::Result<()> {
        let saved = SavedAskSessions {
            sessions: sessions
                .iter()
                .map(|(base, session)| (base.to_string(), session.to_string()))
                .collect(),
        };
        self.file.save(&saved)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn name(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn saved_sessions_round_trip_and_invalid_entries_are_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let file = AskSessionsFile::new(&directory.path().join("config.toml"), port);
        assert_eq!(file.load().unwrap(), AskSessions::new());

        let sessions = AskSessions::from([
            (
                ScratchSessionBase::try_new(name("ask")).unwrap(),
                name("ask"),
            ),
            (
                ScratchSessionBase::try_new(name("ask-mimux")).unwrap(),
                name("ask-mimux-1"),
            ),
        ]);
        file.save(&sessions).unwrap();
        assert_eq!(file.load().unwrap(), sessions);

        let path = file.file.path();
        assert_eq!(path, directory.path().join("gui/7681/ask.json"));
        fs::write(
            path,
            r#"{"sessions":{"ask":"ask","scratch-x":"ask-1","ask-two":"two words"},"later":1}"#,
        )
        .unwrap();
        assert_eq!(
            file.load().unwrap(),
            AskSessions::from([(
                ScratchSessionBase::try_new(name("ask")).unwrap(),
                name("ask")
            )])
        );
        fs::write(path, r#"{"sessions":["ask"]}"#).unwrap();
        assert!(file.load().is_err(), "a malformed known field is refused");
    }
}
