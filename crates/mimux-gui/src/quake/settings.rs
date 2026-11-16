//! The quake's saved state: its picker's profile, its sessions, the one it showed last, and the
//! scratch session it started for each startup project, as JSON in the port's directory beside
//! the session window's settings.

use std::path::Path;

use mimux_models::{
    HostSession, ProfileId, ProjectId, SessionName, connections::ConfiguredServerPort,
};
use mimux_wire::quake::{SavedQuake, SavedQuakeStartupSession};

use super::startup::{StartupScratchSession, StartupScratchSessions};
use crate::port_state_file::PortStateFile;

/// What the quake restores at launch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct QuakeSettings {
    pub profile: Option<ProfileId>,
    pub sessions: Vec<HostSession>,
    pub shown: Option<HostSession>,
    pub startup_scratch: StartupScratchSessions,
}

pub(super) struct QuakeSettingsFile {
    file: PortStateFile<SavedQuake>,
}

impl QuakeSettingsFile {
    pub(super) fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "quake.json"),
        }
    }

    /// Reads the saved state, skipping sessions, startup projects, and a profile that are no
    /// longer valid names; a missing file or field is empty, and fields it does not know are
    /// ignored.
    pub(super) fn load(&self) -> anyhow::Result<QuakeSettings> {
        let saved = self.file.load_or_default()?;
        Ok(QuakeSettings {
            profile: saved
                .profile
                .and_then(|profile| ProfileId::try_new(profile).ok()),
            sessions: saved
                .sessions
                .iter()
                .filter_map(|key| HostSession::from_key(key))
                .collect(),
            shown: saved.shown.as_deref().and_then(HostSession::from_key),
            startup_scratch: StartupScratchSessions::from_saved(
                saved.startup_sessions.into_iter().filter_map(|saved| {
                    Some(StartupScratchSession {
                        project: ProjectId::try_new(saved.project).ok()?,
                        session: SessionName::try_new(saved.session).ok()?,
                    })
                }),
            ),
        })
    }

    /// Replaces the file whole, so a crash leaves the previous state or the new one, and leaves a
    /// file that already holds `settings` untouched.
    pub(super) fn save(&self, settings: &QuakeSettings) -> anyhow::Result<()> {
        let saved = SavedQuake {
            profile: settings.profile.map(|profile| *profile.as_ref()),
            sessions: settings.sessions.iter().map(HostSession::key).collect(),
            shown: settings.shown.as_ref().map(HostSession::key),
            startup_sessions: settings
                .startup_scratch
                .as_slice()
                .iter()
                .map(|entry| SavedQuakeStartupSession {
                    project: entry.project.to_string(),
                    session: entry.session.to_string(),
                })
                .collect(),
        };
        self.file.save(&saved)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_fixtures::{local, project_id, remote, session_name};

    #[test]
    fn saved_sessions_round_trip_and_invalid_entries_are_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let file = QuakeSettingsFile::new(&directory.path().join("config.toml"), port);
        assert_eq!(file.load().unwrap(), QuakeSettings::default());

        let settings = QuakeSettings {
            profile: Some(ProfileId::try_new(2).unwrap()),
            sessions: vec![local("quake"), remote("notebook", "quake-1")],
            shown: Some(remote("notebook", "quake-1")),
            startup_scratch: StartupScratchSessions::from_saved([StartupScratchSession {
                project: project_id("MUX"),
                session: session_name("quake"),
            }]),
        };
        file.save(&settings).unwrap();
        let path = directory.path().join("gui/7681/quake.json");
        assert_eq!(file.load().unwrap(), settings);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains(r#""notebook:quake-1""#)
        );

        fs::write(
            &path,
            r#"{"profile":0,"sessions":["quake","bad name","h:"],"startup_sessions":[
                {"project":"MUX","session":"quake"},{"project":"bad id","session":"quake-1"},
                {"project":"DOC","session":"bad name"}]}"#,
        )
        .unwrap();
        let loaded = file.load().unwrap();
        assert_eq!(loaded.profile, None);
        assert_eq!(loaded.sessions, settings.sessions[..1]);
        assert_eq!(loaded.shown, None);
        assert_eq!(loaded.startup_scratch, settings.startup_scratch);

        fs::write(&path, r#"{"sessions":["quake"],"shown":"quake"}"#).unwrap();
        assert_eq!(
            file.load().unwrap().startup_scratch,
            StartupScratchSessions::default(),
            "an older quake's file remembers no startup session"
        );

        fs::write(&path, r#"{"sessions":["quake"],"pinned":true}"#).unwrap();
        assert_eq!(
            file.load().unwrap().sessions,
            settings.sessions[..1],
            "a newer quake's fields are ignored"
        );
        fs::write(&path, r#"{"sessions":"quake"}"#).unwrap();
        assert!(
            file.load().is_err(),
            "a malformed known field is not a quake"
        );
    }
}
