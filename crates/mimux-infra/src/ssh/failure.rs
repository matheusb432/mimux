//! How an `ssh` command to a host failed, read from its exit status and the error text `ssh` or
//! the host's Mimux printed.

use mimux_models::RemoteHostFailureKind;

use super::{
    MIMUX_INVALID_INVOCATION_EXIT_CODE, MIMUX_UNAVAILABLE_EXIT_CODE,
    SHELL_COMMAND_NOT_FOUND_EXIT_CODE, SSH_FAILURE_EXIT_CODE,
};

/// What `ssh` itself says when it gives up, as OpenSSH words it, by the failure each names. The
/// first match wins, so a timed-out banner exchange reads as a connection that timed out.
const SSH_FAILURE_TEXTS: [(&str, RemoteHostFailureKind); 14] = [
    (
        "Connection timed out",
        RemoteHostFailureKind::ConnectTimedOut,
    ),
    (
        "Operation timed out",
        RemoteHostFailureKind::ConnectTimedOut,
    ),
    ("No route to host", RemoteHostFailureKind::NoRoute),
    ("Network is unreachable", RemoteHostFailureKind::NoRoute),
    (
        "Connection refused",
        RemoteHostFailureKind::ConnectionRefused,
    ),
    (
        "Permission denied",
        RemoteHostFailureKind::AuthenticationFailed,
    ),
    (
        "Host key verification failed",
        RemoteHostFailureKind::AuthenticationFailed,
    ),
    (
        "Could not resolve hostname",
        RemoteHostFailureKind::ResolveFailed,
    ),
    (
        "Name or service not known",
        RemoteHostFailureKind::ResolveFailed,
    ),
    (
        "Temporary failure in name resolution",
        RemoteHostFailureKind::ResolveFailed,
    ),
    ("not responding", RemoteHostFailureKind::ConnectionLost),
    ("Connection closed", RemoteHostFailureKind::ConnectionLost),
    ("Connection reset", RemoteHostFailureKind::ConnectionLost),
    ("Broken pipe", RemoteHostFailureKind::ConnectionLost),
];

/// The failure an `ssh` command that exited with `exit_code` and printed `stderr` reports: `ssh`'s
/// own, or that of the Mimux it ran on the host.
pub(super) fn failure_kind(exit_code: Option<i32>, stderr: &str) -> RemoteHostFailureKind {
    match exit_code {
        Some(SSH_FAILURE_EXIT_CODE) => SSH_FAILURE_TEXTS
            .iter()
            .find(|(text, _)| stderr.contains(text))
            .map_or(RemoteHostFailureKind::Other, |(_, kind)| *kind),
        Some(SHELL_COMMAND_NOT_FOUND_EXIT_CODE) => RemoteHostFailureKind::MimuxMissing,
        Some(MIMUX_UNAVAILABLE_EXIT_CODE) => RemoteHostFailureKind::MimuxServerStopped,
        Some(MIMUX_INVALID_INVOCATION_EXIT_CODE) => RemoteHostFailureKind::MimuxOutdated,
        _ => RemoteHostFailureKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_and_the_hosts_mimux_name_their_failures() {
        for (exit_code, stderr, expected) in [
            (
                Some(255),
                "ssh: connect to host notebook port 22: Connection timed out",
                RemoteHostFailureKind::ConnectTimedOut,
            ),
            (
                Some(255),
                "Connection timed out during banner exchange",
                RemoteHostFailureKind::ConnectTimedOut,
            ),
            (
                Some(255),
                "ssh: connect to host notebook port 22: No route to host",
                RemoteHostFailureKind::NoRoute,
            ),
            (
                Some(255),
                "ssh: connect to host notebook port 22: Network is unreachable",
                RemoteHostFailureKind::NoRoute,
            ),
            (
                Some(255),
                "ssh: connect to host notebook port 22: Connection refused",
                RemoteHostFailureKind::ConnectionRefused,
            ),
            (
                Some(255),
                "lab-user@notebook: Permission denied (publickey).",
                RemoteHostFailureKind::AuthenticationFailed,
            ),
            (
                Some(255),
                "Host key verification failed.",
                RemoteHostFailureKind::AuthenticationFailed,
            ),
            (
                Some(255),
                "ssh: Could not resolve hostname notebook: Name or service not known",
                RemoteHostFailureKind::ResolveFailed,
            ),
            (
                Some(255),
                "Connection closed by 10.0.0.2 port 22",
                RemoteHostFailureKind::ConnectionLost,
            ),
            (
                Some(255),
                "Timeout, server notebook not responding.",
                RemoteHostFailureKind::ConnectionLost,
            ),
            (
                Some(255),
                "client_loop: send disconnect: Broken pipe",
                RemoteHostFailureKind::ConnectionLost,
            ),
            (Some(255), "something new", RemoteHostFailureKind::Other),
            (
                Some(127),
                "zsh: command not found: mimux",
                RemoteHostFailureKind::MimuxMissing,
            ),
            (
                Some(5),
                "mimux: the server is not running",
                RemoteHostFailureKind::MimuxServerStopped,
            ),
            (
                Some(2),
                "error: unrecognized subcommand 'panes'",
                RemoteHostFailureKind::MimuxOutdated,
            ),
            (
                Some(1),
                "Connection timed out",
                RemoteHostFailureKind::Other,
            ),
            (None, "", RemoteHostFailureKind::Other),
        ] {
            assert_eq!(
                failure_kind(exit_code, stderr),
                expected,
                "{exit_code:?} {stderr}"
            );
        }
    }
}
