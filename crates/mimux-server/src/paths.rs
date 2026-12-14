//! Runtime data-root and adapter-backend resolution.

use std::path::{Path, PathBuf};

use mimux_models::server_log::ServerLogFile;

/// Identifies the selected application data root.
///
/// Its private field prevents callers from confusing an arbitrary path with
/// the root selected by [`resolve_data_root`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot(PathBuf);

impl DataRoot {
    /// Returns the selected data root as a path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// The directory of the Android app's build that the server offers phones.
    #[must_use]
    pub fn android_app_releases(&self) -> PathBuf {
        self.0.join("mimux").join("android-app")
    }
}

/// Selects the application data root by explicit precedence.
///
/// Hermetic mode wins, followed by a non-empty `XDG_DATA_HOME`, the debug
/// development root, and finally the platform root. If the platform root is
/// unavailable, the development root is the safe fallback.
///
/// # Examples
///
/// ```
/// use std::path::{Path, PathBuf};
///
/// use mimux_server::paths::resolve_data_root;
///
/// let root = resolve_data_root(
///     true,
///     Some("/ignored".to_owned()),
///     false,
///     Path::new("/repo"),
///     Some(PathBuf::from("/home/u/.local/share")),
/// );
/// assert_eq!(root.as_path(), Path::new("/repo/.run/dev-state/data"));
/// ```
pub fn resolve_data_root(
    hermetic: bool,
    xdg_data_home: Option<String>,
    debug_build: bool,
    cwd: &Path,
    platform_data_root: Option<PathBuf>,
) -> DataRoot {
    let development_data_root = cwd.join(".run").join("dev-state").join("data");
    let xdg_data_root = xdg_data_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);

    let path = if hermetic {
        development_data_root
    } else if let Some(data_root) = xdg_data_root {
        data_root
    } else if debug_build {
        development_data_root
    } else {
        platform_data_root.unwrap_or(development_data_root)
    };

    DataRoot(path)
}

/// Identifies the directory that receives the structured server log.
///
/// Its private field prevents callers from confusing an arbitrary path with
/// the directory selected by [`resolve_state_directory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogDirectory(PathBuf);

impl LogDirectory {
    /// Returns the selected log directory as a path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// Identifies the directory that holds the server's logs, resource monitor recordings, and what it
/// keeps of each configured host between runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDirectory(PathBuf);

impl StateDirectory {
    /// Returns the selected state directory as a path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// The directory that receives the structured server log.
    #[must_use]
    pub fn logs(&self) -> LogDirectory {
        LogDirectory(self.0.join(ServerLogFile::DIRECTORY_NAME))
    }

    /// The directory that holds one file per resource monitor recording.
    #[must_use]
    pub fn resource_monitors(&self) -> PathBuf {
        self.0.join("monitors")
    }

    /// The transcript index's cache database, which the server rebuilds from the transcripts.
    #[must_use]
    pub fn agent_transcripts(&self) -> PathBuf {
        self.0.join("agent-transcripts.sqlite")
    }

    /// The file of each configured host's address on its home network, as Tailscale last gave it.
    #[must_use]
    pub fn remote_host_home_addresses(&self) -> PathBuf {
        self.0.join("remote-host-home-addresses.json")
    }
}

/// Selects the server state directory by the same precedence as the data root.
///
/// Hermetic mode wins, followed by a non-empty `XDG_STATE_HOME`, the debug
/// development root, and finally the platform state root. If the platform root
/// is unavailable, the development root is the safe fallback.
///
/// # Examples
///
/// ```
/// use std::path::{Path, PathBuf};
///
/// use mimux_server::paths::resolve_state_directory;
///
/// let directory = resolve_state_directory(
///     false,
///     None,
///     false,
///     Path::new("/repo"),
///     Some(PathBuf::from("/home/u/.local/state")),
/// );
/// assert_eq!(
///     directory.logs().as_path(),
///     Path::new("/home/u/.local/state/mimux/logs")
/// );
/// ```
pub fn resolve_state_directory(
    hermetic: bool,
    xdg_state_home: Option<String>,
    debug_build: bool,
    cwd: &Path,
    platform_state_root: Option<PathBuf>,
) -> StateDirectory {
    let development_state_directory = cwd.join(".run").join("dev-state");
    let xdg_state_root = xdg_state_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);

    let path = if hermetic {
        development_state_directory
    } else if let Some(state_root) = xdg_state_root {
        state_root.join("mimux")
    } else if debug_build {
        development_state_directory
    } else {
        platform_state_root.map_or(development_state_directory, |root| root.join("mimux"))
    };

