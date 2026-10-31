//! Asks an account's own Claude Code for its usage once the stored login can no longer read it.
//! Claude Code renews an expired login itself, under its own lock, stores the new token, and
//! answers the `get_usage` control request of its Agent SDK stream mode; the probe sends no
//! prompt, so no model request is made.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{ClaudeRenewalFailure, ClaudeUsageFailure, ClaudeUsageFetchError};
use mimux_models::{agents::ClaudeHome, claude_usage::UsageWindows};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

use super::{UsageResponse, default_home_in};
use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const EXECUTABLE_NAME: &str = "claude";
/// Long enough for a cold start that renews the login.
const PROBE_DURATION_MAX: Duration = Duration::from_secs(30);
const EXIT_DURATION_MAX: Duration = Duration::from_secs(5);
/// Far more than the initialize and usage answers; the probe reads no more of a runaway stream.
const OUTPUT_BYTES_MAX: u64 = 8 * 1024 * 1024;
const INITIALIZE_REQUEST_ID: &str = "mimux-initialize";
const USAGE_REQUEST_ID: &str = "mimux-usage";
/// Hooks have no part in reading usage, and must not report a session nobody started.
const PROBE_SETTINGS: &str = r#"{"disableAllHooks":true}"#;
/// Credentials that would stand in for the account's own stored login, and plugins, which have
/// nothing to do in the probe.
const ENVIRONMENT_REMOVED: [&str; 4] = [
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_PLUGIN_DIRS",
];

#[derive(Clone, Debug)]
pub(super) struct ClaudeCodeProbe {
    executable: PathBuf,
    /// The home Claude Code uses without `CLAUDE_CONFIG_DIR`, which keeps its global config
    /// beside the user's home instead of inside it, so the probe leaves the variable unset there.
    default_home: Option<ClaudeHome>,
}

impl ClaudeCodeProbe {
    /// A probe running the first `claude` on `path`, else the native installer's
    /// `~/.local/bin/claude`; `None` when neither is installed.
    pub(super) fn find(path: Option<&OsStr>, home_directory: Option<&Path>) -> Option<Self> {
        let on_path = path
            .into_iter()
            .flat_map(std::env::split_paths)
            .map(|directory| directory.join(EXECUTABLE_NAME));
        let installed = home_directory.map(|home| home.join(".local/bin").join(EXECUTABLE_NAME));
        let executable = on_path
            .chain(installed)
            .find(|candidate| is_executable(candidate))?;
        Some(Self {
            executable,
            default_home: home_directory.and_then(default_home_in),
        })
    }

    pub(super) async fn fetch_usage(
        &self,
        home: &ClaudeHome,
    ) -> Result<UsageWindows, ClaudeUsageFetchError> {
        let mut command = self.command(home);
        let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
        let mut child = command
            .spawn()
            .inspect_err(|error| log.spawn_failed(error))
            .map_err(|error| {
                renewal_error(
                    ClaudeRenewalFailure::LoginExpired,
                    anyhow::Error::new(error).context("could not start Claude Code"),
                )
            })?;
        let pid = child.id();
        log.spawned(pid);
        let answer = tokio::time::timeout(PROBE_DURATION_MAX, exchange(&mut child))
            .await
            .unwrap_or_else(|_| {
                Err(renewal_error(
                    ClaudeRenewalFailure::Failed,
                    anyhow::anyhow!(
                        "Claude Code did not answer within {} seconds",
                        PROBE_DURATION_MAX.as_secs()
                    ),
                ))
            });
        drop(child.stdin.take());
        if let Ok(Ok(status)) = tokio::time::timeout(EXIT_DURATION_MAX, child.wait()).await {
            log.exited(pid, &ChildExit::from(status));
        } else {
            log.signaled(pid, "SIGKILL");
            let _ = child.kill().await;
        }
        answer
    }

    fn command(&self, home: &ClaudeHome) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.executable);
        command
            .args([
                "--output-format",
                "stream-json",
                "--verbose",
                "--input-format",
                "stream-json",
                "--no-session-persistence",
                "--setting-sources",
                "user",
                "--strict-mcp-config",
                "--settings",
                PROBE_SETTINGS,
            ])
            .current_dir(std::env::temp_dir())
            .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
            .env("CLAUDE_CODE_AUTO_CONNECT_IDE", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for name in ENVIRONMENT_REMOVED {
            command.env_remove(name);
        }
        if self.default_home.as_ref() == Some(home) {
            command.env_remove("CLAUDE_CONFIG_DIR");
        } else {
            command.env("CLAUDE_CONFIG_DIR", home.as_ref());
        }
        command
    }
}

