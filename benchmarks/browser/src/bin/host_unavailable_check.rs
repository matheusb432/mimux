//! Checks, in headless Chromium at phone size, what the phone app says about a configured host
//! that is not answering, for each reason the serving box can tell: an isolated server whose
//! project `work` runs in a private tmux and whose configured host `notebook` answers through a
//! stand-in `ssh`, with a stand-in `tailscale` that reports `notebook`'s machine online or gone.
//!
//! With `notebook` asleep, as Tailscale reports while its `ssh` times out, the status mark says
//! it has been asleep or off since a time and its details say when it was last reached; the
//! project's session list keeps `notebook`'s session, dimmed and marked unavailable; opening it
//! says on the tab within a second that `notebook` is asleep; Connections says the same of the
//! host. Once `notebook` answers again the tab attaches on its own, also when the server refused it
//! from a record of `notebook` asleep after `notebook` answered again, and when one attempt
//! failed while the server otherwise listed `notebook` as answering; in each the app hears the
//! server hold `notebook` as not answering before it lists it answering again. A refusal whose
//! outage the app never heard of is left to the unit tests of `terminals_on_hosts_that_answer` in
//! mimux-browser. With `notebook` up but its Mimux stopped, and with its `ssh` timing out while
//! Tailscale holds it online, the mark and the tab say so. A session started on `notebook` after
//! the server saw it go, before the app heard, fails with a message saying why. With `notebook`
//! asleep and then the server itself silent, the mark says the computers stopped answering, naming
//! what each was last seen doing, instead of blaming the phone's network. Each runs in English and
//! in Brazilian Portuguese.
//!
//! `just e2e-host-unavailable` builds the debug application and runs it; it writes a screenshot of
//! each state, and on failure the page's accessibility tree and the server log, under the
//! directory its first argument names, `.artifacts/host-unavailable-check/` by default.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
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
    pb::{
        self, ListTerminalSessionsRequest, RefreshRemoteHostsRequest, remote_host_sessions::Listing,
    },
    terminal::{
        TerminalData, TerminalReconnectPolicy, TerminalServerFrame, TerminalStreamState,
        encode_terminal_server_frame,
    },
};
use playwright_rs::{expect, protocol::Page};

/// The home screen, whose app bar shows the connection status while no tab is open.
const HOME_PATH: &str = "/";
/// The settings screen, whose app bar shows the connection status.
const SETTINGS_PATH: &str = "/settings";
const CONNECTIONS_PATH: &str = "/settings/connections";
const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
const NOTEBOOK_TAB_PATH: &str = "/workspaces/projects/wrk/notebook:1/terminal";
/// The tab's reason must show this soon after it opens, well inside `ssh`'s 10 s connect timeout.
const REFUSAL_SHOWN_MAX: Duration = Duration::from_millis(1_500);
/// Covers a requested listing of the host and the app hearing of it.
const LISTING_WAIT_MAX: Duration = Duration::from_secs(20);
/// Covers the app's checks of a box that stopped answering, until it holds every box as silent.
const SILENCE_NOTICED_MAX: Duration = Duration::from_secs(90);
const SETTLE: Duration = Duration::from_millis(600);
/// Holds the app's streams, which carry host listings, while the server notices the host go.
const STREAMS_PAUSED: Duration = Duration::from_secs(15);
/// Shortens the server's Tailscale polls and listings, so a change of `notebook`'s state shows
/// within seconds.
const SERVER_TIMER_DIVISOR: &str = "10";

/// Answers as `notebook`'s Mimux does over `ssh`, its configuration naming the machine
/// `notebook-node`. While `notebook-away` exists beside it, it fails as `ssh` does when the host
/// does not answer; while `notebook-stopped` does, as the host's Mimux does when its server is
/// not running. Once `notebook-relay-fails-once` exists, the next relay fails as `ssh` does when
/// the host does not answer, and removes it.
const NOTEBOOK_SSH: &str = r#"#!/bin/sh
directory="$(dirname "$0")"
if [ "$1" = -G ]; then printf 'hostname notebook-node\n'; exit 0; fi
for argument in "$@"; do remote="$argument"; done
if test -f "$directory/notebook-away"; then
  echo 'ssh: connect to host notebook port 22: Connection timed out' >&2
  exit 255
