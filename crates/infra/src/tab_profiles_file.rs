//! File-backed adapter for the shared tab-profiles config: locked atomic TOML
//! persistence at the XDG config path.

use std::path::{Path, PathBuf};

use application::ports::TabProfilesRepo;
use wire::TabProfilesConfig;

/// The production [`TabProfilesRepo`]: TOML at a fixed path via the locked
/// atomic store.
#[derive(Debug, Clone)]
pub struct FileTabProfilesRepo {
    pub path: PathBuf,
}

impl TabProfilesRepo for FileTabProfilesRepo {
    fn load(&self) -> TabProfilesConfig {
        load(&self.path)
    }

    fn save(&self, config: &TabProfilesConfig) -> anyhow::Result<()> {
        save(&self.path, config)
    }

    fn update(
        &self,
        mutate: &mut dyn FnMut(&mut TabProfilesConfig),
    ) -> anyhow::Result<TabProfilesConfig> {
        crate::atomic_store::update(
            &self.path,
            |s| toml::from_str(s).ok(),
            |config| Ok(toml::to_string_pretty(config)?),
            mutate,
        )
    }
}

/// The real platform config root: `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn real_config_root() -> Option<PathBuf> {
    dirs::config_dir()
}

/// The tab-profiles config path under an arbitrary config root.
pub fn config_path_in(root: &Path) -> PathBuf {
    root.join("sapp-phone-app").join("tab_profiles.toml")
}

/// Resolves the canonical config path:
/// `$XDG_CONFIG_HOME/sapp-phone-app/tab_profiles.toml`, falling back to
/// `~/.config/sapp-phone-app/tab_profiles.toml`. `None` only on a platform
/// with no resolvable home/config dir.
pub fn default_config_path() -> Option<PathBuf> {
    real_config_root().map(|d| config_path_in(&d))
}

/// Loads the config at `path`, or an empty default if it doesn't exist yet or
/// fails to parse.
pub fn load(path: &Path) -> TabProfilesConfig {
    crate::atomic_store::load(path, |s| toml::from_str(s).ok())
}

/// Writes `config` to `path` (pretty TOML) under the shared atomic-store lock.
///
/// # Errors
///
/// Returns an error if serialization or the underlying atomic write fails.
pub fn save(path: &Path, config: &TabProfilesConfig) -> anyhow::Result<()> {
    crate::atomic_store::save(path, &toml::to_string_pretty(config)?)
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;
    use wire::{TabProfile, TabProfilesConfig};

    use super::*;

    fn work_config() -> TabProfilesConfig {
        TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        }
    }

    #[test]
    fn load_missing_file_returns_default() {
        let dir = tempdir().unwrap();
        assert_eq!(
            load(&dir.path().join("tab_profiles.toml")),
            TabProfilesConfig::default()
        );
    }

    #[test]
    fn load_corrupt_file_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("tab_profiles.toml");
        std::fs::write(&path, "not toml").unwrap();

        assert_eq!(load(&path), TabProfilesConfig::default());
    }

    #[test]
    fn save_then_load_round_trips_pretty_toml() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("tab_profiles.toml");
        let config = work_config();

        save(&path, &config).unwrap();

        assert_eq!(load(&path), config);
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("active_profile = \"work\"\n"));
    }

    #[test]
    fn repo_update_mutates_the_stored_value() {
        let dir = tempdir().unwrap();
        let repo = FileTabProfilesRepo {
            path: dir.path().join("tab_profiles.toml"),
        };
        save(&repo.path, &work_config()).unwrap();

        let got = repo
            .update(&mut |config| {
                config.profiles[0].tabs.push("proj-b".into());
            })
            .unwrap();

        assert_eq!(got.profiles[0].tabs, vec!["proj-a", "proj-b"]);
        assert_eq!(load(&repo.path).profiles[0].tabs, vec!["proj-a", "proj-b"]);
    }

    #[test]
    fn config_path_in_appends_the_canonical_config_path() {
        assert_eq!(
            config_path_in(std::path::Path::new("/tmp/root")),
            std::path::PathBuf::from("/tmp/root/sapp-phone-app/tab_profiles.toml")
        );
    }
}
