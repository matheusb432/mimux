use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use mimux_client::local_server;
#[cfg(target_os = "linux")]
use mimux_client::local_server::gui_settings::{
    ConfigurationKey, GuiSettingTableError, find_gui_setting,
};
use mimux_models::{MachineName, connections::ConfiguredServerPort};
use toml_edit::{DocumentMut, Item, value};

use crate::error::Error;

/// The picker's key table and the key the configuration sets it at.
#[cfg(target_os = "linux")]
pub(crate) struct GuiSettingsKeys<'document> {
    pub(crate) key: ConfigurationKey,
    pub(crate) table: &'document dyn toml_edit::TableLike,
}

pub struct UserConfig {
    path: PathBuf,
    document: DocumentMut,
    server_port: Option<ConfiguredServerPort>,
}

impl UserConfig {
    pub fn load() -> Result<Self, Error> {
        Ok(Self::load_from(local_server::configuration_path()?)?)
    }

    pub const fn server_port(&self) -> Option<ConfiguredServerPort> {
        self.server_port
    }

    /// Reads `gui.settings.keys`, or `ghostty.settings.keys` when `[gui]` leaves it out, on demand
    /// so a malformed picker keymap cannot block other commands.
    #[cfg(target_os = "linux")]
    pub(crate) fn gui_settings_keys(&self) -> Result<Option<GuiSettingsKeys<'_>>, Error> {
        let invalid = |error: GuiSettingTableError| Error::InvalidInvocation(error.to_string());
        let Some(setting) =
            find_gui_setting(&self.document, &self.path, &["settings", "keys"]).map_err(invalid)?
        else {
            return Ok(None);
        };
        let Some(table) = setting.item.as_table_like() else {
            return Err(invalid(GuiSettingTableError {
                key: setting.key,
                configuration: self.path.clone(),
            }));
        };
        Ok(Some(GuiSettingsKeys {
            key: setting.key,
            table,
        }))
    }

    pub fn save_server_port(&mut self, port: ConfiguredServerPort) -> Result<(), Error> {
        if self.document.get("server").is_none() {
            self.document["server"] = Item::Table(toml_edit::Table::new());
        }
        self.document["server"]["port"] = value(i64::from(port.get()));
        persist(&self.path, &self.document.to_string())?;
        self.server_port = Some(port);
        Ok(())
    }

    /// `remote.name`, this machine's name among the machines that share its workspace. It accepts
    /// what the server's reader, `mimux_infra::remote_hosts::read_name`, accepts; the architecture
    /// gate keeps the CLI from calling it.
    pub fn machine_name(&self) -> Result<Option<MachineName>, Error> {
        let Some(name) = self.remote_key("name") else {
            return Ok(None);
        };
        let invalid = |problem: String| {
            Error::InvalidInvocation(format!(
                "`remote.name` in `{}` {problem}; correct it, or replace it with `--name NAME`",
                self.path.display()
            ))
        };
        let name = name
            .as_str()
            .ok_or_else(|| invalid("is not a string".to_owned()))?;
        MachineName::try_new(name.to_owned())
            .map(Some)
            .map_err(|error| invalid(format!("is `{name}`, but {error}")))
    }

    /// Whether `remote.hosts` names other machines, whose SSH aliases for this one must match its
    /// name; a malformed list counts, so it never lets a guessed name through.
    pub fn lists_remote_hosts(&self) -> bool {
        self.remote_key("hosts")
            .is_some_and(|hosts| hosts.as_array().is_none_or(|hosts| !hosts.is_empty()))
    }

    pub fn save_machine_name(&mut self, name: &MachineName) -> Result<(), Error> {
        match self.document.get("remote") {
            None => self.document["remote"] = Item::Table(toml_edit::Table::new()),
            Some(remote) if remote.is_table_like() => {}
            Some(_) => {
                return Err(Error::InvalidInvocation(format!(
                    "`remote` in `{}` must be a table",
                    self.path.display()
                )));
            }
        }
        self.document["remote"]["name"] = value(name.as_ref());
        persist(&self.path, &self.document.to_string())
    }

    fn remote_key(&self, key: &str) -> Option<&Item> {
        self.document
            .get("remote")
            .and_then(|remote| remote.get(key))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn resolved_path() -> Result<PathBuf, Error> {
        Ok(local_server::configuration_path()?)
    }

    pub(crate) fn load_from(path: PathBuf) -> Result<Self, UserConfigLoadError> {
        let document = local_server::read_configuration(&path)
            .map_err(|error| UserConfigLoadError::Unreadable(error.into()))?;
        let server_port = local_server::configured_port(&document, &path)
            .map_err(|error| UserConfigLoadError::Setting(error.into()))?;
        Ok(Self {
            path,
            document,
            server_port,
        })
    }
}

