//! Checks, in headless Chromium at phone size, what the phone app says about a configured host
//! that is not answering: an isolated server whose project `work` runs in a private tmux and
//! whose configured host `notebook` answers through a stand-in `ssh`, which lists the project's
//! session there until the check takes the host away, and then fails as `ssh` does when a host
//! sleeps.
//!
//! With `notebook` away, the status mark says it is not answering and its details say when it was
//! last reached; the project's session list keeps `notebook`'s session, dimmed and marked
//! unavailable; opening it shows the host and the time on the tab within a second. Once
//! `notebook` answers again the tab attaches on its own. A session started on `notebook` after the
//! server saw it go, before the app heard, fails with a message naming it. The tab and status
//! mark read the same in Brazilian Portuguese.
//!
//! `just e2e-host-unavailable` builds the debug application and runs it; it writes a screenshot of
//! each state, and on failure the page's accessibility tree and the server log, under the
//! directory its first argument names, `.artifacts/host-unavailable-check/` by default.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerProcess},
    browser::{self, Engine},
    terminal,
    tmux_project::TmuxProjectFixture,
};
use mimux_client::request;
use mimux_wire::{
    pb::{ListTerminalSessionsRequest, RefreshRemoteHostsRequest, remote_host_sessions::Listing},
    terminal::{
        TerminalData, TerminalReconnectPolicy, TerminalServerFrame, TerminalStreamState,
        encode_terminal_server_frame,
    },
};
use playwright_rs::{expect, protocol::Page};

/// The home screen, whose app bar shows the connection status.
const HOME_PATH: &str = "/";
const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
const NOTEBOOK_TAB_PATH: &str = "/workspaces/projects/wrk/notebook:1/terminal";
/// The tab's reason must show this soon after it opens, well inside `ssh`'s 10 s connect timeout.
const REFUSAL_SHOWN_MAX: Duration = Duration::from_millis(1_500);
/// Covers a requested listing of the host and the app hearing of it.
const LISTING_WAIT_MAX: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_millis(600);
/// Holds the app's streams, which carry host listings, while the server notices the host go.
const STREAMS_PAUSED: Duration = Duration::from_secs(15);

/// Answers as `notebook`'s Mimux does over `ssh` until `notebook-away` exists beside it, then
/// fails as `ssh` does when the host sleeps.
const NOTEBOOK_SSH: &str = r#"#!/bin/sh
directory="$(dirname "$0")"
for argument in "$@"; do remote="$argument"; done
if test -f "$directory/notebook-away"; then
  echo 'ssh: connect to host notebook port 22: Connection timed out' >&2
  exit 255
fi
case "$remote" in
  *"'terminal' 'list' '--json'"*) printf '["work"]' ;;
  *"'terminal' 'panes' '--json'"*)
    printf '[{"session_name":"work","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]}]' ;;
  *"'terminal' 'activity' 'watch'"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  *"'terminal' 'relay'"*) cat "$directory/notebook-relay-frames"; cat > /dev/null ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: host listings reach the app over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/host-unavailable-check"),
    };
    fs::create_dir_all(&artifacts)?;

    run_with_server(&artifacts, Locale::English).await?;
    run_with_server(&artifacts, Locale::BrazilianPortuguese).await?;
    println!(
        "the app named notebook while it was away and attached it once it answered, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// The language the browser asks the app for; each runs against a server of its own, since a
/// pairing cookie serves one browser context.
#[derive(Clone, Copy)]
enum Locale {
    English,
    BrazilianPortuguese,
}

async fn run_with_server(artifacts: &Path, locale: Locale) -> Result<()> {
    let (fixture, mut options) = TmuxProjectFixture::create("mimux-host-unavailable-")?;
    let executables = options
        .multiplexer
        .as_ref()
        .context("tracked projects come with a multiplexer fixture")?
        .directory
        .path()
        .to_path_buf();
    write_notebook(&executables)?;
    options.config = Some("hosts = [\"notebook\"]\n".to_owned());
    options.stream_network = true;
    let log = match locale {
        Locale::English => "server.log",
        Locale::BrazilianPortuguese => "server-pt-br.log",
    };
    options.log_path = Some(artifacts.join(log));
    let server = app::start(options).await?;
    let check = Check {
        server: &server,
        away: executables.join("notebook-away"),
        artifacts,
    };
    let outcome = check.run(locale).await;
    drop(server);
    drop(fixture);
    outcome
}

fn write_notebook(executables: &Path) -> Result<()> {
    let ssh = executables.join("ssh");
    fs::write(&ssh, NOTEBOOK_SSH)?;
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755))?;
    let mut frames = Vec::new();
    for frame in [
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: TerminalStreamState::Fresh,
            multiplexer: None,
        },
        TerminalServerFrame::Output(TerminalData::try_new(&b"notebook answers again\r\n"[..])?),
    ] {
        let frame = encode_terminal_server_frame(&frame);
        frames.extend(u32::try_from(frame.len())?.to_be_bytes());
        frames.extend(frame);
    }
    fs::write(executables.join("notebook-relay-frames"), frames)?;
    Ok(())
}

