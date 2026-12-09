//! Where the demo keeps each thing inside its folder.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// The paths of one demo's folder.
#[derive(Clone, Debug)]
pub(super) struct DemoLayout {
    root: PathBuf,
}

impl DemoLayout {
    pub(super) const fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The folder itself, the server's working directory.
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// The home folder the server and its shells see, which holds the sample projects.
    pub(super) fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The folder of each sample project.
    pub(super) fn projects(&self) -> PathBuf {
        self.home().join("projects")
    }

    pub(super) fn config_home(&self) -> PathBuf {
        self.root.join("config")
    }

    /// The configuration the server reads through `MIMUX_CONFIG`.
    pub(super) fn config_file(&self) -> PathBuf {
        self.config_home().join("mimux").join("config.toml")
    }

    pub(super) fn data_home(&self) -> PathBuf {
        self.root.join("data")
    }

    pub(super) fn state_home(&self) -> PathBuf {
        self.root.join("state")
    }

    pub(super) fn cache_home(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// The runtime folder, which holds the server's local socket.
    pub(super) fn runtime(&self) -> PathBuf {
        self.root.join("runtime")
    }

    /// The temporary folder of the server and its shells.
    pub(super) fn temporary(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// Stand-ins for tools that would read this machine's state, first on the server's `PATH`.
    pub(super) fn tool_stand_ins(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// A bus address where nothing listens, so the server reaches none of this machine's buses.
    pub(super) fn absent_bus(&self) -> PathBuf {
        self.runtime().join("no-bus")
    }

    /// The server's standard output and error.
    pub(super) fn server_log(&self) -> PathBuf {
        self.root.join("server.log")
    }

    /// The application data root of the server, a hermetic server's under its working directory.
    pub(super) fn application_data_root(&self) -> crate::paths::DataRoot {
        crate::paths::resolve_data_root(true, None, false, &self.root, None)
    }

    fn directories(&self) -> [PathBuf; 9] {
        [
            self.home(),
            self.projects(),
            self.config_home(),
            self.data_home(),
            self.state_home(),
            self.cache_home(),
            self.runtime(),
            self.temporary(),
            self.tool_stand_ins(),
        ]
    }
}

/// A demo's folder under the system's temporary directory, deleted with [`Self::remove`] or
/// when dropped.
pub(super) struct DemoDirectory {
    folder: tempfile::TempDir,
    layout: DemoLayout,
}

impl DemoDirectory {
    /// Creates a new folder with the demo's empty directories.
    pub(super) fn create() -> anyhow::Result<Self> {
        let folder = tempfile::Builder::new()
            .prefix("mimux-demo-")
            .tempdir()
            .context("creating the demo's folder")?;
        let layout = DemoLayout::new(folder.path().to_path_buf());
        for directory in layout.directories() {
            std::fs::create_dir_all(&directory)
                .with_context(|| format!("creating {}", directory.display()))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            std::fs::set_permissions(layout.runtime(), std::fs::Permissions::from_mode(0o700))
                .context("keeping the demo's runtime folder private")?;
        }
        Ok(Self { folder, layout })
    }

    pub(super) const fn layout(&self) -> &DemoLayout {
        &self.layout
    }

    /// Deletes the folder and everything the demo left in it.
    pub(super) fn remove(self) -> anyhow::Result<()> {
        let path = self.layout.root;
        self.folder
            .close()
            .with_context(|| format!("deleting the demo's folder {}", path.display()))
    }
}