fn renewal_error(failure: ClaudeRenewalFailure, detail: anyhow::Error) -> ClaudeUsageFetchError {
    ClaudeUsageFetchError {
        failure: ClaudeUsageFailure::Renewal(failure),
        detail: detail.context("the stored Claude login could not read usage, so Claude Code ran"),
    }
}

async fn exchange(
    child: &mut tokio::process::Child,
) -> Result<UsageWindows, ClaudeUsageFetchError> {
    let exited = || {
        renewal_error(
            ClaudeRenewalFailure::Failed,
            anyhow::anyhow!("Claude Code exited before answering"),
        )
    };
    let stdout = child.stdout.take().ok_or_else(exited)?;
    let stdin = child.stdin.as_mut().ok_or_else(exited)?;
    for request in [
        serde_json::json!({
            "type": "control_request",
            "request_id": INITIALIZE_REQUEST_ID,
            "request": {"subtype": "initialize"},
        }),
        serde_json::json!({
            "type": "control_request",
            "request_id": USAGE_REQUEST_ID,
            "request": {"subtype": "get_usage", "skip_behaviors": true},
        }),
    ] {
        let line = format!("{request}\n");
        if stdin.write_all(line.as_bytes()).await.is_err() {
            return Err(exited());
        }
    }
    if stdin.flush().await.is_err() {
        return Err(exited());
    }
    let mut lines = BufReader::new(stdout.take(OUTPUT_BYTES_MAX)).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(answer) = usage_answer(&line) {
            return answer;
        }
    }
    Err(exited())
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamMessage {
    ControlResponse {
        response: ControlResponse,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum ControlResponse {
    Success {
        request_id: String,
        #[serde(default)]
        response: serde_json::Value,
    },
    Error {
        request_id: String,
        #[serde(default)]
        error: String,
    },
}

#[derive(Deserialize)]
struct UsageAnswer {
    rate_limits_available: bool,
    rate_limits: Option<UsageResponse>,
}

/// The usage request's outcome when `line` answers it, else `None`: other messages, answers to
/// other requests, and lines that are not JSON pass by.
fn usage_answer(line: &str) -> Option<Result<UsageWindows, ClaudeUsageFetchError>> {
    let Ok(StreamMessage::ControlResponse { response }) = serde_json::from_str(line) else {
        return None;
    };
    match response {
        ControlResponse::Success {
            request_id,
            response,
        } if request_id == USAGE_REQUEST_ID => {
            let answer = serde_json::from_value::<UsageAnswer>(response)
                .map_err(anyhow::Error::from)
                .and_then(|answer| match answer {
                    UsageAnswer {
                        rate_limits_available: true,
                        rate_limits: Some(usage),
                    } => usage.windows().map(Some),
                    _ => Ok(None),
                })
                .context("could not decode Claude Code's usage answer");
            Some(match answer {
                Ok(Some(windows)) => Ok(windows),
                Ok(None) => Err(renewal_error(
                    ClaudeRenewalFailure::SignIn,
                    anyhow::anyhow!("Claude Code has no plan usage for this login"),
                )),
                Err(error) => Err(renewal_error(ClaudeRenewalFailure::Failed, error)),
            })
        }
        ControlResponse::Error { request_id, error } if request_id == USAGE_REQUEST_ID => {
            Some(Err(renewal_error(
                ClaudeRenewalFailure::SignIn,
                anyhow::anyhow!("Claude Code refused the usage request: {error}"),
            )))
        }
        ControlResponse::Success { .. } | ControlResponse::Error { .. } => None,
    }
}

pub(super) fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use mimux_models::claude_usage::UsagePercent;

    use super::*;

    /// A stand-in for `claude` in `directory` that records its arguments and account, then
    /// answers the usage request as the shell command `answer` says.
    fn fake_claude(directory: &Path, answer: &str) -> PathBuf {
        let path = directory.join(EXECUTABLE_NAME);
        let record = directory.join("record");
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" "${{CLAUDE_CONFIG_DIR-unset}}" "${{CLAUDE_CODE_OAUTH_TOKEN-unset}}" > '{record}'
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) printf '%s\n' 'warming up' '{{"type":"system","subtype":"init"}}' '{{"type":"control_response","response":{{"subtype":"success","request_id":"mimux-initialize","response":{{}}}}}}' ;;
    *'"get_usage"'*) {answer} ;;
  esac
done
"#,
                record = record.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn probe(executable: PathBuf) -> ClaudeCodeProbe {
        ClaudeCodeProbe {
            executable,
            default_home: ClaudeHome::try_new("/home/ana/.claude".to_owned()).ok(),
        }
    }

    fn home(path: &str) -> ClaudeHome {
        ClaudeHome::try_new(path.to_owned()).unwrap()
    }

    #[tokio::test]
    async fn claude_code_answers_the_usage_request_for_the_accounts_own_home() {
        let directory = tempfile::tempdir().unwrap();
        let executable = fake_claude(
            directory.path(),
            r#"printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"mimux-usage","response":{"subscription_type":"max","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":14,"resets_at":"2026-10-27T00:00:00.148174+00:00","limit_dollars":null},"seven_day":{"utilization":2,"resets_at":null}}}}}'"#,
        );

        let windows = probe(executable)
            .fetch_usage(&home("/home/ana/.claude-alt"))
            .await
            .unwrap();

        assert_eq!(
            windows
                .five_hour
                .and_then(|window| window.used)
                .map(UsagePercent::get),
            Some(14.0)
        );
        let record = fs::read_to_string(directory.path().join("record")).unwrap();
        let mut lines = record.lines();
        assert!(lines.next().is_some_and(|arguments| {
            arguments.contains("--input-format stream-json")
                && arguments.contains("--no-session-persistence")
                && arguments.contains(r#"{"disableAllHooks":true}"#)
        }));
        assert_eq!(lines.next(), Some("/home/ana/.claude-alt"));
        assert_eq!(lines.next(), Some("unset"), "the stored login answers");
    }

    #[tokio::test]
    async fn the_default_home_runs_without_claude_config_dir() {
        let directory = tempfile::tempdir().unwrap();
        let executable = fake_claude(
            directory.path(),
            r#"printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"mimux-usage","response":{"rate_limits_available":false,"rate_limits":null}}}'"#,
        );

        let answer = probe(executable)
            .fetch_usage(&home("/home/ana/.claude"))
            .await;

        assert_eq!(
            answer.unwrap_err().failure,
            ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::SignIn)
        );
        let record = fs::read_to_string(directory.path().join("record")).unwrap();
        assert_eq!(record.lines().nth(1), Some("unset"));
    }

    #[tokio::test]
    async fn a_refusal_or_an_early_exit_is_a_failed_renewal() {
        let directory = tempfile::tempdir().unwrap();
        let refusing = fake_claude(
            directory.path(),
            r#"printf '%s\n' '{"type":"control_response","response":{"subtype":"error","request_id":"mimux-usage","error":"not logged in"}}'"#,
        );
        let refused = probe(refusing)
            .fetch_usage(&home("/home/ana/.claude-alt"))
            .await
            .unwrap_err();
        assert_eq!(
            refused.failure,
            ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::SignIn)
        );
        assert!(format!("{refused}").contains("not logged in"));

        let exiting = fake_claude(directory.path(), "exit 1");
        assert_eq!(
            probe(exiting)
                .fetch_usage(&home("/home/ana/.claude-alt"))
                .await
                .unwrap_err()
                .failure,
            ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::Failed)
        );
    }

    #[test]
    fn claude_is_found_on_path_or_where_the_native_installer_puts_it() {
        let directory = tempfile::tempdir().unwrap();
        let bin = directory.path().join("bin");
        let installed = directory.path().join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("claude"), "").unwrap();
        fs::set_permissions(installed.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(bin.join("claude"), "").unwrap();
        let path = std::env::join_paths([&bin]).unwrap();
        let found = |path: Option<&OsStr>, home: Option<&Path>| {
            ClaudeCodeProbe::find(path, home).map(|probe| probe.executable)
        };

        assert_eq!(
            found(Some(&path), Some(directory.path())),
            Some(installed.join("claude")),
            "a file that is not executable is passed over"
        );
        fs::set_permissions(bin.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            found(Some(&path), Some(directory.path())),
            Some(bin.join("claude"))
        );
        assert_eq!(found(None, None), None);
    }
}