/// Why the configuration file could not become a [`UserConfig`].
#[derive(Debug, thiserror::Error)]
pub(crate) enum UserConfigLoadError {
    /// The file cannot be read or is not TOML, so none of its settings can be read.
    #[error(transparent)]
    Unreadable(Error),
    /// The file is TOML, but a setting this CLI reads from it is unusable.
    #[error(transparent)]
    Setting(Error),
}

impl From<UserConfigLoadError> for Error {
    fn from(error: UserConfigLoadError) -> Self {
        match error {
            UserConfigLoadError::Unreadable(error) | UserConfigLoadError::Setting(error) => error,
        }
    }
}

pub fn database_path() -> Result<PathBuf, Error> {
    Ok(local_server::database_path()?)
}

/// Replaces the file at `path` whole through a staging file beside it. A symbolic link at `path`
/// stays, and the file it names is replaced, so links that dotfile managers keep survive.
pub(crate) fn persist(path: &Path, contents: &str) -> Result<(), Error> {
    let path = &match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => path.to_owned(),
        Err(error) => {
            return Err(Error::Unexpected(format!(
                "resolving configuration path `{}` failed: {error}",
                path.display()
            )));
        }
    };
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| {
        Error::Unexpected(format!(
            "creating configuration directory `{}` failed: {error}",
            parent.display()
        ))
    })?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|error| {
        Error::Unexpected(format!(
            "creating a temporary configuration beside `{}` failed: {error}",
            path.display()
        ))
    })?;
    temporary.write_all(contents.as_bytes()).map_err(|error| {
        Error::Unexpected(format!(
            "writing configuration for `{}` failed: {error}",
            path.display()
        ))
    })?;
    temporary.as_file().sync_all().map_err(|error| {
        Error::Unexpected(format!(
            "syncing configuration for `{}` failed: {error}",
            path.display()
        ))
    })?;
    temporary.persist(path).map_err(|error| {
        Error::Unexpected(format!(
            "replacing configuration at `{}` failed: {}",
            path.display(),
            error.error
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn persisting_through_a_symbolic_link_replaces_the_file_it_names() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("dotfiles").join("settings.json");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, "old").unwrap();
        let link = directory.path().join("settings.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        persist(&link, "new").unwrap();

        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }

    #[test]
    fn loads_and_updates_the_server_port_without_discarding_other_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(
            &path,
            "title = \"keep\"\n\n[server]\nport = 7000\n\n[remote]\n# Laptop\nhosts = ['notebook']\n",
        )
        .unwrap();
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        assert_eq!(
            configuration.server_port(),
            Some(ConfiguredServerPort::try_new(7000).unwrap())
        );
        configuration
            .save_server_port(ConfiguredServerPort::try_new(7681).unwrap())
            .unwrap();

        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "title = \"keep\"\n\n[server]\nport = 7681\n\n[remote]\n# Laptop\nhosts = ['notebook']\n"
        );
    }

    #[test]
    fn creates_the_canonical_minimal_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimux/config.toml");
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        configuration
            .save_server_port(ConfiguredServerPort::try_new(7681).unwrap())
            .unwrap();

        assert_eq!(fs::read_to_string(path).unwrap(), "[server]\nport = 7681\n");
    }

    #[test]
    fn names_the_machine_after_the_server_port_without_discarding_other_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimux/config.toml");
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();
        let desk = MachineName::try_new("desk".to_owned()).unwrap();

        configuration
            .save_server_port(ConfiguredServerPort::try_new(7681).unwrap())
            .unwrap();
        configuration.save_machine_name(&desk).unwrap();

        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[server]\nport = 7681\n\n[remote]\nname = \"desk\"\n"
        );
        assert_eq!(
            UserConfig::load_from(path).unwrap().machine_name().unwrap(),
            Some(desk)
        );
    }

    #[test]
    fn names_the_machine_inside_an_existing_remote_table() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[remote]\n# Laptop\nhosts = ['notebook']\n").unwrap();
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        configuration
            .save_machine_name(&MachineName::try_new("desk".to_owned()).unwrap())
            .unwrap();

        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "[remote]\n# Laptop\nhosts = ['notebook']\nname = \"desk\"\n"
        );
    }

    #[test]
    fn reads_whether_remote_hosts_name_other_machines() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let lists_hosts = |contents: &str| {
            fs::write(&path, contents).unwrap();
            UserConfig::load_from(path.clone())
                .unwrap()
                .lists_remote_hosts()
        };

        assert!(!lists_hosts(""));
        assert!(!lists_hosts("[remote]\nhosts = []\n"));
        assert!(lists_hosts("[remote]\nhosts = ['notebook']\n"));
        assert!(lists_hosts("[remote]\nhosts = 'notebook'\n"));
    }

    #[test]
    fn rejects_a_machine_name_that_is_no_ssh_alias() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[remote]\nname = \"my desk\"\n").unwrap();

        let error = UserConfig::load_from(path).unwrap().machine_name();

        assert!(matches!(error, Err(Error::InvalidInvocation(_))));
    }

    #[test]
    fn refuses_to_name_the_machine_inside_a_remote_value_that_is_no_table() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "remote = 3\n").unwrap();
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        let error = configuration
            .save_machine_name(&MachineName::try_new("desk".to_owned()).unwrap())
            .err()
            .unwrap();

        assert!(matches!(error, Error::InvalidInvocation(_)));
        assert_eq!(fs::read_to_string(path).unwrap(), "remote = 3\n");
    }

    #[test]
    fn rejects_an_invalid_configured_port() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[server]\nport = 0\n").unwrap();

        let error = UserConfig::load_from(path).err().unwrap();

        assert!(
            matches!(
                error,
                UserConfigLoadError::Setting(Error::InvalidInvocation(_))
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_file_that_is_not_toml_is_unreadable_rather_than_a_refused_setting() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[server\n").unwrap();

        let error = UserConfig::load_from(path).err().unwrap();

        assert!(
            matches!(error, UserConfigLoadError::Unreadable(_)),
            "{error:?}"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn reads_picker_keys_only_from_nested_tables() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let load = |contents: &str| {
            fs::write(&path, contents).unwrap();
            UserConfig::load_from(path.clone()).unwrap()
        };

        assert!(
            load("[gui]\nshader_catalog = 'shaders.toml'\n")
                .gui_settings_keys()
                .unwrap()
                .is_none()
        );
        let saved_keys = |configuration: &UserConfig| {
            let keys = configuration.gui_settings_keys().unwrap().unwrap();
            let save = keys.table.get("save").and_then(toml_edit::Item::as_str);
            (keys.key.to_string(), save.map(str::to_owned))
        };
        assert_eq!(
            saved_keys(&load("[gui.settings.keys]\nsave = 'ctrl+w'\n")),
            ("gui.settings.keys".to_owned(), Some("ctrl+w".to_owned()))
        );
        assert_eq!(
            saved_keys(&load("[ghostty.settings.keys]\nsave = 'ctrl+e'\n")),
            (
                "ghostty.settings.keys".to_owned(),
                Some("ctrl+e".to_owned())
            )
        );
        for (contents, key) in [
            ("[gui]\nsettings = { keys = 'q' }\n", "gui.settings.keys"),
            ("[ghostty]\nsettings = 'q'\n", "ghostty.settings"),
        ] {
            let error = load(contents).gui_settings_keys().err().unwrap();
            assert!(
                error.to_string().starts_with(&format!("`{key}` in")),
                "{error}"
            );
        }
    }
}
