//! Detects an absent tmux server without reading tmux diagnostics.
//!
//! Tmux exits with status 1 for every client failure, whether no server is running, the socket
//! belongs to someone else, or the server speaks another protocol version. Tmux itself decides
//! "no server running" from the socket connection alone, so the adapter asks the same question.

#[cfg(all(test, unix))]
use std::path::Path;

/// Locates the server socket that the adapter's tmux commands address.
#[derive(Clone, Copy, Debug)]
pub(super) enum TmuxServerSocket {
    /// The socket tmux selects when no `-L`, `-S`, or `TMUX` variable chooses another.
    Default,
    #[cfg(all(test, unix))]
    At(&'static Path),
}

impl TmuxServerSocket {
    /// Reports whether no tmux server accepts connections on this socket.
    ///
    /// A missing socket or a refused connection means no server, matching tmux's own client. The
    /// connection attempt never blocks, so a busy or unreachable server counts as present.
    #[cfg(unix)]
    pub(super) fn is_unanswered(self) -> bool {
        use std::io::ErrorKind;

        let path = match self {
            Self::Default => default_path(),
            #[cfg(test)]
            Self::At(path) => path.to_owned(),
        };
        let connection = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
            .and_then(|socket| {
                socket.set_nonblocking(true)?;
                socket.connect(&socket2::SockAddr::unix(&path)?)
            });
        connection.is_err_and(|error| {
            matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            )
        })
    }

    /// Tmux has no native server on this platform, so a failure is never explained away.
    #[cfg(not(unix))]
    pub(super) const fn is_unanswered(self) -> bool {
        match self {
            Self::Default => false,
        }
    }
}

/// Mirrors tmux's socket lookup: the first resolvable entry of `$TMUX_TMPDIR:/tmp/`, then the
/// per-user directory and the `default` label.
#[cfg(unix)]
pub(super) fn default_path() -> std::path::PathBuf {
    let directory = std::env::var_os("TMUX_TMPDIR")
        .filter(|directory| !directory.is_empty())
        .and_then(|directory| std::fs::canonicalize(directory).ok())
        .unwrap_or_else(|| "/tmp".into());
    // `getuid` has no preconditions and cannot fail.
    let user_id = unsafe { libc::getuid() };
    directory.join(format!("tmux-{user_id}")).join("default")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::TmuxServerSocket;

    fn socket_at(path: &std::path::Path) -> TmuxServerSocket {
        TmuxServerSocket::At(path.to_owned().leak())
    }

    #[test]
    fn missing_or_stale_sockets_have_no_server() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("default");
        assert!(socket_at(&path).is_unanswered());

        // Tmux leaves its socket behind when the server exits.
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        assert!(socket_at(&path).is_unanswered());
    }

    #[test]
    fn a_listening_socket_has_a_server() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("default");
        let _listener = UnixListener::bind(&path).unwrap();

        assert!(!socket_at(&path).is_unanswered());
    }

    #[test]
    fn an_unreachable_socket_is_not_explained_as_absent() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("regular-file").join("default");
        std::fs::write(directory.path().join("regular-file"), "").unwrap();

        assert!(!socket_at(&path).is_unanswered());
    }
}
