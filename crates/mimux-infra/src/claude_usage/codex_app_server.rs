//! Asks a Codex account's own `codex app-server` for its plan usage with the
//! `account/rateLimits/read` request, as Codex's own clients do. The probe starts no thread, so no
//! model request is made.

use std::{
    ffi::OsStr,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{
    ClaudeCredentialsFingerprint, ClaudeUsageFailure, ClaudeUsageFetchError,
};
use mimux_models::{
    agents::{AgentTime, ClaudeHome},
    claude_usage::{UsagePercent, UsageWindow, UsageWindows},
};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

use super::claude_code::is_executable;
use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const EXECUTABLE_NAME: &str = "codex";
/// Where per-user installers put `codex`, under the home directory, for a service whose `PATH`
/// leaves them out.
const INSTALLED_DIRECTORIES: [&str; 6] = [
    ".local/bin",
    ".deno/bin",
    ".bun/bin",
    ".cargo/bin",
    ".npm-global/bin",
    ".volta/bin",
];
/// Long enough for a cold start through a JavaScript runtime.
const PROBE_DURATION_MAX: Duration = Duration::from_secs(30);
const EXIT_DURATION_MAX: Duration = Duration::from_secs(5);
/// Far more than the initialize and usage answers; the probe reads no more of a runaway stream.
const OUTPUT_BYTES_MAX: u64 = 8 * 1024 * 1024;
const AUTH_FILE_BYTES_MAX: u64 = 64 * 1024;
const INITIALIZE_REQUEST_ID: u64 = 1;
const USAGE_REQUEST_ID: u64 = 2;
const MICROS_PER_SECOND: i64 = 1_000_000;
/// Codex names its windows by length: the 5-hour one, and the weekly one.
const FIVE_HOUR_WINDOW_MINUTES_MAX: i64 = 24 * 60;
const WEEKLY_WINDOW_MINUTES: std::ops::RangeInclusive<i64> = 6 * 24 * 60..=8 * 24 * 60;

#[derive(Clone, Debug)]
pub(super) struct CodexAppServerProbe {
    executable: PathBuf,
}

impl CodexAppServerProbe {
    /// A probe running the first `codex` on `path`, else one a per-user installer put under the
    /// home directory; `None` when none is installed.
    pub(super) fn find(path: Option<&OsStr>, home_directory: Option<&Path>) -> Option<Self> {
        let on_path = path
            .into_iter()
            .flat_map(std::env::split_paths)
            .map(|directory| directory.join(EXECUTABLE_NAME));
        let installed = home_directory.into_iter().flat_map(|home| {
            INSTALLED_DIRECTORIES
                .iter()
                .map(move |directory| home.join(directory).join(EXECUTABLE_NAME))
        });
        let executable = on_path
            .chain(installed)
            .find(|candidate| is_executable(candidate))?;
        Some(Self { executable })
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
                failed(anyhow::Error::new(error).context("could not start `codex app-server`"))
            })?;
        let pid = child.id();
        log.spawned(pid);
        let answer = tokio::time::timeout(PROBE_DURATION_MAX, exchange(&mut child))
            .await
            .unwrap_or_else(|_| {
                Err(failed(anyhow::anyhow!(
                    "`codex app-server` did not answer within {} seconds",
                    PROBE_DURATION_MAX.as_secs()
                )))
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
            .arg("app-server")
            .current_dir(std::env::temp_dir())
            .env("CODEX_HOME", home.as_ref())
            // An API key would stand in for the account's own login.
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }
}

/// Tells one stored Codex login from another without keeping it, or `None` while the account
/// has none to read.
pub(super) async fn credentials_fingerprint(
    home: &ClaudeHome,
) -> Option<ClaudeCredentialsFingerprint> {
    let file = tokio::fs::File::open(Path::new(home.as_ref()).join("auth.json"))
        .await
        .ok()?;
    let mut bytes = Vec::new();
    file.take(AUTH_FILE_BYTES_MAX)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Some(ClaudeCredentialsFingerprint::new(hasher.finish()))
}

fn failed(detail: anyhow::Error) -> ClaudeUsageFetchError {
    ClaudeUsageFetchError {
        failure: ClaudeUsageFailure::Failed,
        detail,
    }
}

async fn exchange(
    child: &mut tokio::process::Child,
) -> Result<UsageWindows, ClaudeUsageFetchError> {
    let exited = || {
        failed(anyhow::anyhow!(
            "`codex app-server` exited before answering"
        ))
    };
    let stdout = child.stdout.take().ok_or_else(exited)?;
    let stdin = child.stdin.as_mut().ok_or_else(exited)?;
    for message in [
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": INITIALIZE_REQUEST_ID,
            "method": "initialize",
            "params": {"clientInfo": {
                "name": "mimux",
                "title": "Mimux",
                "version": env!("CARGO_PKG_VERSION"),
            }},
        }),
        serde_json::json!({"jsonrpc": "2.0", "method": "initialized"}),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": USAGE_REQUEST_ID,
            "method": "account/rateLimits/read",
            "params": null,
        }),
    ] {
        let line = format!("{message}\n");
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
struct Response {
    id: Option<u64>,
    result: Option<UsageResult>,
    error: Option<ResponseError>,
}

#[derive(Deserialize)]
struct ResponseError {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageResult {
    rate_limits: RateLimits,
}

#[derive(Deserialize)]
struct RateLimits {
    primary: Option<RateLimitWindow>,
    secondary: Option<RateLimitWindow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimitWindow {
    used_percent: Option<f32>,
    window_duration_mins: Option<i64>,
    /// Seconds since the Unix epoch.
    resets_at: Option<i64>,
}

/// The usage request's outcome when `line` answers it, else `None`: notifications, answers to
/// other requests, and lines that are not JSON pass by.
fn usage_answer(line: &str) -> Option<Result<UsageWindows, ClaudeUsageFetchError>> {
    let response: Response = serde_json::from_str(line).ok()?;
    if response.id != Some(USAGE_REQUEST_ID) {
        return None;
    }
    Some(match (response.result, response.error) {
        (Some(result), _) => windows(result.rate_limits)
            .context("could not decode Codex's usage answer")
            .map_err(failed),
        (None, error) => {
            let message = error.map(|error| error.message).unwrap_or_default();
            Err(ClaudeUsageFetchError {
                failure: ClaudeUsageFailure::SignIn,
                detail: anyhow::anyhow!("Codex refused the usage request: {message}"),
            })
        }
    })
}

/// Places each window by its length rather than its position: a plan with only a weekly limit
/// reports it as `primary`. A window of another length, such as a monthly one, is left out.
fn windows(limits: RateLimits) -> anyhow::Result<UsageWindows> {
    let mut windows = UsageWindows::default();
    for limit in [limits.primary, limits.secondary].into_iter().flatten() {
        let Some(minutes) = limit.window_duration_mins else {
            continue;
        };
        let window = UsageWindow {
            used: limit.used_percent.map(UsagePercent::try_new).transpose()?,
            resets_at: limit
                .resets_at
                .and_then(|seconds| seconds.checked_mul(MICROS_PER_SECOND))
                .map(AgentTime::from_unix_micros),
        };
        if minutes <= FIVE_HOUR_WINDOW_MINUTES_MAX {
            windows.five_hour = Some(window);
        } else if WEEKLY_WINDOW_MINUTES.contains(&minutes) {
            windows.seven_day = Some(window);
        }
    }
    Ok(windows)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use super::*;

    fn answer(line: &str) -> Option<Result<UsageWindows, ClaudeUsageFailure>> {
        usage_answer(line).map(|answer| answer.map_err(|error| error.failure))
    }

    #[test]
    fn windows_follow_their_length_whatever_their_position() {
        let weekly_only = answer(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":39,"windowDurationMins":10080,"resetsAt":1793905094},"secondary":null,"planType":"prolite"}}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(weekly_only.five_hour, None);
        let week = weekly_only.seven_day.unwrap();
        assert_eq!(week.used.map(UsagePercent::get), Some(39.0));
        assert_eq!(
            week.resets_at.map(AgentTime::unix_micros),
            Some(1_793_905_094_000_000)
        );

        let both = answer(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":2,"windowDurationMins":300},"secondary":{"usedPercent":7,"windowDurationMins":10080},"credits":null}}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            both.five_hour.unwrap().used.map(UsagePercent::get),
            Some(2.0)
        );
        assert_eq!(
            both.seven_day.unwrap().used.map(UsagePercent::get),
            Some(7.0)
        );

        let monthly = answer(
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":5,"windowDurationMins":43200}}}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(monthly, UsageWindows::default());
    }

    #[test]
    fn other_messages_pass_by_and_a_refusal_asks_to_sign_in() {
        assert!(answer("not json").is_none());
        assert!(answer(r#"{"id":1,"result":{"userAgent":"codex"}}"#).is_none());
        assert!(answer(r#"{"method":"account/rateLimits/updated","params":{}}"#).is_none());
        assert_eq!(
            answer(r#"{"id":2,"error":{"code":-32600,"message":"not logged in"}}"#),
            Some(Err(ClaudeUsageFailure::SignIn))
        );
        assert_eq!(
            answer(
                r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":-3,"windowDurationMins":300}}}}"#
            ),
            Some(Err(ClaudeUsageFailure::Failed))
        );
    }

    #[tokio::test]
    async fn the_probe_runs_the_accounts_own_app_server() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("record");
        let path = directory.path().join(EXECUTABLE_NAME);
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" "${{CODEX_HOME-unset}}" "${{OPENAI_API_KEY-unset}}" > '{record}'
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) printf '%s\n' '{{"id":1,"result":{{}}}}' ;;
    *'rateLimits/read'*) printf '%s\n' '{{"method":"remoteControl/status/changed","params":{{}}}}' '{{"id":2,"result":{{"rateLimits":{{"primary":{{"usedPercent":12.5,"windowDurationMins":10080}}}}}}}}' ;;
  esac
done
"#,
                record = record.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let probe = CodexAppServerProbe::find(Some(directory.path().as_os_str()), None).unwrap();
        let home = ClaudeHome::try_new("/home/ana/.codex".to_owned()).unwrap();

        let windows = probe.fetch_usage(&home).await.unwrap();

        assert_eq!(
            windows.seven_day.unwrap().used.map(UsagePercent::get),
            Some(12.5)
        );
        assert_eq!(
            fs::read_to_string(&record).unwrap(),
            "app-server\n/home/ana/.codex\nunset\n"
        );
    }

    #[test]
    fn a_service_finds_codex_where_per_user_installers_put_it() {
        let home = tempfile::tempdir().unwrap();
        let installed = home.path().join(".deno/bin");
        fs::create_dir_all(&installed).unwrap();
        let executable = installed.join(EXECUTABLE_NAME);
        fs::write(&executable, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();

        let probe = CodexAppServerProbe::find(Some(OsStr::new("/nonexistent")), Some(home.path()));

        assert_eq!(probe.map(|probe| probe.executable), Some(executable));
        assert!(CodexAppServerProbe::find(None, None).is_none());
    }
}
