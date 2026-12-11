#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives status-line usage reports and the fetcher of listed accounts through a real server
//! with a stubbed `claude`.

use std::{path::Path, process::Child, time::Duration};

use mimux_models::{
    agents::{AgentTime, ClaudeHome},
    claude_usage::{
        ClaudeAccountName, ClaudeUsage, ClaudeUsageSnapshot, UsagePercent, UsageUnavailableReason,
        UsageWindow, UsageWindows,
    },
};
use mimux_wire::{
    claude_usage::ClaudeUsageReport,
    pb::{self, usage_service_client::UsageServiceClient},
    usage_display::{AccountVisibility, ShownUsage},
};

use crate::support;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// Records its account and the login token it was given, then answers the usage request as a
/// signed-in account with a 5-hour window 14 % used under the home `CLAUDE_CONFIG_DIR` names, and
/// as a signed-out one under the default home.
const CLAUDE_STUB: &str = r#"#!/bin/sh
root=$(dirname "$0")
printf '%s %s\n' "${CLAUDE_CONFIG_DIR-unset}" "${CLAUDE_CODE_OAUTH_TOKEN-unset}" >> "$root/claude-runs"
while IFS= read -r line; do
  case "$line" in
    *'"get_usage"'*)
      if [ -n "${CLAUDE_CONFIG_DIR-}" ]; then
        printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"mimux-usage","response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":14,"resets_at":null},"seven_day":null}}}}'
      else
        printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"mimux-usage","response":{"rate_limits_available":false,"rate_limits":null}}}'
      fi ;;
  esac
done
"#;

struct UsageFixture {
    root: tempfile::TempDir,
    server: support::ServerProcess,
}

impl UsageFixture {
    fn home(&self) -> std::path::PathBuf {
        self.root.path().join("home")
    }

    async fn report(&self, claude_home: Option<&str>, five_hour: f32) {
        let report = ClaudeUsageReport {
            claude_home: claude_home.map(|home| ClaudeHome::try_new(home.to_owned()).unwrap()),
            windows: windows(five_hour),
            sampled_at: now(),
        };
        UsageServiceClient::new(support::connect(self.server.port()).await)
            .report_claude_usage(pb::ReportClaudeUsageRequest::from(&report))
            .await
            .unwrap();
    }

    async fn watch(&self) -> support::streaming::ClientStream {
        support::open_stream(
            self.server.port(),
            pb::stream_open::Request::Usage(pb::WatchUsageRequest {}),
        )
        .await
    }
}

fn now() -> AgentTime {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    AgentTime::from_unix_micros(i64::try_from(micros).unwrap())
}

fn windows(five_hour: f32) -> UsageWindows {
    UsageWindows {
        five_hour: Some(UsageWindow {
            used: Some(UsagePercent::try_new(five_hour).unwrap()),
            resets_at: None,
        }),
        seven_day: None,
    }
}

fn spawn_server(port: u16, root: &Path) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    support::server_command(root, &[&root.join("bin")])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("MIMUX_CONFIG", root.join("config.toml"))
        .env("CLAUDE_CODE_OAUTH_TOKEN", "server-token")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// A server whose `config.toml` holds `config` and whose root holds `files`, with a stub `claude`
/// on its `PATH`.
fn fixture(config: &str, files: &[(&str, &str)]) -> UsageFixture {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(FIXTURE_RUNNER, bin.join("tmux")).unwrap();
    std::fs::write(bin.join("tmux.fixture"), "").unwrap();
    let claude = bin.join("claude");
    std::fs::write(&claude, CLAUDE_STUB).unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        root.path().join("config.toml"),
        support::named_config(config),
    )
    .unwrap();
    for (path, contents) in files {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    UsageFixture { root, server }
}

/// Reads snapshots until one satisfies `accepts`.
async fn snapshot_where(
    stream: &mut support::streaming::ClientStream,
    accepts: impl Fn(&ClaudeUsageSnapshot) -> bool,
) -> ClaudeUsageSnapshot {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: pb::WatchUsageResponse = stream.message().await.unwrap().unwrap();
            let snapshot = ClaudeUsageSnapshot::try_from(response).unwrap();
            if accepts(&snapshot) {
                return snapshot;
            }
        }
    })
    .await
    .unwrap()
}