fi
if test -f "$directory/notebook-stopped"; then
  echo 'mimux: the server is not running' >&2
  exit 5
fi
case "$remote" in
  *"'terminal' 'list' '--json'"*) printf '["work"]' ;;
  *"'terminal' 'panes' '--json'"*)
    printf '[{"session_name":"work","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]}]' ;;
  *"'terminal' 'activity' 'watch'"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  *"'terminal' 'relay'"*)
    if rm "$directory/notebook-relay-fails-once" 2>/dev/null; then
      echo 'ssh: connect to host notebook port 22: Connection timed out' >&2
      exit 255
    fi
    cat "$directory/notebook-relay-frames"; cat > /dev/null ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

/// Answers `tailscale status --json` with `tailscale-status.json` beside it.
const TAILSCALE: &str = r#"#!/bin/sh
[ "$*" = 'status --json' ] || exit 64
cat "$(dirname "$0")/tailscale-status.json"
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

    run_with_server(&artifacts, &ENGLISH).await?;
    run_with_server(&artifacts, &BRAZILIAN_PORTUGUESE).await?;
    println!(
        "the app said why notebook was away in each state and attached it once it answered, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// The language the browser asks the app for, with what the app says in it; each runs against a
/// server of its own, since a pairing cookie serves one browser context.
struct Words {
    /// Names the screenshots; empty for English.
    suffix: &'static str,
    browser_locale: Option<&'static str>,
    asleep: &'static str,
    last_reached: &'static str,
    details_last_reached: &'static str,
    unavailable_session: &'static str,
    mimux_stopped: &'static str,
    network_unreachable: &'static str,
    create_session: &'static str,
    create_refused: &'static str,
    went_away: &'static str,
    went_away_host: &'static str,
}

const ENGLISH: Words = Words {
    suffix: "",
    browser_locale: None,
    asleep: "notebook has been asleep or off since ",
    last_reached: "Last reached at",
    details_last_reached: "notebook was last reached at",
    unavailable_session: "notebook: work, unavailable",
    mimux_stopped: "notebook is on, but its Mimux isn't answering",
    network_unreachable: "notebook can't be reached over the network",
    create_session: "Create session notebook: work-1",
    create_refused: "notebook can't be reached over the network, so the session wasn't created.",
    went_away: "Your computers stopped answering",
    went_away_host: "notebook asleep or off since ",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br",
    browser_locale: Some("pt-BR"),
    asleep: "notebook está em suspensão ou desligado desde ",
    last_reached: "Último contato às",
    details_last_reached: "O último contato com notebook foi às",
    unavailable_session: "notebook: work, indisponível",
    mimux_stopped: "notebook está ligado, mas o Mimux dele não responde",
    network_unreachable: "notebook não pode ser alcançado pela rede",
    create_session: "Criar sessão notebook: work-1",
    create_refused: "notebook não pode ser alcançado pela rede, então a sessão não foi criada.",
    went_away: "Seus computadores pararam de responder",
    went_away_host: "notebook em suspensão ou desligado desde ",
};

async fn run_with_server(artifacts: &Path, words: &Words) -> Result<()> {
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
    options.arguments = vec![
        "--remote-host-timer-divisor".to_owned(),
        SERVER_TIMER_DIVISOR.to_owned(),
    ];
    options.log_path = Some(artifacts.join(format!("server{}.log", words.suffix)));
    let server = app::start(options).await?;
    let check = Check {
        server: &server,
        executables: &executables,
        artifacts,
        words,
    };
    let outcome = check.run().await;
    check.resume_server();
    drop(server);
    drop(fixture);
    outcome
}

fn write_notebook(executables: &Path) -> Result<()> {
    for (name, script) in [("ssh", NOTEBOOK_SSH), ("tailscale", TAILSCALE)] {
        let path = executables.join(name);
        fs::write(&path, script)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    }
    report_tailnet(executables, true)?;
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

/// Makes the stand-in `tailscale` report `notebook-node` online, or gone since now.
fn report_tailnet(executables: &Path, online: bool) -> Result<()> {
    let last_seen = if online {
        "0001-01-01T00:00:00Z".to_owned()
    } else {
        jiff::Timestamp::now().to_string()
    };
    let status = format!(
        r#"{{"BackendState": "Running", "Self": {{"HostName": "benchmark-host", "Online": true}},
  "Peer": {{"nodekey:notebook": {{"HostName": "notebook-node",
    "DNSName": "notebook-node.example-tailnet.ts.net.", "TailscaleIPs": ["100.64.0.9"],
    "Online": {online}, "LastSeen": "{last_seen}", "CurAddr": ""}}}}}}"#
    );
    let path = executables.join("tailscale-status.json");
    fs::write(path.with_extension("next"), status)?;
    fs::rename(path.with_extension("next"), path)?;
    Ok(())
}