    StateDirectory(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CWD: &str = "/repo";

    fn resolve(
        hermetic: bool,
        xdg_data_home: Option<String>,
        debug: bool,
        real: Option<PathBuf>,
    ) -> DataRoot {
        resolve_data_root(hermetic, xdg_data_home, debug, Path::new(CWD), real)
    }

    fn development_data_root() -> PathBuf {
        PathBuf::from(CWD).join(".run/dev-state/data")
    }

    #[test]
    fn hermetic_wins_over_environment_and_platform_root() {
        let root = resolve(
            true,
            Some("/xdg/data".to_owned()),
            false,
            Some(PathBuf::from("/home/u/.local/share")),
        );

        assert_eq!(root.as_path(), development_data_root());
    }

    #[test]
    fn xdg_data_wins_over_build_defaults() {
        let root = resolve(
            false,
            Some("/xdg/data".to_owned()),
            true,
            Some(PathBuf::from("/home/u/.local/share")),
        );

        assert_eq!(root.as_path(), Path::new("/xdg/data"));
    }

    #[test]
    fn empty_xdg_data_is_unset() {
        let root = resolve(
            false,
            Some(String::new()),
            false,
            Some(PathBuf::from("/home/u/.local/share")),
        );

        assert_eq!(root.as_path(), Path::new("/home/u/.local/share"));
    }

    #[test]
    fn debug_build_uses_development_data_root() {
        let root = resolve(
            false,
            None,
            true,
            Some(PathBuf::from("/home/u/.local/share")),
        );

        assert_eq!(root.as_path(), development_data_root());
    }

    #[test]
    fn release_default_uses_platform_data_root() {
        let root = resolve(
            false,
            None,
            false,
            Some(PathBuf::from("/home/u/.local/share")),
        );

        assert_eq!(root.as_path(), Path::new("/home/u/.local/share"));
    }

    #[test]
    fn missing_platform_data_root_falls_back_to_development_data_root() {
        let root = resolve(false, None, false, None);

        assert_eq!(root.as_path(), development_data_root());
    }

    fn resolve_logs(
        hermetic: bool,
        xdg_state_home: Option<String>,
        debug: bool,
        platform: Option<PathBuf>,
    ) -> LogDirectory {
        resolve_state_directory(hermetic, xdg_state_home, debug, Path::new(CWD), platform).logs()
    }

    fn development_log_directory() -> PathBuf {
        PathBuf::from(CWD).join(".run/dev-state/logs")
    }

    fn platform_state_root() -> PathBuf {
        PathBuf::from("/home/u/.local/state")
    }

    #[test]
    fn hermetic_logs_live_beside_hermetic_data() {
        let directory = resolve_logs(
            true,
            Some("/xdg/state".to_owned()),
            false,
            Some(platform_state_root()),
        );

        assert_eq!(directory.as_path(), development_log_directory());
    }

    #[test]
    fn xdg_state_home_owns_the_log_directory() {
        let directory = resolve_logs(
            false,
            Some("/xdg/state".to_owned()),
            true,
            Some(platform_state_root()),
        );

        assert_eq!(directory.as_path(), Path::new("/xdg/state/mimux/logs"));
    }

    #[test]
    fn empty_xdg_state_home_is_unset() {
        let directory = resolve_logs(
            false,
            Some(String::new()),
            false,
            Some(platform_state_root()),
        );

        assert_eq!(
            directory.as_path(),
            Path::new("/home/u/.local/state/mimux/logs")
        );
    }

    #[test]
    fn debug_build_logs_under_the_development_root() {
        let directory = resolve_logs(false, None, true, Some(platform_state_root()));

        assert_eq!(directory.as_path(), development_log_directory());
    }

    #[test]
    fn release_default_logs_under_the_platform_state_root() {
        let directory = resolve_logs(false, None, false, Some(platform_state_root()));

        assert_eq!(
            directory.as_path(),
            Path::new("/home/u/.local/state/mimux/logs")
        );
    }

    #[test]
    fn resource_monitors_live_beside_the_logs() {
        let directory = resolve_state_directory(
            false,
            Some("/xdg/state".to_owned()),
            false,
            Path::new(CWD),
            None,
        );

        assert_eq!(
            directory.resource_monitors(),
            Path::new("/xdg/state/mimux/monitors")
        );
    }

    #[test]
    fn the_transcript_index_lives_beside_the_logs() {
        let directory = resolve_state_directory(
            false,
            Some("/xdg/state".to_owned()),
            false,
            Path::new(CWD),
            None,
        );

        assert_eq!(
            directory.agent_transcripts(),
            Path::new("/xdg/state/mimux/agent-transcripts.sqlite")
        );
    }

    #[test]
    fn missing_platform_state_root_falls_back_to_development_logs() {
        let directory = resolve_logs(false, None, false, None);

        assert_eq!(directory.as_path(), development_log_directory());
    }
}