struct Check<'run> {
    server: &'run ServerProcess,
    away: PathBuf,
    artifacts: &'run Path,
}

impl Check<'_> {
    async fn run(&self, locale: Locale) -> Result<()> {
        self.wait_for_notebook(|listing| matches!(listing, Listing::Running(_)))
            .await
            .context("notebook answers before it goes away")?;
        self.take_notebook_away().await?;
        let (session, name) = match locale {
            Locale::English => (browser::open().await?, "en"),
            Locale::BrazilianPortuguese => (
                browser::open_with(|options| options.locale("pt-BR".to_owned())).await?,
                "pt-BR",
            ),
        };
        let outcome = match locale {
            Locale::English => self.in_english(&session.page).await,
            Locale::BrazilianPortuguese => self.in_portuguese(&session.page).await,
        };
        self.keep_failure(&session.page, outcome.is_err(), name)
            .await;
        session.close().await?;
        outcome
    }

    async fn in_english(&self, page: &Page) -> Result<()> {
        self.server.authorize(page).await?;
        page.goto(&self.server.url(HOME_PATH), None).await?;
        let mark = page.locator(r#"[data-testid="connection-status"]"#);
        expect(mark.clone())
            .to_have_attribute("data-state", "host-unavailable")
            .await
            .context("the status mark reports notebook")?;
        expect(mark.clone())
            .to_have_attribute("aria-label", "notebook isn't answering")
            .await?;
        self.screenshot(page, "status-mark").await?;
        mark.click(None).await?;
        let details = page.locator(".connection-status-details .connection-description");
        expect(details)
            .to_contain_text("notebook was last reached at")
            .await
            .context("the status details say when notebook was last reached")?;
        self.screenshot(page, "status-details").await?;
        page.keyboard().press("Escape", None).await?;

        page.goto(&self.server.url(MAIN_TAB_PATH), None).await?;
        page.locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        let listed = page.locator(r#"[data-tab-name="notebook: work"]"#);
        expect(listed.clone())
            .to_have_attribute("data-unavailable", "true")
            .await
            .context("the session list keeps notebook's session as unavailable")?;
        expect(listed.locator("button"))
            .to_have_attribute("aria-label", "notebook: work, unavailable")
            .await?;
        self.screenshot(page, "session-list").await?;

        let opened = Instant::now();
        listed.locator("button").click(None).await?;
        let reason = page.locator(".terminal-connection-error");
        expect(reason.clone())
            .with_timeout(REFUSAL_SHOWN_MAX)
            .to_contain_text("notebook isn't answering. Last reached at")
            .await
            .context("the tab names notebook and when it was last reached")?;
        println!(
            "the tab named notebook {:.0?} after it opened",
            opened.elapsed()
        );
        self.screenshot(page, "tab").await?;

        self.bring_notebook_back().await?;
        expect(reason.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_count(0)
            .await
            .context("the tab attaches once notebook answers")?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        self.screenshot(page, "tab-returned").await?;

        page.locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        let other_hosts = page.locator(r#"[data-tab-name="other-hosts"] button"#);
        expect(other_hosts.clone())
            .to_have_attribute("aria-label", "Create session notebook: work-1")
            .await
            .context("the drawer offers a session on notebook while it answers")?;
        self.server.pause_streams(STREAMS_PAUSED)?;
        self.take_notebook_away().await?;
        other_hosts.click(None).await?;
        expect(page.locator(".ui-toast-error"))
            .to_have_text("notebook isn't answering, so the session wasn't created.")
            .await
            .context("a session refused on notebook names it")?;
        self.screenshot(page, "create-refused").await?;
        Ok(())
    }

    async fn in_portuguese(&self, page: &Page) -> Result<()> {
        self.server.authorize(page).await?;
        page.goto(&self.server.url(HOME_PATH), None).await?;
        expect(page.locator(r#"[data-testid="connection-status"]"#))
            .to_have_attribute("aria-label", "notebook não está respondendo")
            .await
            .context("the status mark names notebook in Portuguese")?;
        self.screenshot(page, "status-mark-pt-br").await?;
        page.goto(&self.server.url(NOTEBOOK_TAB_PATH), None).await?;
        expect(page.locator(".terminal-connection-error"))
            .with_timeout(LISTING_WAIT_MAX)
            .to_contain_text("notebook não está respondendo. Último contato às")
            .await
            .context("the tab names notebook in Portuguese")?;
        self.screenshot(page, "tab-pt-br").await
    }

    async fn take_notebook_away(&self) -> Result<()> {
        fs::write(&self.away, "")?;
        self.refresh().await?;
        self.wait_for_notebook(|listing| matches!(listing, Listing::Unreachable(_)))
            .await
            .context("the server holds notebook as unreachable")
    }

    async fn bring_notebook_back(&self) -> Result<()> {
        fs::remove_file(&self.away)?;
        self.refresh().await
    }

    async fn refresh(&self) -> Result<()> {
        self.server
            .client()
            .await?
            .terminal_sessions()
            .refresh_remote_hosts(request(RefreshRemoteHostsRequest {}))
            .await?;
        Ok(())
    }

    async fn wait_for_notebook(&self, accepts: impl Fn(&Listing) -> bool) -> Result<()> {
        let client = self.server.client().await?;
        let deadline = Instant::now() + LISTING_WAIT_MAX;
        loop {
            let hosts = client
                .terminal_sessions()
                .list_terminal_sessions(request(ListTerminalSessionsRequest {}))
                .await?
                .into_inner()
                .remote_hosts;
            if hosts
                .iter()
                .any(|host| host.host == "notebook" && host.listing.as_ref().is_some_and(&accepts))
            {
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "notebook stayed {hosts:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn screenshot(&self, page: &Page, name: &str) -> Result<()> {
        // Lets drawers and dialogs finish opening, so the picture shows them at rest.
        tokio::time::sleep(SETTLE).await;
        page.screenshot_to_file(&self.artifacts.join(format!("{name}.png")), None)
            .await?;
        Ok(())
    }

    async fn keep_failure(&self, page: &Page, failed: bool, locale: &str) {
        if !failed {
            return;
        }
        let _ = page
            .screenshot_to_file(&self.artifacts.join(format!("failure-{locale}.png")), None)
            .await;
        if let Ok(tree) = page.aria_snapshot(None).await {
            let _ = fs::write(
                self.artifacts
                    .join(format!("failure-{locale}-accessibility.yaml")),
                tree,
            );
        }
    }
}
