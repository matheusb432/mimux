//! The macOS Application Firewall, which asks whether each new server executable may receive
//! connections, again after every rebuild, since a rebuilt executable has another signature.

use std::path::Path;

use mimux_models::connections::ConfiguredServerPort;

use crate::doctor::report::{Check, CheckId};

const SOCKET_FILTER: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";

#[cfg(target_os = "macos")]
pub(super) fn check(port: ConfiguredServerPort, server: Option<&Path>) -> Check {
    const SOCKET_FILTER_DURATION_MAX: std::time::Duration = std::time::Duration::from_secs(5);
    let runner = crate::process::CommandRunner::new(SOCKET_FILTER_DURATION_MAX);
    let read = |arguments: Vec<String>| -> Result<String, String> {
        let output = runner
            .run(SOCKET_FILTER, &arguments, &[])
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(output.diagnostic())
        }
    };
    macos_check(
        port,
        server,
        read(vec!["--getglobalstate".to_owned()]),
        read(vec!["--getblockall".to_owned()])
            .as_deref()
            .is_ok_and(blocks_all),
        server.map(|server| {
            read(vec![
                "--getappblocked".to_owned(),
                server.to_string_lossy().into_owned(),
            ])
        }),
    )
}

#[derive(Debug, Eq, PartialEq)]
enum ProgramRule {
    Permitted,
    Blocked,
    /// The firewall holds no rule for the program, so it asks about it on its first connection.
    Absent,
    Unrecognized,
}

/// What `--getappblocked` printed, matched by the words its releases have used.
fn program_rule(output: &str) -> ProgramRule {
    let output = output.to_lowercase();
    if output.contains("not part of the firewall") || output.contains("not found") {
        ProgramRule::Absent
    } else if output.contains("permitted")
        || output.contains("allowed")
        || output.contains("not blocked")
    {
        ProgramRule::Permitted
    } else if output.contains("blocked") {
        ProgramRule::Blocked
    } else {
        ProgramRule::Unrecognized
    }
}

/// Whether `--getglobalstate` reports the firewall on; none for output it does not recognize.
fn firewall_on(output: &str) -> Option<bool> {
    let output = output.to_lowercase();
    if output.contains("state = 0") || output.contains("disabled") {
        Some(false)
    } else if output.contains("state = 1")
        || output.contains("state = 2")
        || output.contains("enabled")
    {
        Some(true)
    } else {
        None
    }
}

fn blocks_all(output: &str) -> bool {
    let output = output.to_lowercase();
    output.contains("enabled") && !output.contains("disabled")
}

/// `word` as one single-quoted word of a POSIX shell, which ends the word at any single quote.
fn posix_quoted(word: impl std::fmt::Display) -> String {
    format!("'{}'", word.to_string().replace('\'', r"'\''"))
}

