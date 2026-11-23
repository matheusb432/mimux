use std::{
    io,
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _},
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_models::connections::ConfiguredServerPort;
use tonic::transport::{Channel, Endpoint};

pub mod listener;

const SOCKET_FILE_NAME: &str = "mimux.sock";
/// The directory that holds each instance's socket directory, under the user's runtime directory.
const RUNTIME_DIRECTORY_NAME: &str = "mimux";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEndpoint {
    root: PathBuf,
    path: String,
    port: Option<ConfiguredServerPort>,
}

impl LocalEndpoint {
    /// The socket of the instance `port` names: `<port>/mimux.sock` in `MIMUX_RUNTIME_DIR`, else in
    /// `mimux` under the user's runtime directory.
    pub fn for_port(port: ConfiguredServerPort) -> io::Result<Self> {
        let runtime_directory = std::env::var_os(crate::RUNTIME_DIRECTORY_VARIABLE)
            .map_or_else(default_runtime_root, PathBuf::from);
        Self::from_runtime_directory(runtime_directory, port)
    }

    /// The socket of the instance `port` names in `runtime_directory`, which holds one directory
    /// per port.
    pub fn from_runtime_directory(
        runtime_directory: impl AsRef<Path>,
        port: ConfiguredServerPort,
    ) -> io::Result<Self> {
        let endpoint = Self::from_root(runtime_directory.as_ref().join(port.to_string()))?;
        Ok(Self {
            port: Some(port),
            ..endpoint
        })
    }

    /// Validates an absolute socket directory and the platform socket-path capacity.
    pub fn from_root(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = root.as_ref();
        if !root.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "MIMUX_RUNTIME_DIR must be absolute",
            ));
        }
        Self::new(root, root.join(SOCKET_FILE_NAME))
    }

    /// Selects a client socket, such as a forwarded one, whose parent directory must be
    /// private to the current user when connecting.
    pub fn from_socket_path(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|parent| path.is_absolute() && !parent.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "socket path must be absolute and name a file",
                )
            })?;
        Self::new(parent, path.to_path_buf())
    }

    fn new(root: &Path, path: PathBuf) -> io::Result<Self> {
        let path = path.into_os_string().into_string().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "socket path must be UTF-8")
        })?;
        // SAFETY: a zeroed sockaddr_un contains only integer fields and a byte array.
        let address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        if path.as_bytes().contains(&0) || path.len() >= address.sun_path.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket path contains NUL or exceeds the platform capacity",
            ));
        }
        Ok(Self {
            root: root.to_path_buf(),
            path,
            port: None,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        Path::new(&self.path)
    }

    /// Connects within `timeout`, cutting each request short after `request_timeout`.
    pub async fn connect(
        &self,
        timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Channel, crate::ConnectError> {
        self.connect_bounded(timeout, Some(request_timeout)).await
    }

    /// Connects within `timeout`, leaving each request to bound itself by its own deadline, for
    /// clients whose requests need deadlines of different lengths.
    pub async fn connect_with_request_deadlines(
        &self,
        timeout: Duration,
    ) -> Result<Channel, crate::ConnectError> {
        self.connect_bounded(timeout, None).await
    }

    async fn connect_bounded(
        &self,
        timeout: Duration,
        request_timeout: Option<Duration>,
    ) -> Result<Channel, crate::ConnectError> {
        match inspect_directory(self.directory()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(self.server_missing());
            }
            result => result?,
        }
        match std::fs::symlink_metadata(self.path()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(self.server_missing());
            }
            result => result?,
        };
        let endpoint =
            Endpoint::from_shared(format!("unix:{}", self.path))?.connect_timeout(timeout);
        let endpoint = match request_timeout {
            Some(request_timeout) => endpoint.timeout(request_timeout),
            None => endpoint,
        };
        Ok(endpoint.connect().await?)
    }

    fn directory(&self) -> &Path {
        &self.root
    }

    fn server_missing(&self) -> crate::ConnectError {
        let path = self.path().to_path_buf();
        match self.port {
            Some(port) => crate::ConnectError::NoServerOnPort { port, path },
            None => crate::ConnectError::NoServerAt { path },
        }
    }

    fn prepare_directory(&self) -> io::Result<()> {
        match std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.directory())
        {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        inspect_directory(self.directory())
    }
}

/// Where systemd-logind creates each user's runtime directory, `/run/user/<uid>`.
const LOGIND_RUNTIME_ROOT: &str = "/run/user";

fn default_runtime_root() -> PathBuf {
    directories::ProjectDirs::from("", "", RUNTIME_DIRECTORY_NAME)
        .and_then(|directories| directories.runtime_dir().map(Path::to_path_buf))
        .or_else(|| {
            logind_runtime_directory(Path::new(LOGIND_RUNTIME_ROOT))
                .map(|directory| directory.join(RUNTIME_DIRECTORY_NAME))
        })
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("{RUNTIME_DIRECTORY_NAME}-{}", effective_user_id()))
        })
}

