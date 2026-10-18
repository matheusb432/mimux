use std::{
    ffi::OsString,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use mimux_models::connections::ConfiguredServerPort;
use toml_edit::{DocumentMut, Item, value};

use crate::error::Error;

pub struct UserConfig {
    path: PathBuf,
    document: DocumentMut,
    server_port: Option<ConfiguredServerPort>,
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    ghostty_binary: Option<PathBuf>,
}

impl UserConfig {
    pub fn load() -> Result<Self, Error> {
        let path = config_path(std::env::var_os("MIMUX_CONFIG"))?;
        Self::load_from(path)
    }

    pub const fn server_port(&self) -> Option<ConfiguredServerPort> {
        self.server_port
    }

    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    pub(crate) fn ghostty_binary(&self) -> Option<&Path> {
        self.ghostty_binary.as_deref()
    }

    /// Reads `ghostty.settings.keys` on demand so a malformed picker keymap cannot block other
    /// desktop commands.
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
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

    /// Reads `ghostty.shader_catalog` on demand so a malformed path only affects the picker.
    /// A relative path resolves beside the configuration file.
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    pub(crate) fn ghostty_shader_catalog(&self) -> Result<Option<PathBuf>, Error> {
        let Some(catalog) = self
            .document
            .get("ghostty")
            .and_then(|ghostty| ghostty.get("shader_catalog"))
        else {
            return Ok(None);
        };
        let catalog = catalog
            .as_str()
            .filter(|catalog| !catalog.is_empty())
            .ok_or_else(|| {
                Error::InvalidInvocation(format!(
                    "`ghostty.shader_catalog` in `{}` must be a non-empty path string",
                    self.path.display()
                ))
            })?;
        Ok(Some(
            self.path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(catalog),
        ))
    }

    /// Reads `remote.hosts`, the SSH aliases of other hosts, on demand so a malformed list only
    /// affects the commands that reach them.
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    pub(crate) fn remote_hosts(&self) -> Result<Vec<mimux_models::RemoteHost>, Error> {
        mimux_infra::remote_hosts::read(&self.path)
            .map_err(|error| Error::InvalidInvocation(format!("{:#}", anyhow::Error::new(error))))
    }

    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    pub(crate) fn save_ghostty_binary(&mut self, binary: PathBuf) -> Result<(), Error> {
        let text = binary.to_str().ok_or_else(|| {
            Error::InvalidInvocation("ghostty.binary must be a UTF-8 path".to_owned())
        })?;
        let mut current = Self::load_from(self.path.clone())?;
        if current.document.get("ghostty").is_none() {
            current.document["ghostty"] = Item::Table(toml_edit::Table::new());
        }
        current.document["ghostty"]["binary"] = value(text);
        persist(&current.path, &current.document.to_string())?;
        current.ghostty_binary = Some(binary);
        *self = current;
        Ok(())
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
        config_path(std::env::var_os("MIMUX_CONFIG"))
    }

    fn load_from(path: PathBuf) -> Result<Self, Error> {
        let document = match fs::read_to_string(&path) {
            Ok(contents) => contents.parse::<DocumentMut>().map_err(|error| {
                Error::InvalidInvocation(format!(
                    "configuration at `{}` is not valid TOML: {error}",
                    path.display()
                ))
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => DocumentMut::new(),
            Err(error) => {
                return Err(Error::Unexpected(format!(
                    "reading configuration at `{}` failed: {error}",
                    path.display()
                )));
            }
        };
        let server_port = read_server_port(&document, &path)?;
        #[cfg(all(feature = "ghostty", target_os = "linux"))]
        let ghostty_binary = read_ghostty_binary(&document, &path)?;
        Ok(Self {
            path,
            document,
            server_port,
            #[cfg(all(feature = "ghostty", target_os = "linux"))]
            ghostty_binary,
        })
    }
}

pub fn database_path() -> Result<PathBuf, Error> {
    if let Some(path) = std::env::var_os("MIMUX_DATABASE_PATH").filter(|path| !path.is_empty()) {
        return Ok(path.into());
    }
    // ProjectDirs nests `data` on Windows; the server uses `<local data>/mimux`.
    BaseDirs::new()
        .map(|directories| directories.data_local_dir().join("mimux").join("mimux.db"))
        .ok_or_else(|| {
            Error::Unavailable(
                "the platform user data directory is unavailable; set MIMUX_DATABASE_PATH"
                    .to_owned(),
            )
        })
}

fn config_path(override_path: Option<OsString>) -> Result<PathBuf, Error> {
    if let Some(path) = override_path {
        if path.is_empty() {
            return Err(Error::InvalidInvocation(
                "MIMUX_CONFIG must name a configuration file".to_owned(),
            ));
        }
        return Ok(PathBuf::from(path));
    }
    BaseDirs::new()
        .map(|directories| directories.config_dir().join("mimux").join("config.toml"))
        .ok_or_else(|| {
            Error::Unavailable(
                "the platform user configuration directory is unavailable; set MIMUX_CONFIG"
                    .to_owned(),
            )
        })
}

fn read_server_port(
    document: &DocumentMut,
    path: &Path,
) -> Result<Option<ConfiguredServerPort>, Error> {
    let Some(server) = document.get("server") else {
        return Ok(None);
    };
    let Some(server) = server.as_table_like() else {
        return Err(invalid_port(path));
    };
    let Some(port) = server.get("port") else {
        return Ok(None);
    };
    let Some(port) = port.as_integer().and_then(|port| u16::try_from(port).ok()) else {
        return Err(invalid_port(path));
    };
    ConfiguredServerPort::try_new(port)
        .map(Some)
        .map_err(|_| invalid_port(path))
}

fn invalid_port(path: &Path) -> Error {
    Error::InvalidInvocation(format!(
        "`server.port` in `{}` must be an integer from 1 through 65535",
        path.display()
    ))
}

#[cfg(all(feature = "ghostty", target_os = "linux"))]
fn read_ghostty_binary(document: &DocumentMut, path: &Path) -> Result<Option<PathBuf>, Error> {
    let invalid = || {
        Error::InvalidInvocation(format!(
            "`ghostty.binary` in `{}` must be a non-empty path string",
            path.display()
        ))
    };
    let Some(ghostty) = document.get("ghostty") else {
        return Ok(None);
    };
    let ghostty = ghostty.as_table_like().ok_or_else(invalid)?;
    let Some(binary) = ghostty.get("binary") else {
        return Ok(None);
    };
    let binary = binary
        .as_str()
        .filter(|binary| !binary.is_empty())
        .ok_or_else(invalid)?;
    Ok(Some(
        path.parent().unwrap_or_else(|| Path::new(".")).join(binary),
    ))
}

fn persist(path: &Path, contents: &str) -> Result<(), Error> {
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

    #[test]
    fn loads_and_updates_the_server_port_without_discarding_other_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(
            &path,
            "title = \"keep\"\n\n[server]\nport = 7000\n\n[ghostty]\n# Dedicated renderer\nbinary = 'renderer/bin/ghostty'\n",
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
            "title = \"keep\"\n\n[server]\nport = 7681\n\n[ghostty]\n# Dedicated renderer\nbinary = 'renderer/bin/ghostty'\n"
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
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    fn saves_the_renderer_path_while_preserving_server_settings_and_comments() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, "# personal settings\nghostty = { binary = 'old', extra = 'keep' }\n[server]\nport = 9123\n").unwrap();
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();
        fs::write(&path, "# edited during setup\nghostty = { binary = 'old', extra = 'keep' }\n[server]\nport = 9234\n").unwrap();
        let binary = root.path().join("renderer/bin/ghostty");
        configuration.save_ghostty_binary(binary.clone()).unwrap();
        let loaded = UserConfig::load_from(path.clone()).unwrap();
        assert_eq!(loaded.ghostty_binary(), Some(binary.as_path()));
        assert_eq!(loaded.server_port().unwrap().get(), 9234);
        let contents = fs::read_to_string(path).unwrap();
        assert!(contents.starts_with("# edited during setup\n"));
        assert!(contents.contains("extra = 'keep'"));
    }

    #[test]
    #[cfg(all(feature = "ghostty", target_os = "linux"))]
    fn reads_picker_keys_only_from_nested_tables() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let load = |contents: &str| {
            fs::write(&path, contents).unwrap();
            UserConfig::load_from(path.clone()).unwrap()
        };

        assert!(
            load("[ghostty]\nbinary = 'renderer'\n")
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
