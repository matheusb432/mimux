//! Ghostty path values: an optional `?` marker, quotes, and resolution against the setting file.

use std::path::{Component, Path, PathBuf};

/// The directory relative paths resolve against and the home directory `~/` expands to.
pub(super) struct PathBase<'a> {
    pub(super) directory: &'a Path,
    pub(super) home: Option<&'a Path>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct PathValue<'a> {
    pub(super) text: &'a str,
    /// A `?` prefix silences a missing file.
    pub(super) optional: bool,
}

/// Returns `None` for `?` or `""`, which Ghostty ignores without resetting the list.
pub(super) fn decode(value: &str) -> Option<PathValue<'_>> {
    let (optional, text) = match value.strip_prefix('?') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let text = super::lines::unquote(text);
    (!text.is_empty()).then_some(PathValue { text, optional })
}

/// Absolute paths stay as written; `~/` expands to the home directory; other paths resolve
/// lexically against the base directory.
pub(super) fn resolve(text: &str, base: &PathBase<'_>) -> Result<PathBuf, String> {
    let path = Path::new(text);
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    if let Some(rest) = text.strip_prefix("~/") {
        let home = base
            .home
            .ok_or_else(|| format!("`{text}` needs a home directory"))?;
        return Ok(home.join(rest));
    }
    Ok(normalize(&base.directory.join(path)))
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component);
            }
        }
    }
    normalized
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn values_mark_optional_files_and_ignore_empty_paths() {
        for (value, expected) in [
            (
                "config.1",
                Some(PathValue {
                    text: "config.1",
                    optional: false,
                }),
            ),
            (
                "?config.2",
                Some(PathValue {
                    text: "config.2",
                    optional: true,
                }),
            ),
            (
                "?\"config.4\"",
                Some(PathValue {
                    text: "config.4",
                    optional: true,
                }),
            ),
            (
                "\"?literal\"",
                Some(PathValue {
                    text: "?literal",
                    optional: false,
                }),
            ),
            ("?", None),
            ("\"\"", None),
            ("?\"\"", None),
        ] {
            assert_eq!(decode(value), expected, "{value}");
        }
    }

    #[test]
    fn paths_resolve_against_the_setting_file_or_home() {
        let base = PathBase {
            directory: Path::new("/config/ghostty"),
            home: Some(Path::new("/home/user")),
        };
        for (text, expected) in [
            ("/shaders/glow.glsl", "/shaders/glow.glsl"),
            ("shaders/glow.glsl", "/config/ghostty/shaders/glow.glsl"),
            ("./a/../b/./c", "/config/ghostty/b/c"),
            ("../../../../x", "/x"),
            ("~/glow.glsl", "/home/user/glow.glsl"),
            ("~user/glow.glsl", "/config/ghostty/~user/glow.glsl"),
        ] {
            assert_eq!(resolve(text, &base), Ok(PathBuf::from(expected)), "{text}");
        }
        let homeless = PathBase {
            directory: Path::new("/config"),
            home: None,
        };
        assert!(resolve("~/glow.glsl", &homeless).is_err());
    }
}
