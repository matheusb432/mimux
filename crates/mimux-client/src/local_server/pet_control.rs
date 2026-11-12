//! Reads and changes the running desktop pet through its local control socket.

use std::{
    fs::File,
    io::{self, Read},
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
};

use mimux_wire::pet::{DeskRequest, DeskSettings};

pub const SOCKET_FILE_NAME: &str = "desk.sock";
pub const SETTINGS_FILE_NAME: &str = "desk-settings.json";
const SETTINGS_BYTES_MAX: u64 = 16 * 1024;

#[must_use]
pub fn runtime_directory() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("clawd-stage"))
}

fn settings_path(directory: &Path) -> PathBuf {
    directory.join(SETTINGS_FILE_NAME)
}

/// Why a request did not reach the pet.
#[derive(Debug, thiserror::Error)]
pub enum SendRequestError {
    #[error("Clawd is not running")]
    NotRunning,
    #[error("could not reach Clawd")]
    Unreachable(#[source] io::Error),
}

/// Sends `request` to the running pet, without waiting on a pet too busy to take it.
pub fn send_request(
    runtime_directory: &Path,
    request: DeskRequest,
) -> Result<(), SendRequestError> {
    let bytes = serde_json::to_vec(&request)
        .map_err(|error| SendRequestError::Unreachable(error.into()))?;
    let socket = UnixDatagram::unbound().map_err(SendRequestError::Unreachable)?;
    socket
        .set_nonblocking(true)
        .map_err(SendRequestError::Unreachable)?;
    match socket.send_to(&bytes, runtime_directory.join(SOCKET_FILE_NAME)) {
        Ok(_) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Err(SendRequestError::NotRunning)
        }
        Err(error) => Err(SendRequestError::Unreachable(error)),
    }
}

/// The running pet's published settings, or `None` while no pet publishes any.
pub fn read_settings(runtime_directory: &Path) -> io::Result<Option<DeskSettings>> {
    let path = settings_path(runtime_directory);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(SETTINGS_BYTES_MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > SETTINGS_BYTES_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the pet's published settings exceed the size limit",
        ));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
