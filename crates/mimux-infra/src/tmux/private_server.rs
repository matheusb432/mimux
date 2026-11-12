//! A tmux server on a socket of its own, which tests drive without reaching the user's server.
#![allow(clippy::unwrap_used, reason = "test setup")]

use super::Tmux;

/// A tmux server on its own socket without a configuration file, killed when dropped.
pub(crate) struct PrivateTmux(tempfile::TempDir);

impl PrivateTmux {
    /// Prepares a server, which its first session starts; `None` when tmux is not installed.
    pub(crate) fn new() -> Option<Self> {
        std::process::Command::new("tmux")
            .arg("-V")
            .output()
            .ok()
            .map(|_| Self(tempfile::tempdir().unwrap()))
    }

    fn socket(&self) -> String {
        self.0.path().join("socket").to_str().unwrap().to_owned()
    }

    /// Runs tmux with `args` on this server and returns what it printed, requiring success.
    pub(crate) fn command(&self, args: &[&str]) -> String {
        let output = std::process::Command::new("tmux")
            .args(["-S", &self.socket(), "-f", "/dev/null"])
            .args(args)
            .env_remove("TMUX")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The adapter driving this server, through an executable kept alive by the directory.
    pub(crate) fn client(&self) -> (tempfile::TempDir, Tmux) {
        let (fixture, executable) = crate::multiplexer::tests::fixture_executable(
            "tmux",
            &format!("exec tmux -S '{}' -f /dev/null \"$@\"\n", self.socket()),
        );
        (fixture, Tmux::at(executable))
    }
}

impl Drop for PrivateTmux {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux")
            .args(["-N", "-S", &self.socket(), "kill-server"])
            .output();
    }
}