fn accounts(snapshot: &ClaudeUsageSnapshot) -> Vec<(String, String, ClaudeUsage)> {
    snapshot
        .accounts
        .iter()
        .map(|account| {
            (
                account.account.name.to_string(),
                account.account.home.to_string(),
                account.usage.clone(),
            )
        })
        .collect()
}

fn five_hour_used(usage: &ClaudeUsage) -> Option<f32> {
    match usage {
        ClaudeUsage::Sampled { windows, .. } => windows
            .five_hour
            .and_then(|window| window.used)
            .map(UsagePercent::get),
        ClaudeUsage::Pending | ClaudeUsage::Unavailable(_) => None,
    }
}

#[tokio::test]
async fn status_lines_report_each_homes_usage_without_fetching_any() {
    let fixture = fixture("", &[]);
    let mut stream = fixture.watch().await;
    assert_eq!(
        snapshot_where(&mut stream, |_| true).await,
        ClaudeUsageSnapshot::default()
    );

    let alt = fixture.home().join(".claude-alt");
    fixture.report(None, 20.0).await;
    fixture.report(alt.to_str(), 35.0).await;

    let snapshot = snapshot_where(&mut stream, |snapshot| snapshot.accounts.len() == 2).await;
    let reported: Vec<_> = accounts(&snapshot)
        .into_iter()
        .map(|(name, home, usage)| (name, home, five_hour_used(&usage)))
        .collect();
    let default_home = fixture.home().join(".claude");
    assert_eq!(
        reported,
        [
            (
                "main".to_owned(),
                default_home.display().to_string(),
                Some(20.0)
            ),
            (
                "claude-alt".to_owned(),
                alt.display().to_string(),
                Some(35.0)
            ),
        ]
    );
    assert!(
        !fixture.root.path().join("bin/claude-runs").exists(),
        "without listed accounts the fetcher never runs"
    );
}

#[tokio::test]
async fn each_listed_account_reads_usage_through_its_own_claude_code() {
    let config = "[[usage.accounts]]\nname = \"alt\"\nhome = \"~/.claude-alt\"\n\n\
                  [[usage.accounts]]\nname = \"main\"\nhome = \"~/.claude\"\n";
    let fixture = fixture(config, &[]);
    let alt = fixture.home().join(".claude-alt");
    let mut stream = fixture.watch().await;

    let snapshot = snapshot_where(&mut stream, |snapshot| {
        snapshot
            .accounts
            .iter()
            .all(|account| account.usage != ClaudeUsage::Pending)
    })
    .await;
    let usage: Vec<_> = accounts(&snapshot)
        .into_iter()
        .map(|(name, _, usage)| (name, usage))
        .collect();
    assert_eq!(usage[0].0, "alt");
    assert_eq!(five_hour_used(&usage[0].1), Some(14.0));
    assert_eq!(
        usage[1],
        (
            "main".to_owned(),
            ClaudeUsage::Unavailable(UsageUnavailableReason::SignIn)
        ),
        "an account whose Claude Code has no login asks for one"
    );
    let runs = std::fs::read_to_string(fixture.root.path().join("bin/claude-runs")).unwrap();
    let mut runs: Vec<_> = runs.lines().collect();
    runs.sort_unstable();
    assert_eq!(
        runs,
        [format!("{} unset", alt.display()).as_str(), "unset unset"],
        "each account's own Claude Code ran with its own login, and no token from the server"
    );
}

#[tokio::test]
async fn the_usage_stream_carries_the_account_choice_native_surfaces_save() {
    const SAVED_PATH: &str = "xdg-state/mimux-pet/desk-usage.json";
    let saved = |visibility: &str| {
        format!(
            r#"{{"accounts_shown":{{"mode_default":"show","accounts":{{"codex":"{visibility}"}}}}}}"#
        )
    };
    let fixture = fixture("", &[(SAVED_PATH, &saved("hide"))]);
    let codex = ClaudeAccountName::try_new("codex".to_owned()).unwrap();
    let mut stream = fixture.watch().await;
    let mut visibility = async || {
        let response: pb::WatchUsageResponse = stream.message().await.unwrap().unwrap();
        ShownUsage::try_from(response)
            .unwrap()
            .accounts_shown
            .visibility(&codex)
    };

    assert_eq!(visibility().await, AccountVisibility::Hide);

    std::fs::write(
        fixture.root.path().join(SAVED_PATH),
        saved("only-when-current"),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while visibility().await != AccountVisibility::OnlyWhenCurrent {}
    })
    .await
    .unwrap();
}
