//! Host path rules shared with a browser that applies Unix path semantics on every server host.

use std::{ffi::OsStr, path::Path};

/// Recognizes Unix, Windows drive, and UNC absolute paths on every host.
#[must_use]
pub fn is_absolute(path: impl AsRef<OsStr>) -> bool {
    match path.as_ref().as_encoded_bytes() {
        [b'/', ..] | [b'\\', b'\\', ..] => true,
        [drive, b':', b'/' | b'\\', ..] => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// Recognizes paths anchored by a separator or drive, including `C:relative`.
#[must_use]
pub fn is_anchored(path: impl AsRef<OsStr>) -> bool {
    match path.as_ref().as_encoded_bytes() {
        [b'/' | b'\\', ..] => true,
        [drive, b':', ..] => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// Returns the `/`-separated Unix, drive, or UNC root of an absolute path.
#[must_use]
pub fn root(path: &str) -> Option<&str> {
    match path.as_bytes() {
        [b'/', b'/', ..] => {
            let share_end = path
                .match_indices('/')
                .nth(3)
                .map_or(path.len(), |(index, _)| index + 1);
            Some(&path[..share_end])
        }
        [b'/', ..] => Some("/"),
        [drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => Some(&path[..3]),
        _ => None,
    }
}

/// Uses `/` separators and strips Windows verbatim prefixes for browser paths.
#[must_use]
pub fn to_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        windows_text(&text)
    } else {
        text.into_owned()
    }
}

fn windows_text(text: &str) -> String {
    let ordinary = text.strip_prefix(r"\\?\UNC\").map_or_else(
        || text.strip_prefix(r"\\?\").unwrap_or(text).to_owned(),
        |share| format!(r"\\{share}"),
    );
    ordinary.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths_follow_every_supported_host() {
        for path in [
            "/srv/app",
            "C:\\Users\\dev",
            "c:/Users/dev",
            "\\\\nas\\share",
            "//nas/share",
        ] {
            assert!(is_absolute(path), "{path}");
        }
        for path in ["srv/app", "C:relative", "\\root-relative", "1:/digit", ""] {
            assert!(!is_absolute(path), "{path}");
        }
    }

    #[test]
    fn anchored_paths_include_drive_relative_and_root_relative_forms() {
        for path in ["/srv", "\\srv", "C:uploads", "C:/uploads"] {
            assert!(is_anchored(path), "{path}");
        }
        for path in [".mimux/uploaded", "uploads\\incoming", "notes:today"] {
            assert!(!is_anchored(path), "{path}");
        }
    }

    #[test]
    fn windows_text_uses_ordinary_forward_slash_paths() {
        assert_eq!(windows_text(r"C:\Users\dev"), "C:/Users/dev");
        assert_eq!(windows_text(r"\\?\C:\Users\dev"), "C:/Users/dev");
        assert_eq!(
            windows_text(r"\\?\UNC\nas\share\notes"),
            "//nas/share/notes"
        );
        assert_eq!(windows_text(r"\\nas\share"), "//nas/share");
    }

    #[test]
    fn roots_keep_the_drive_or_share() {
        assert_eq!(root("/srv/app/notes.md"), Some("/"));
        assert_eq!(root("C:/Users/dev/notes.md"), Some("C:/"));
        assert_eq!(root("//nas/share/notes.md"), Some("//nas/share/"));
        assert_eq!(root("//nas/share"), Some("//nas/share"));
        assert_eq!(root("notes.md"), None);
    }
}
