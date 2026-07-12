//! Active-directory tracking for a plain-shell PTY. Pure core — classify a cwd
//! relative to `$HOME`, render a display label, dedupe, frame — plus the thin
//! Linux `/proc` read. The label rule is expressed as a `CwdView` enum and the
//! tracking toggle as `CwdTracking`, so neither is a bare string/bool at a call
//! site. Linux-only, which the project already is (ADR-0004).

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// The label shown when the working directory is exactly the user's home.
const HOME_LABEL: &str = "~";

/// Whether a bridge tracks and pushes its child's active directory. Plain
/// shells do; a multiplexer attach (whose session cwd we don't own) and the
/// echo PTY do not. An enum, not a bare `bool` argument, so the intent is
/// legible at the call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CwdTracking {
    Enabled,
    Disabled,
}

/// A working directory rendered relative to `$HOME` for display. The variants
/// name the three cases so the label rule reads as intent, not a chain of
/// string fallbacks.
enum CwdView<'a> {
    /// Exactly `$HOME`.
    Home,
    /// A named directory — labelled by its final path component.
    Named(&'a OsStr),
    /// A path with no final component (the filesystem root).
    Rootless(&'a Path),
}

impl<'a> CwdView<'a> {
    /// Classify `path` relative to `home` (absent when the server could not
    /// resolve a home dir — then nothing is ever `Home`, and no magic `/`).
    fn classify(path: &'a Path, home: Option<&Path>) -> Self {
        if home == Some(path) {
            Self::Home
        } else if let Some(name) = path.file_name() {
            Self::Named(name)
        } else {
            Self::Rootless(path)
        }
    }
}

/// A display-ready terminal tab label. The only constructor is `for_cwd`, so
/// the single lossy `OsStr`→`String` step (a display label is JSON/UTF-8-bound;
/// a non-UTF-8 dir name shows the Unicode replacement char) is declared here,
/// once, at the boundary — not scattered through callers, and the inner string
/// is private so a consumer cannot mutate it into an invalid label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabLabel(String);

impl TabLabel {
    pub(crate) fn for_cwd(path: &Path, home: Option<&Path>) -> Self {
        let text = match CwdView::classify(path, home) {
            CwdView::Home => HOME_LABEL.to_string(),
            CwdView::Named(name) => name.to_string_lossy().into_owned(),
            CwdView::Rootless(path) => path.to_string_lossy().into_owned(),
        };
        Self(text)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a freshly-read cwd differs from the last one we announced.
pub(crate) fn should_emit_cwd(previous: Option<&Path>, current: &Path) -> bool {
    previous != Some(current)
}

/// The server→client control frame carrying the active-directory label. Same
/// envelope as the `mode` frame; `serde_json` escapes a label with quotes or
/// backslashes.
pub(crate) fn cwd_frame(label: &TabLabel) -> String {
    transport::protocol::encode_term_server(&transport::protocol::TermServerMsg::Cwd {
        label: label.as_str().to_string(),
    })
}

/// The child's cwd via its Linux `/proc/<pid>/cwd` symlink. `None` if the
/// process is gone or the link cannot be read.
pub(crate) fn read_child_cwd(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_is_tilde_at_home() {
        let home = Path::new("/home/u");
        assert_eq!(TabLabel::for_cwd(home, Some(home)).as_str(), "~");
    }

    #[test]
    fn label_is_basename_below_home() {
        assert_eq!(
            TabLabel::for_cwd(Path::new("/home/u/projects/app"), Some(Path::new("/home/u"))).as_str(),
            "app"
        );
    }

    #[test]
    fn label_is_whole_path_at_root() {
        assert_eq!(
            TabLabel::for_cwd(Path::new("/"), Some(Path::new("/home/u"))).as_str(),
            "/"
        );
    }

    #[test]
    fn label_without_a_known_home_never_reads_tilde() {
        // No home resolved → the home dir path is still just a named dir.
        assert_eq!(TabLabel::for_cwd(Path::new("/home/u"), None).as_str(), "u");
    }

    #[test]
    fn should_emit_cwd_true_on_change_false_on_same() {
        assert!(should_emit_cwd(None, Path::new("/a")));
        assert!(should_emit_cwd(Some(Path::new("/a")), Path::new("/b")));
        assert!(!should_emit_cwd(Some(Path::new("/a")), Path::new("/a")));
    }

    #[test]
    fn cwd_frame_is_typed_json_with_escaped_label() {
        let label = TabLabel::for_cwd(Path::new("/home/u/app"), Some(Path::new("/home/u")));
        assert_eq!(cwd_frame(&label), r#"{"type":"cwd","label":"app"}"#);
    }
}
