use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use mimux_client::local_server;
use mimux_models::connections::ConfiguredServerPort;
use toml_edit::{DocumentMut, Item, value};

use crate::error::Error;

pub struct UserConfig {
    path: PathBuf,
    document: DocumentMut,
    server_port: Option<ConfiguredServerPort>,
}

impl UserConfig {
    pub fn load() -> Result<Self, Error> {
        Self::load_from(local_server::configuration_path()?)
    }

    pub const fn server_port(&self) -> Option<ConfiguredServerPort> {
        self.server_port
    }

    /// Reads `ghostty.settings.keys` on demand so a malformed picker keymap cannot block other
    /// commands.
    #[cfg(target_os = "linux")]
    pub(crate) fn ghostty_settings_keys(&self) -> Result<Option<&dyn toml_edit::TableLike>, Error> {
        const KEYS_PATH: [&str; 3] = ["ghostty", "settings", "keys"];
        let mut item = self.document.as_item();
        for (depth, name) in KEYS_PATH.into_iter().enumerate() {
            let Some(child) = item.get(name) else {
                return Ok(None);
            };
            if child.as_table_like().is_none() {
                return Err(Error::InvalidInvocation(format!(
                    "`{}` in `{}` must be a table",
                    KEYS_PATH[..=depth].join("."),
                    self.path.display()
                )));
            }
            item = child;
        }
        Ok(item.as_table_like())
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

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn resolved_path() -> Result<PathBuf, Error> {
        Ok(local_server::configuration_path()?)
    }

    fn load_from(path: PathBuf) -> Result<Self, Error> {
        let document = local_server::read_configuration(&path)?;
        let server_port = local_server::configured_port(&document, &path)?;
        Ok(Self {
            path,
            document,
            server_port,
        })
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
    fn rejects_an_invalid_configured_port() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[server]\nport = 0\n").unwrap();

        let error = UserConfig::load_from(path).err().unwrap();

        assert!(matches!(error, Error::InvalidInvocation(_)));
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
            load("[ghostty]\nshader_catalog = 'shaders.toml'\n")
                .ghostty_settings_keys()
                .unwrap()
                .is_none()
        );
        let configuration = load("[ghostty.settings.keys]\nsave = 'ctrl+w'\n");
        let keys = configuration.ghostty_settings_keys().unwrap().unwrap();
        assert_eq!(
            keys.get("save").and_then(toml_edit::Item::as_str),
            Some("ctrl+w")
        );
        let configuration = load("[ghostty]\nsettings = { keys = 'q' }\n");
        let error = configuration.ghostty_settings_keys().err().unwrap();
        assert!(
            error.to_string().starts_with("`ghostty.settings.keys` in"),
            "{error}"
        );
    }
}
