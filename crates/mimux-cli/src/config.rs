use std::{
    ffi::OsString,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use toml_edit::{DocumentMut, Item, value};

use crate::error::Error;

pub struct UserConfig {
    path: PathBuf,
    document: DocumentMut,
    server_port: Option<u16>,
}

impl UserConfig {
    pub fn load() -> Result<Self, Error> {
        let path = config_path(std::env::var_os("MIMUX_CONFIG"))?;
        Self::load_from(path)
    }

    pub const fn server_port(&self) -> Option<u16> {
        self.server_port
    }

    pub fn save_server_port(&mut self, port: u16) -> Result<(), Error> {
        if self.document.get("server").is_none() {
            self.document["server"] = Item::Table(toml_edit::Table::new());
        }
        self.document["server"]["port"] = value(i64::from(port));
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
        Ok(Self {
            path,
            document,
            server_port,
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

fn read_server_port(document: &DocumentMut, path: &Path) -> Result<Option<u16>, Error> {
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
    if port == 0 {
        return Err(invalid_port(path));
    }
    Ok(Some(port))
}

fn invalid_port(path: &Path) -> Error {
    Error::InvalidInvocation(format!(
        "`server.port` in `{}` must be an integer from 1 through 65535",
        path.display()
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
        fs::write(&path, "title = \"keep\"\n\n[server]\nport = 7000\n").unwrap();
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        assert_eq!(configuration.server_port(), Some(7000));
        configuration.save_server_port(7681).unwrap();

        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "title = \"keep\"\n\n[server]\nport = 7681\n"
        );
    }

    #[test]
    fn creates_the_canonical_minimal_document() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimux/config.toml");
        let mut configuration = UserConfig::load_from(path.clone()).unwrap();

        configuration.save_server_port(7681).unwrap();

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
}