/// A state of `notebook` the check puts it in.
#[derive(Clone, Copy, Debug)]
enum Notebook {
    Answering,
    /// Gone from the tailnet, its `ssh` timing out.
    Asleep,
    /// Up, its Mimux's server stopped.
    MimuxStopped,
    /// Online on the tailnet, its `ssh` timing out.
    NetworkUnreachable,
}

struct Check<'run> {
    server: &'run ServerProcess,
    executables: &'run Path,
    artifacts: &'run Path,
    words: &'run Words,
}

impl Check<'_> {
    async fn run(&self) -> Result<()> {
        self.wait_for_notebook(|host| matches!(host.listing, Some(Listing::Running(_))))
            .await
            .context("notebook answers before it goes away")?;
        self.put_notebook(Notebook::Asleep).await?;
        let session = match self.words.browser_locale {
            None => browser::open().await?,
            Some(locale) => browser::open_with(|options| options.locale(locale.to_owned())).await?,
        };
        let outcome = self.on_the_phone(&session.page).await;
        self.keep_failure(&session.page, outcome.is_err()).await;
        session.close().await?;
        outcome
    }

    async fn on_the_phone(&self, page: &Page) -> Result<()> {
        self.server.authorize(page).await?;
        self.while_asleep(page).await?;
        self.once_refused_from_a_stale_record(page).await?;
        self.after_one_failed_attempt(page).await?;
        self.while_reachable_or_not(page).await?;
        self.once_nothing_answers(page).await
    }

    /// Checks what each screen says of `notebook` asleep, and that its tab returns once it answers.
    async fn while_asleep(&self, page: &Page) -> Result<()> {
        let words = self.words;
        page.goto(&self.server.url(HOME_PATH), None).await?;
        let mark = page.locator(r#"[data-testid="connection-status"]"#);
        expect(mark.clone())
            .to_have_attribute("data-state", "host-unavailable")
            .await
            .context("the status mark reports notebook")?;
        let label = mark.get_attribute("aria-label").await?.unwrap_or_default();
        ensure!(
            label.starts_with(words.asleep),
            "the status mark says {label:?} of a sleeping notebook"
        );
        self.screenshot(page, "asleep-status-mark").await?;
        mark.click(None).await?;
        expect(page.locator(".connection-status-details .connection-description"))
            .to_contain_text(words.details_last_reached)
            .await
            .context("the status details say when notebook was last reached")?;
        self.screenshot(page, "asleep-status-details").await?;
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
            .to_have_attribute("aria-label", words.unavailable_session)
            .await?;
        self.screenshot(page, "asleep-session-list").await?;

        let opened = Instant::now();
        listed.locator("button").click(None).await?;
        let reason = page.locator(".terminal-connection-error");
        expect(reason.clone())
            .with_timeout(REFUSAL_SHOWN_MAX)
            .to_contain_text(words.asleep)
            .await
            .context("the tab says notebook is asleep")?;
        println!(
            "the tab said notebook was asleep {:.0?} after it opened",
            opened.elapsed()
        );
        expect(reason.clone())
            .not()
            .to_contain_text(words.last_reached)
            .await
            .context("a sleep's start dates the outage without the last contact beside it")?;
        self.screenshot(page, "asleep-tab").await?;

        self.put_notebook(Notebook::Answering).await?;
        expect(reason.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_count(0)
            .await
            .context("the tab attaches once notebook answers")?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        self.screenshot(page, "tab-returned").await
    }

    /// Checks that a tab the server refuses from a record of `notebook` asleep, though `notebook`
    /// answers again, attaches on its own: the refusal has the server try `notebook`, and the app
    /// retries the tab once the server lists it answering.
    async fn once_refused_from_a_stale_record(&self, page: &Page) -> Result<()> {
        self.put_notebook(Notebook::Asleep).await?;
        // Tailscale still holds the machine as gone, so the server keeps its record without
        // trying `ssh`, which answers again.
        fs::remove_file(self.executables.join("notebook-away"))?;
        let opened = Instant::now();
        page.reload(None).await?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        expect(page.locator(".terminal-connection-error"))
            .to_have_count(0)
            .await
            .context("the tab refused from a stale record attaches without a retry")?;
        println!(
            "a tab refused from a stale record attached on its own {:.1?} after it opened",
            opened.elapsed()
        );
        self.screenshot(page, "stale-refusal-returned").await?;
        self.put_notebook(Notebook::Answering).await
    }

    /// Checks that a tab whose one attempt `notebook` did not answer, while the server otherwise
    /// lists it answering, attaches again on its own once the server, which that attempt had hold
    /// `notebook` as not answering, lists it answering again.
    async fn after_one_failed_attempt(&self, page: &Page) -> Result<()> {
        fs::write(self.executables.join("notebook-relay-fails-once"), "")?;
        let opened = Instant::now();
        page.reload(None).await?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        expect(page.locator(".terminal-connection-error"))
            .to_have_count(0)
            .await
            .context("the tab whose attempt failed once attaches without a retry")?;
        ensure!(
            !self.executables.join("notebook-relay-fails-once").exists(),
            "the tab attached without the attempt that fails"
        );
        println!(
            "a tab whose attempt failed once attached on its own {:.1?} after it opened",
            opened.elapsed()
        );
        self.screenshot(page, "failed-attempt-returned").await
    }

    /// Checks what a refused creation, the tab, and the mark say of `notebook` cut off from the
    /// network, and what the mark says of it with its Mimux stopped.
    async fn while_reachable_or_not(&self, page: &Page) -> Result<()> {
        let words = self.words;
        page.locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        let other_hosts = page.locator(r#"[data-tab-name="other-hosts"] button"#);
        expect(other_hosts.clone())
            .to_have_attribute("aria-label", words.create_session)
            .await
            .context("the drawer offers a session on notebook while it answers")?;
        self.server.pause_streams(STREAMS_PAUSED)?;
        let paused = Instant::now();
        self.put_notebook(Notebook::NetworkUnreachable).await?;
        other_hosts.click(None).await?;
        expect(page.locator(".ui-toast-error"))
            .to_have_text(words.create_refused)
            .await
            .context("a session refused on notebook says why")?;
        self.screenshot(page, "create-refused").await?;
        tokio::time::sleep(STREAMS_PAUSED.saturating_sub(paused.elapsed()) + SETTLE).await;

        page.goto(&self.server.url(NOTEBOOK_TAB_PATH), None).await?;
        expect(page.locator(".terminal-connection-error"))
            .with_timeout(LISTING_WAIT_MAX)
            .to_contain_text(&format!(
                "{}. {}",
                words.network_unreachable, words.last_reached
            ))
            .await
            .context("the tab says notebook cannot be reached over the network")?;
        self.screenshot(page, "network-tab").await?;
        self.expect_mark(page, words.network_unreachable, "network-status-mark")
            .await?;

        self.put_notebook(Notebook::MimuxStopped).await?;
        self.expect_mark(page, words.mimux_stopped, "mimux-status-mark")
            .await
    }

    /// Checks what Connections says of `notebook` asleep, then what the mark says once the server
    /// itself goes silent.
    async fn once_nothing_answers(&self, page: &Page) -> Result<()> {
        let words = self.words;
        let mark = page.locator(r#"[data-testid="connection-status"]"#);
        self.put_notebook(Notebook::Asleep).await?;
        page.goto(&self.server.url(CONNECTIONS_PATH), None).await?;
        expect(page.locator(".connection-remote-host"))
            .to_contain_text(words.asleep)
            .await
            .context("Connections says notebook is asleep")?;
        expect(page.locator(".connection-remote-host"))
            .not()
            .to_contain_text(words.last_reached)
            .await
            .context(
                "Connections dates the sleep without repeating the time as the last contact",
            )?;
        self.screenshot(page, "asleep-connections").await?;

        page.goto(&self.server.url(SETTINGS_PATH), None).await?;
        expect(mark.clone())
            .to_have_attribute("data-state", "host-unavailable")
            .await?;
        self.suspend_server();
        expect(mark.clone())
            .with_timeout(SILENCE_NOTICED_MAX)
            .to_have_attribute("data-state", "computers-went-away")
            .await
            .context("with no box answering after notebook slept, the mark says they went away")?;
        let label = mark.get_attribute("aria-label").await?.unwrap_or_default();
        ensure!(
            label.starts_with(&format!("{} · {}", words.went_away, words.went_away_host)),
            "the status mark says {label:?} once no box answers"
        );
        self.screenshot(page, "went-away-status-mark").await?;
        mark.click(None).await?;
        expect(page.locator(".connection-status-details .connection-description"))
            .to_contain_text(words.went_away_host)
            .await?;
        self.screenshot(page, "went-away-status-details").await
    }

    /// Goes to settings and waits for the status mark to say `label`.
    async fn expect_mark(&self, page: &Page, label: &str, screenshot: &str) -> Result<()> {
        page.goto(&self.server.url(SETTINGS_PATH), None).await?;
        expect(page.locator(r#"[data-testid="connection-status"]"#))
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_attribute("aria-label", label)
            .await
            .with_context(|| format!("the status mark says {label:?}"))?;
        self.screenshot(page, screenshot).await
    }

    async fn put_notebook(&self, state: Notebook) -> Result<()> {
        let (away, stopped, online, cause) = match state {
            Notebook::Answering => (false, false, true, None),
            Notebook::Asleep => (
                true,
                false,
                false,
                Some(pb::RemoteHostUnavailableCause::AsleepOrOff),
            ),
            Notebook::MimuxStopped => (
                false,
                true,
                true,
                Some(pb::RemoteHostUnavailableCause::MimuxNotAnswering),
            ),
            Notebook::NetworkUnreachable => (
                true,
                false,
                true,
                Some(pb::RemoteHostUnavailableCause::NetworkUnreachable),
            ),
        };
        for (name, present) in [("notebook-away", away), ("notebook-stopped", stopped)] {
            let path = self.executables.join(name);
            if present {
                fs::write(&path, "")?;
            } else if path.exists() {
                fs::remove_file(&path)?;
            }
        }
        report_tailnet(self.executables, online)?;
        self.refresh().await?;
        self.wait_for_notebook(|host| match cause {
            None => matches!(host.listing, Some(Listing::Running(_))),
            Some(cause) => {
                matches!(host.listing, Some(Listing::Unreachable(_)))
                    && host
                        .unavailability
                        .as_ref()
                        .is_some_and(|unavailability| unavailability.cause() == cause)
            }
        })
        .await
        .with_context(|| format!("the server holds notebook as {state:?}"))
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

    async fn wait_for_notebook(
        &self,
        accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
    ) -> Result<()> {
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
                .any(|host| host.host == "notebook" && accepts(host))
            {
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "notebook stayed {hosts:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Freezes the server, which then answers nothing, as a box that went to sleep.
    fn suspend_server(&self) {
        self.signal_server("-STOP");
    }

    fn resume_server(&self) {
        self.signal_server("-CONT");
    }

    fn signal_server(&self, signal: &str) {
        if let Some(pid) = self.server.pid() {
            let _ = Command::new("kill")
                .args([signal, &pid.to_string()])
                .status();
        }
    }

    async fn screenshot(&self, page: &Page, name: &str) -> Result<()> {
        // Lets drawers and dialogs finish opening, so the picture shows them at rest.
        tokio::time::sleep(SETTLE).await;
        page.screenshot_to_file(
            &self
                .artifacts
                .join(format!("{name}{}.png", self.words.suffix)),
            None,
        )
        .await?;
        Ok(())
    }

    async fn keep_failure(&self, page: &Page, failed: bool) {
        if !failed {
            return;
        }
        let suffix = self.words.suffix;
        let _ = page
            .screenshot_to_file(&self.artifacts.join(format!("failure{suffix}.png")), None)
            .await;
        if let Ok(tree) = page.aria_snapshot(None).await {
            let _ = fs::write(
                self.artifacts
                    .join(format!("failure{suffix}-accessibility.yaml")),
                tree,
            );
        }
    }
}