/// The user's logind runtime directory, for a session without `XDG_RUNTIME_DIR`, such as one PAM
/// did not set up, so its clients reach the server the user's service manager started there.
fn logind_runtime_directory(logind_runtime_root: &Path) -> Option<PathBuf> {
    let directory = logind_runtime_root.join(effective_user_id().to_string());
    let metadata = std::fs::symlink_metadata(&directory).ok()?;
    (metadata.is_dir() && metadata.uid() == effective_user_id()).then_some(directory)
}

fn effective_user_id() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

fn inspect_directory(path: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_dir()
        || metadata.uid() != effective_user_id()
        || metadata.mode() & 0o777 != 0o700
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "runtime directory must be owned by the current user with mode 0700: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn logind_runtime_directory_is_used_only_when_it_is_the_users_own_directory() {
        let logind_runtime_root = tempfile::tempdir().unwrap();
        let user_directory = logind_runtime_root
            .path()
            .join(effective_user_id().to_string());
        assert_eq!(logind_runtime_directory(logind_runtime_root.path()), None);

        std::os::unix::fs::symlink(std::env::temp_dir(), &user_directory).unwrap();
        assert_eq!(logind_runtime_directory(logind_runtime_root.path()), None);

        std::fs::remove_file(&user_directory).unwrap();
        std::fs::create_dir(&user_directory).unwrap();
        assert_eq!(
            logind_runtime_directory(logind_runtime_root.path()),
            Some(user_directory)
        );
    }

    #[test]
    fn invalid_paths_do_not_create_directories() {
        assert!(LocalEndpoint::from_root("relative").is_err());
        let directory = tempfile::tempdir().unwrap();
        let long = directory.path().join("x".repeat(256));
        assert!(LocalEndpoint::from_root(&long).is_err());
        assert!(!long.exists());
        assert!(LocalEndpoint::from_root(directory.path().join("nul\0")).is_err());
        assert!(LocalEndpoint::from_socket_path("relative.sock").is_err());
        assert!(LocalEndpoint::from_socket_path("/").is_err());
        assert!(LocalEndpoint::from_socket_path(long.join(SOCKET_FILE_NAME)).is_err());
        let forwarded = directory.path().join("forward").join("remote.sock");
        assert_eq!(
            LocalEndpoint::from_socket_path(&forwarded).unwrap().path(),
            forwarded
        );
    }

    #[tokio::test]
    async fn a_port_selects_only_its_own_instance_and_names_itself_when_absent() {
        let directory = tempfile::tempdir().unwrap();
        let installed = ConfiguredServerPort::DEFAULT;
        let development = ConfiguredServerPort::try_new(7683).unwrap();
        let installed_endpoint =
            LocalEndpoint::from_runtime_directory(directory.path(), installed).unwrap();
        let _installed_listener =
            listener::LocalListener::bind(&installed_endpoint, Duration::from_millis(100))
                .await
                .unwrap();
        let development_endpoint =
            LocalEndpoint::from_runtime_directory(directory.path(), development).unwrap();

        let error = development_endpoint
            .connect(Duration::from_millis(100), Duration::from_millis(100))
            .await
            .unwrap_err();

        assert_eq!(
            installed_endpoint.path(),
            directory.path().join("7681").join(SOCKET_FILE_NAME)
        );
        assert_eq!(
            error.to_string(),
            format!(
                "no mimux server on port 7683: {} does not exist",
                directory
                    .path()
                    .join("7683")
                    .join(SOCKET_FILE_NAME)
                    .display()
            )
        );
    }

    #[tokio::test]
    async fn configured_socket_requires_a_private_parent_before_connecting() {
        let directory = tempfile::tempdir().unwrap();
        let shared = directory.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
        let endpoint = LocalEndpoint::from_socket_path(shared.join("remote.sock")).unwrap();

        let error = endpoint
            .connect(Duration::from_millis(100), Duration::from_millis(100))
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            crate::ConnectError::LocalEndpoint(error)
                if error.kind() == std::io::ErrorKind::PermissionDenied
        ));
    }

    #[tokio::test]
    async fn listener_rejects_unsafe_or_symlinked_parent() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("runtime");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let endpoint = LocalEndpoint::from_root(&root).unwrap();
        assert!(
            listener::LocalListener::bind(&endpoint, Duration::from_millis(100))
                .await
                .is_err()
        );
        std::fs::remove_dir(&root).unwrap();
        std::os::unix::fs::symlink(directory.path(), &root).unwrap();
        assert!(
            listener::LocalListener::bind(&endpoint, Duration::from_millis(100))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn listener_rejects_non_socket_and_symlink() {
        let directory = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let endpoint = LocalEndpoint::from_root(directory.path()).unwrap();
        std::fs::write(endpoint.path(), "keep").unwrap();
        assert!(
            listener::LocalListener::bind(&endpoint, Duration::from_millis(100))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(endpoint.path()).unwrap(), "keep");
        std::fs::remove_file(endpoint.path()).unwrap();
        let target = directory.path().join("target");
        std::fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, endpoint.path()).unwrap();
        assert!(
            listener::LocalListener::bind(&endpoint, Duration::from_millis(100))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(target).unwrap(), "keep");
    }
}
