use std::{fs::File, io::Read as _};

use mimux_models::connections::{ConnectionCredential, HostCredentialFile};

use crate::{config::database_path, error::Error};

/// Reads the private host credential that the server keeps beside the selected database.
pub fn read() -> Result<ConnectionCredential, Error> {
    let path = database_path()?
        .parent()
        .ok_or_else(|| Error::Unavailable("the Mimux data directory is unavailable".to_owned()))?
        .join(HostCredentialFile::NAME);
    let file = File::open(&path).map_err(|error| {
        Error::Unavailable(format!(
            "opening the host credential at {} failed: {error}; start Mimux first",
            path.display()
        ))
    })?;
    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt as _;
        let metadata = file.metadata().map_err(|error| {
            Error::Unavailable(format!(
                "reading host credential permissions failed: {error}"
            ))
        })?;
        Some(metadata.permissions().mode())
    };
    #[cfg(not(unix))]
    let unix_mode = None;
    let mut contents = String::new();
    file.take(HostCredentialFile::READ_BYTES_MAX)
        .read_to_string(&mut contents)
        .map_err(|error| {
            Error::Unavailable(format!("reading the host credential failed: {error}"))
        })?;
    HostCredentialFile::decode(unix_mode, contents)
        .map_err(|error| Error::Unavailable(error.to_string()))
}
