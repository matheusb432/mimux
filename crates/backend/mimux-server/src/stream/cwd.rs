//! Tracks a plain shell's working directory and encodes client label updates.
//!
//! The `/proc/<pid>/cwd` read is Linux-specific; label transformation and deduplication remain
//! pure.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

const HOME_LABEL: &str = "~";

/// Controls cwd updates. Multiplexer attaches and echo terminals disable them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CwdTracking {
    Enabled,
    Disabled,
}

enum CwdView<'a> {
    Home,
    Named(&'a OsStr),
    Rootless(&'a Path),
}

impl<'a> CwdView<'a> {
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

/// Stores a client-visible cwd label.
/// Non-UTF-8 names use replacement characters because the label is encoded as JSON.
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

pub(crate) fn should_emit_cwd(previous: Option<&Path>, current: &Path) -> bool {
    previous != Some(current)
}

/// Encodes a typed cwd frame through the shared protocol serializer.
pub(crate) fn cwd_frame(label: &TabLabel) -> serde_json::Result<String> {
    mimux_wire::terminal::encode_terminal_server_message(
        &mimux_wire::terminal::TerminalServerMessage::Cwd {
            label: label.as_str().to_string(),
        },
    )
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
        assert!(matches!(
            cwd_frame(&label).as_deref(),
            Ok(r#"{"type":"cwd","label":"app"}"#)
        ));
    }
}
