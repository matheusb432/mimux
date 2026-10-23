//! The quake's saved state: its picker's profile and its sessions, as JSON in the port's
//! directory beside the session window's settings.

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_models::{HostSession, ProfileId, connections::ConfiguredServerPort};
use mimux_wire::quake::SavedQuake;

use crate::port_directory;

/// What the quake restores at launch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct QuakeSettings {
    pub profile: Option<ProfileId>,
    pub sessions: Vec<HostSession>,
}

pub(super) struct QuakeSettingsFile {
    path: PathBuf,
}

impl QuakeSettingsFile {
    pub(super) fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            path: port_directory::path(configuration, port).join("quake.json"),
        }
    }

    /// Reads the saved state, skipping sessions and a profile that are no longer valid names; a
    /// missing file is an empty quake.
    pub(super) fn load(&self) -> anyhow::Result<QuakeSettings> {
        let saved: SavedQuake = match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("reading `{}`", self.path.display()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => SavedQuake::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading `{}`", self.path.display()));
            }
        };
        Ok(QuakeSettings {
            profile: saved
                .profile
                .and_then(|profile| ProfileId::try_new(profile).ok()),
            sessions: saved
                .sessions
                .iter()
                .filter_map(|key| HostSession::from_key(key))
                .collect(),
        })
    }

    /// Replaces the file whole, so a crash leaves the previous state or the new one.
    pub(super) fn save(&self, settings: &QuakeSettings) -> anyhow::Result<()> {
        let saved = SavedQuake {
            profile: settings.profile.map(|profile| *profile.as_ref()),
            sessions: settings.sessions.iter().map(HostSession::key).collect(),
        };
        let persist = || -> anyhow::Result<()> {
            let directory = self.path.parent().context("the quake has no directory")?;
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
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    #[test]
    fn saved_sessions_round_trip_and_invalid_entries_are_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let file = QuakeSettingsFile::new(&directory.path().join("config.toml"), port);
        assert_eq!(file.load().unwrap(), QuakeSettings::default());

        let settings = QuakeSettings {
            profile: Some(ProfileId::try_new(2).unwrap()),
            sessions: vec![
                HostSession::local(SessionName::try_new("quake".to_owned()).unwrap()),
                HostSession::remote(
                    RemoteHost::try_new("notebook".to_owned()).unwrap(),
                    SessionName::try_new("quake-1".to_owned()).unwrap(),
                ),
            ],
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
            r#"{"profile":0,"sessions":["quake","bad name","h:"]}"#,
        )
        .unwrap();
        let loaded = file.load().unwrap();
        assert_eq!(loaded.profile, None);
        assert_eq!(loaded.sessions, settings.sessions[..1]);

        fs::write(&path, r#"{"tabs":[]}"#).unwrap();
        assert!(file.load().is_err(), "an unknown field is not a quake");
    }
}