fn macos_check(
    port: ConfiguredServerPort,
    server: Option<&Path>,
    global_state: Result<String, String>,
    blocks_every_connection: bool,
    program_state: Option<Result<String, String>>,
) -> Check {
    let read_by_hand = format!("Run `{SOCKET_FILTER} --getglobalstate` to read its state.");
    let global_state = match global_state {
        Ok(global_state) => global_state,
        Err(reason) => {
            return Check::warn(
                CheckId::Firewall,
                format!("The macOS Application Firewall's state cannot be read: {reason}"),
                read_by_hand,
            );
        }
    };
    match firewall_on(&global_state) {
        Some(false) => {
            return Check::pass(CheckId::Firewall, "The macOS Application Firewall is off.");
        }
        Some(true) => {}
        None => {
            return Check::warn(
                CheckId::Firewall,
                format!(
                    "The macOS Application Firewall reported a state this check does not know: {}",
                    global_state.trim()
                ),
                read_by_hand,
            );
        }
    }
    if blocks_every_connection {
        return Check::fail(
            CheckId::Firewall,
            format!(
                "The macOS Application Firewall blocks every incoming connection, so phones cannot \
                 reach UDP port {port} to open terminals."
            ),
            "Turn off Block all incoming connections in System Settings > Network > Firewall > \
             Options.",
        );
    }
    let (Some(server), Some(program_state)) = (server, program_state) else {
        return Check::skip(
            CheckId::Firewall,
            "Waits on the Server executable check, since the firewall's rules name the program.",
        );
    };
    let program = posix_quoted(server.display());
    let unblock = format!("sudo {SOCKET_FILTER} --unblockapp {program}");
    match program_state.as_deref().map(program_rule) {
        Ok(ProgramRule::Permitted) => Check::pass(
            CheckId::Firewall,
            format!(
                "The macOS Application Firewall lets `{}` receive connections.",
                server.display()
            ),
        ),
        Ok(ProgramRule::Blocked) => Check::fail(
            CheckId::Firewall,
            format!(
                "The macOS Application Firewall blocks connections to `{}`, so phones cannot \
                 reach its UDP port {port} to open terminals.",
                server.display()
            ),
            format!("Run `{unblock}`."),
        ),
        Ok(ProgramRule::Absent) => Check::warn(
            CheckId::Firewall,
            format!(
                "The macOS Application Firewall has no rule for `{}`, so it asks whether to allow \
                 it when a phone first reaches its UDP port {port}, and again after each rebuild.",
                server.display()
            ),
            format!("Run `sudo {SOCKET_FILTER} --add {program}`, then `{unblock}`."),
        ),
        Ok(ProgramRule::Unrecognized) | Err(_) => Check::warn(
            CheckId::Firewall,
            format!(
                "The macOS Application Firewall is on, and its rule for `{}` cannot be read: {}",
                server.display(),
                program_state.unwrap_or_else(|reason| reason).trim()
            ),
            format!("Run `{SOCKET_FILTER} --getappblocked {program}` to read it."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::report::CheckStatus;

    const SERVER: &str = "/Users/someone/.cargo/bin/mimux-server";
    const ON: &str = "Firewall is enabled. (State = 1)\n";

    fn port() -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(7681).unwrap()
    }

    fn checked(global_state: &str, block_all: &str, program_state: &str) -> Check {
        macos_check(
            port(),
            Some(Path::new(SERVER)),
            Ok(global_state.to_owned()),
            blocks_all(block_all),
            Some(Ok(program_state.to_owned())),
        )
    }

    #[test]
    fn a_firewall_that_is_off_or_permits_the_server_passes() {
        assert_eq!(
            checked("Firewall is disabled. (State = 0)\n", "", "").status(),
            CheckStatus::Pass
        );
        assert_eq!(
            checked(
                ON,
                "Firewall has block all state set to disabled.\n",
                "Incoming connection to the application is permitted.\n"
            )
            .status(),
            CheckStatus::Pass
        );
    }

    #[test]
    fn blocking_everything_or_the_server_fails_with_the_switch_to_change() {
        let all = checked(ON, "Firewall has block all state set to enabled.\n", "");
        assert_eq!(all.status(), CheckStatus::Fail);
        assert!(
            all.fix()
                .unwrap()
                .contains("Block all incoming connections")
        );
        let server = checked(
            ON,
            "",
            "The application is blocked from incoming connections.\n",
        );
        assert_eq!(server.status(), CheckStatus::Fail);
        assert!(server.detail().contains("UDP port 7681"), "{server:?}");
        assert_eq!(
            server.fix(),
            Some(
                "Run `sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp \
                 '/Users/someone/.cargo/bin/mimux-server'`."
            )
        );
    }

    #[test]
    fn a_server_the_firewall_has_not_asked_about_warns_with_the_rule_to_add() {
        let check = checked(
            ON,
            "",
            "The application /Users/someone/.cargo/bin/mimux-server is not part of the firewall\n",
        );

        assert_eq!(check.status(), CheckStatus::Warn);
        assert!(
            check
                .fix()
                .unwrap()
                .contains("--add '/Users/someone/.cargo/bin/mimux-server'")
        );
    }

    #[test]
    fn unrecognized_or_unreadable_states_warn() {
        assert_eq!(checked("something new", "", "").status(), CheckStatus::Warn);
        assert_eq!(checked(ON, "", "something new").status(), CheckStatus::Warn);
        assert_eq!(
            macos_check(port(), None, Err("not found".to_owned()), false, None).status(),
            CheckStatus::Warn
        );
        assert_eq!(
            macos_check(port(), None, Ok(ON.to_owned()), false, None).status(),
            CheckStatus::Skip
        );
    }

    #[test]
    fn a_quote_in_the_server_path_stays_inside_its_shell_word() {
        assert_eq!(
            posix_quoted(Path::new("/Users/o'neil/mimux-server").display()),
            r"'/Users/o'\''neil/mimux-server'"
        );
    }
}
