//! Runtime data-root and adapter-backend resolution.

use std::path::{Path, PathBuf};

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

/// Resolves one adapter's backend binary. `None` means the null adapter.
/// `--hermetic` always disables; an explicit flag always enables; otherwise
/// the silent default is null in debug builds and `default_bin` in release.
pub fn resolve_backend(
    explicit: Option<String>,
    hermetic: bool,
    debug_build: bool,
    default_bin: &str,
) -> Option<String> {
    if hermetic {
        return None;
    }
    match explicit {
        Some(bin) => Some(bin),
        None if debug_build => None,
        None => Some(default_bin.to_owned()),
    }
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

    #[test]
    fn backend_hermetic_always_null() {
        assert_eq!(resolve_backend(Some("a".into()), true, false, "loom"), None);
    }

    #[test]
    fn backend_explicit_wins_even_in_debug() {
        assert_eq!(
            resolve_backend(Some("/stub".into()), false, true, "loom"),
            Some("/stub".into())
        );
    }

    #[test]
    fn backend_silent_debug_is_null_release_is_default() {
        assert_eq!(resolve_backend(None, false, true, "loom"), None);
        assert_eq!(
            resolve_backend(None, false, false, "loom"),
            Some("loom".into())
        );
    }
}
