//! Asks an account's own Claude Code for its usage with the `get_usage` control request of its
//! Agent SDK stream mode, which Anthropic's public documentation leaves out, so a Claude Code
//! update can stop answering it. Claude Code answers with the account's own login, renewing it as
//! a session would; the probe sends no prompt, so no model request is made.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{ClaudeUsageFailure, ClaudeUsageFetchError};
use mimux_models::{
    agents::{AgentTime, ClaudeHome},
    claude_usage::{UsagePercent, UsageWindow, UsageWindows},
};
use serde::Deserialize;

use super::{
    default_home_in,
    json_lines_probe::{ProbeEnd, find_executable, run_probe},
};

const EXECUTABLE_NAME: &str = "claude";
/// Long enough for a cold start that renews the login.
const PROBE_DURATION_MAX: Duration = Duration::from_secs(30);
const INITIALIZE_REQUEST_ID: &str = "mimux-initialize";
const USAGE_REQUEST_ID: &str = "mimux-usage";
/// Hooks have no part in reading usage, and must not report a session nobody started.
const PROBE_SETTINGS: &str = r#"{"disableAllHooks":true}"#;
/// Credentials that would stand in for the account's own login, and plugins, which have nothing
/// to do in the probe.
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
        let installed = home_directory.map(|home| home.join(".local/bin").join(EXECUTABLE_NAME));
        Some(Self {
            executable: find_executable(EXECUTABLE_NAME, path, installed)?,
            default_home: home_directory.and_then(default_home_in),
        })
    }

    pub(super) async fn fetch_usage(
        &self,
        home: &ClaudeHome,
    ) -> Result<UsageWindows, ClaudeUsageFetchError> {
        let requests = [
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
        ];
        match run_probe(
            self.command(home),
            &requests,
            usage_answer,
            PROBE_DURATION_MAX,
        )
        .await
        {
            Ok(answer) => answer,
            Err(ProbeEnd::Unstarted(error)) => Err(failed(
                anyhow::Error::new(error).context("could not start Claude Code"),
            )),
            Err(ProbeEnd::TimedOut) => Err(failed(anyhow::anyhow!(
                "Claude Code did not answer within {} seconds",
                PROBE_DURATION_MAX.as_secs()
            ))),
            Err(ProbeEnd::Exited) => Err(failed(anyhow::anyhow!(
                "Claude Code exited before answering"
            ))),
        }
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

fn failed(detail: anyhow::Error) -> ClaudeUsageFetchError {
    ClaudeUsageFetchError {
        failure: ClaudeUsageFailure::Failed,
        detail,
    }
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
        #[serde(default)]
        error_code: Option<ControlErrorCode>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ControlErrorCode {
    /// Claude Code does not know the request's subtype.
    UnsupportedRequest,
    #[serde(other)]
    Other,
}

/// The usage windows a `get_usage` answer holds.
#[derive(Debug, Deserialize)]
struct UsageResponse {
    five_hour: Option<WindowResponse>,
    seven_day: Option<WindowResponse>,
}

#[derive(Debug, Deserialize)]
struct WindowResponse {
    utilization: Option<f32>,
    resets_at: Option<String>,
}

impl UsageResponse {
    fn windows(self) -> anyhow::Result<UsageWindows> {
        Ok(UsageWindows {
            five_hour: self.five_hour.map(WindowResponse::window).transpose()?,
            seven_day: self.seven_day.map(WindowResponse::window).transpose()?,
        })
    }
}

impl WindowResponse {
    fn window(self) -> anyhow::Result<UsageWindow> {
        let resets_at = self
            .resets_at
            .map(|text| -> anyhow::Result<AgentTime> {
                let timestamp: jiff::Timestamp = text.parse()?;
                Ok(AgentTime::from_unix_micros(
                    timestamp.as_microsecond().max(0),
                ))
            })
            .transpose()?;
        Ok(UsageWindow {
            used: self.utilization.map(UsagePercent::try_new).transpose()?,
            resets_at,
        })
    }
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
                Ok(None) => Err(ClaudeUsageFetchError {
                    failure: ClaudeUsageFailure::SignIn,
                    detail: anyhow::anyhow!("Claude Code has no login with plan usage"),
                }),
                Err(error) => Err(failed(error)),
            })
        }
        ControlResponse::Error {
            request_id,
            error,
            error_code,
        } if request_id == USAGE_REQUEST_ID => {
            let detail = anyhow::anyhow!("Claude Code refused the usage request: {error}");
            Some(Err(match error_code {
                Some(ControlErrorCode::UnsupportedRequest) => ClaudeUsageFetchError {
                    failure: ClaudeUsageFailure::Unsupported,
                    detail,
                },
                Some(ControlErrorCode::Other) | None => failed(detail),
            }))
        }
        ControlResponse::Success { .. } | ControlResponse::Error { .. } => None,
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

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
        assert_eq!(
            lines.next(),
            Some("unset"),
            "the account's own login answers"
        );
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

        assert_eq!(answer.unwrap_err().failure, ClaudeUsageFailure::SignIn);
        let record = fs::read_to_string(directory.path().join("record")).unwrap();
        assert_eq!(record.lines().nth(1), Some("unset"));
    }

    #[tokio::test]
    async fn a_claude_code_without_the_usage_request_reads_as_unsupported() {
        let directory = tempfile::tempdir().unwrap();
        let executable = fake_claude(
            directory.path(),
            r#"printf '%s\n' '{"type":"control_response","response":{"subtype":"error","request_id":"mimux-usage","error":"Unsupported control request subtype: get_usage","error_code":"unsupported_request"}}'"#,
        );

        let refused = probe(executable)
            .fetch_usage(&home("/home/ana/.claude-alt"))
            .await
            .unwrap_err();

        assert_eq!(refused.failure, ClaudeUsageFailure::Unsupported);
        assert!(format!("{refused}").contains("Unsupported control request subtype"));
    }

    #[tokio::test]
    async fn a_refusal_or_an_early_exit_fails() {
        let directory = tempfile::tempdir().unwrap();
        let refusing = fake_claude(
            directory.path(),
            r#"printf '%s\n' '{"type":"control_response","response":{"subtype":"error","request_id":"mimux-usage","error":"Usage is busy","error_code":"internal_error"}}'"#,
        );
        let refused = probe(refusing)
            .fetch_usage(&home("/home/ana/.claude-alt"))
            .await
            .unwrap_err();
        assert_eq!(refused.failure, ClaudeUsageFailure::Failed);
        assert!(format!("{refused}").contains("Usage is busy"));

        let exiting = fake_claude(directory.path(), "exit 1");
        assert_eq!(
            probe(exiting)
                .fetch_usage(&home("/home/ana/.claude-alt"))
                .await
                .unwrap_err()
                .failure,
            ClaudeUsageFailure::Failed
        );
    }

    fn windows(text: &str) -> anyhow::Result<UsageWindows> {
        serde_json::from_str::<UsageResponse>(text)?.windows()
    }

    #[test]
    fn a_response_maps_both_windows_and_their_resets() {
        let windows = windows(
            r#"{"five_hour":{"utilization":25.0,"resets_at":"2026-10-09T03:20:00-03:00"},
                "seven_day":{"utilization":101.5,"resets_at":"2026-10-27T00:00:00.148174+00:00"},
                "seven_day_sonnet":null,"extra_usage":{"is_enabled":false}}"#,
        )
        .unwrap();

        let five_hour = windows.five_hour.unwrap();
        assert_eq!(five_hour.used.map(UsagePercent::get), Some(25.0));
        assert_eq!(
            five_hour.resets_at.map(AgentTime::unix_micros),
            Some(1_791_526_800_000_000),
            "2026-10-09T06:20:00Z"
        );
        let seven_day = windows.seven_day.unwrap();
        assert_eq!(seven_day.used.map(UsagePercent::get), Some(100.0));
        assert_eq!(
            seven_day.resets_at.map(AgentTime::unix_micros),
            Some(1_793_059_200_148_174)
        );
    }

    #[test]
    fn missing_windows_and_shares_stay_unknown_and_invalid_ones_fail() {
        let unknown = windows(r#"{"five_hour":{"utilization":null,"resets_at":null}}"#).unwrap();
        assert_eq!(
            unknown.five_hour,
            Some(UsageWindow {
                used: None,
                resets_at: None
            })
        );
        assert_eq!(unknown.seven_day, None);
        for text in [
            r#"{"five_hour":{"utilization":-1}}"#,
            r#"{"five_hour":{"utilization":"25"}}"#,
            r#"{"five_hour":{"utilization":1,"resets_at":"tomorrow"}}"#,
        ] {
            assert!(windows(text).is_err(), "{text}");
        }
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
