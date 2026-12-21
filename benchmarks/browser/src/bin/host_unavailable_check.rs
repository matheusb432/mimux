//! Checks, in headless Chromium at phone size, what the phone app says about a configured host
//! that is not answering, for each reason the serving box can tell: an isolated server whose
//! project `work` runs in a private tmux and whose configured host `notebook` answers through a
//! stand-in `ssh`, with a stand-in `tailscale` that reports `notebook`'s machine online or gone.
//! `notebook` runs the session `work` of `work`, the profile's project, and the session `notes` of
//! the project `notes`, which is outside the profile.
//!
//! With tabs open on `notebook` and `notebook` asleep, as Tailscale reports while its `ssh` times
//! out, relaunching the app on its saved `notebook` tab lands on the project's session on this box;
//! the rail tucks `notebook`'s tabs behind one mark that counts them, with no tab of `notebook`
//! left failing in the rail, and the project's chips end with `notebook`'s mark; the mark's sheet
//! says `notebook` is asleep or off and lists its tabs, and its Check again says `notebook` still
//! does not answer; opening a tab from the sheet shows the away panel instead of a refusal, whose
//! Check again says the same. The status mark says `notebook` has been asleep or off since a time
//! and its details say when it was last reached and offer to wake it; Connections says the same of
//! the host. The server's networks are a stand-in file that puts it on `notebook`'s home network
//! over loopback, so the away panel's Wake sends the packet there and says it is waking
//! `notebook`. Once `notebook` answers again its tabs return to their places in the rail, the mark
//! leaves, and the shown tab attaches in place. With the file naming another network, Wake in
//! Computers says this box is not on `notebook`'s home network. A shown tab whose host goes to
//! sleep while the user gives it no input gives way to the project's session on this box. A tab
//! opened from the sheet that the server refused from a record of `notebook` asleep after
//! `notebook` answered again attaches on its own, and so does a tab when one attempt failed while
//! the server otherwise listed `notebook` as answering; in each the app hears the server hold
//! `notebook` as not answering before it lists it answering again. A refusal whose outage the app
//! never heard of is left to the unit tests of `terminals_on_hosts_that_answer` in mimux-browser.
//! With `notebook` up but its Mimux stopped, and with its `ssh` timing out while Tailscale holds it
//! online, the mark and the tab say so in place, without tucking the tab away. A session started on
//! `notebook` after the server saw it go, before the app heard, fails with a message saying why,
//! and so does deleting one of its sessions then.
//! With `notebook` asleep and then the server itself silent, the mark says the computers stopped
//! answering, naming what each was last seen doing, instead of blaming the phone's network, and its
//! computer list and the one reached from Connections link to the relay page when a secure
//! session cannot start. A second server whose configuration names no
//! wake relay goes silent too, and neither its details nor Connections link to one. A tab whose
//! project session runs nowhere starts it without asking: here it attaches; on `notebook`, whose
//! Mimux has no checkout of `work`, the tab says so; and where `notebook`'s Mimux fails without
//! saying why, the tab says the session wasn't created and tries again only on Retry; no dialog
//! asks first. A tab `notebook` refused while its Mimux was stopped tries again on its own once
//! `notebook` answers without the tab's session, and says why the session it then starts there
//! did not start. Each runs in English and in Brazilian Portuguese.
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
    app::{self, ServerOptions, ServerProcess, TrackedProjectSeed},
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
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, Locator, Page},
};

/// The home screen, whose app bar shows the connection status while no tab is open.
const HOME_PATH: &str = "/";
/// The settings screen, whose app bar shows the connection status.
const SETTINGS_PATH: &str = "/settings";
const CONNECTIONS_PATH: &str = "/settings/connections";
const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
/// The URL of `work`'s session on this box, which the app may name by the box.
const MAIN_TAB_URL: &str = r"/workspaces/projects/wrk/(benchmark-host:)?1/terminal$";
const NOTEBOOK_TAB_PATH: &str = "/workspaces/projects/wrk/notebook:1/terminal";
/// `notebook`'s session of the project `notes`, outside the profile, whose rail tab it alone opens.
const NOTEBOOK_NOTES_PATH: &str = "/workspaces/projects/nts/notebook:1/terminal";
/// `work-2`, which runs on no box until a tab of it shows.
const MISSING_TAB_PATH: &str = "/workspaces/projects/wrk/3/terminal";
/// `notebook`'s `work-2`, which `notebook`'s Mimux refuses to start without a checkout of `work`.
const NOTEBOOK_NO_CHECKOUT_TAB_PATH: &str = "/workspaces/projects/wrk/notebook:3/terminal";
/// `notebook`'s `notes-1`, which `notebook`'s Mimux fails to start without saying why.
const NOTEBOOK_MISSING_TAB_PATH: &str = "/workspaces/projects/nts/notebook:2/terminal";
/// The rail tab of the project `notes`, named by the session it would start on this box.
const NOTES_RAIL_TAB: &str = "benchmark-host: notes";
const RAIL: &str = r#"[data-testid="terminal-tabs"] > .ui-tab-rail-scrolling"#;
const SHELF_MARK: &str = r#"[data-testid="host-shelf-mark"][data-host="notebook"]"#;
const SHELF_SHEET: &str = r#"[data-testid="host-shelf-sheet"]"#;
const AWAY_PANEL: &str = r#"[data-testid="terminal-host-away"]"#;
const STATUS_MARK: &str = r#"[data-testid="connection-status"]"#;
const STATUS_DETAILS: &str = ".connection-status-details";
const WORKSPACE_BOXES: &str = r#"[data-testid="workspace-boxes"]"#;
const HOME_PHONE_LINK: &str = r#"[data-testid="home-phone-link"]"#;
const HOME_PHONE: &str = r#"[data-testid="home-phone"]"#;
const HOME_PHONE_RELAY_PAGE: &str = r#"[data-testid="home-phone-relay-page"]"#;
/// Where the app shows the home phone's computers.
const HOME_PHONE_PATH: &str = "/home-phone";
/// The wake relay the first server's configuration names, on a domain that resolves nowhere.
const WAKE_RELAY: &str = "http://home-phone.invalid:7979/";
/// The app's `--spacing-touch-target` at the browser's default root font size.
const TOUCH_TARGET_PX: f64 = 44.0;
/// The tab's reason must show this soon after it opens, well inside `ssh`'s 10 s connect timeout.
const REFUSAL_SHOWN_MAX: Duration = Duration::from_millis(1_500);
/// Covers a requested listing of the host and the app hearing of it.
const LISTING_WAIT_MAX: Duration = Duration::from_secs(20);
/// Covers the wait for a remote host to answer in the terminal sheet and Connections.
const HOST_CHECK_WAIT_MAX: Duration = Duration::from_secs(20);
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
/// the host refuses the connection, which the server tells from a host asleep or off whatever it
/// last heard of the machine, and removes it. While `notebook-lost-work` exists, it runs `notes`
/// alone, as after `work` ended there.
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
if test -f "$directory/notebook-lost-work"; then
  case "$remote" in
    *"'terminal' 'list' '--json'"*) printf '["notes"]'; exit 0 ;;
    *"'terminal' 'panes' '--json'"*)
      printf '[{"session_name":"notes","panes":[{"pane_id":"%%2","active":true,"foreground_command":"zsh","title":null}]}]'
      exit 0 ;;
  esac
fi
case "$remote" in
  *"'terminal' 'list' '--json'"*) printf '["work","notes"]' ;;
  *"'terminal' 'panes' '--json'"*)
    printf '[{"session_name":"work","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]},{"session_name":"notes","panes":[{"pane_id":"%%2","active":true,"foreground_command":"zsh","title":null}]}]' ;;
  *"'terminal' 'activity' 'watch'"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  *"'project' 'sessions' 'WRK'"*)
    echo 'mimux: project WRK has no checkout at /home/notebook/projects/work on notebook' >&2
    exit 6 ;;
  *"'project' 'sessions'"*)
    echo "$remote" >> "$directory/notebook-creations"
    echo 'mimux: project terminal sessions could not be created' >&2
    exit 1 ;;
  *"'terminal' 'relay'"*)
    if rm "$directory/notebook-relay-fails-once" 2>/dev/null; then
      echo 'ssh: connect to host notebook port 22: Connection refused' >&2
      exit 255
    fi
    cat "$directory/notebook-relay-frames"; cat > /dev/null ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

/// The server's networks as the stand-in file lists them: loopback, behind a gateway whose card
/// address is `notebook`'s home gateway, so wake packets stay on this machine.
const HOME_NETWORK: &str = "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:01\n";
/// The same network behind another gateway, as away from `notebook`'s home.
const OTHER_NETWORK: &str = "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:02\n";
/// The stand-in file of the server's networks, beside the stand-in executables.
const LOCAL_NETWORKS_FILE: &str = "local-networks";
/// How long Wake may wait for a button that a reread of the server's networks may have removed
/// before the click.
const WAKE_CLICK_WAIT_MAX: Duration = Duration::from_secs(2);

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

    for words in [&ENGLISH, &BRAZILIAN_PORTUGUESE] {
        run_with_server(&artifacts, words).await?;
        run_without_wake_relay(&artifacts, words).await?;
    }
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
    /// What the away panel and the shelf's sheet title a sleeping `notebook`.
    away_title: &'static str,
    /// The rail's mark for a sleeping `notebook` holding two tabs.
    shelf_mark: &'static str,
    /// The project chips' mark for a sleeping `notebook` running one of its sessions.
    chips_mark: &'static str,
    check_again: &'static str,
    still_away: &'static str,
    mimux_stopped: &'static str,
    network_unreachable: &'static str,
    create_session: &'static str,
    create_refused: &'static str,
    delete_session: &'static str,
    delete_refused: &'static str,
    /// What a tab says when its session could not be created for a reason the app does not word.
    create_failed: &'static str,
    /// What a tab says when `notebook` has no checkout of `work`.
    no_checkout: &'static str,
    went_away: &'static str,
    went_away_host: &'static str,
    wake: &'static str,
    waking: &'static str,
    wake_other_network: &'static str,
    wake_relay: &'static str,
    /// The home phone screen's link to the relay's own page.
    relay_page: &'static str,
    /// The details' button that opens Connections.
    connections: &'static str,
}

const ENGLISH: Words = Words {
    suffix: "",
    browser_locale: None,
    asleep: "notebook has been asleep or off since ",
    last_reached: "Last reached at",
    details_last_reached: "notebook was last reached at",
    away_title: "notebook is asleep or off",
    shelf_mark: "notebook, asleep or off, 2 tabs",
    chips_mark: "notebook asleep or off, 1 session",
    check_again: "Check again",
    still_away: "notebook still isn't answering.",
    mimux_stopped: "notebook is on, but its Mimux isn't answering",
    network_unreachable: "notebook can't be reached over the network",
    create_session: "Create session notebook: work-1",
    create_refused: "notebook can't be reached over the network, so the session wasn't created.",
    delete_session: "Delete session",
    delete_refused: "notebook can't be reached over the network, so the session wasn't deleted.",
    create_failed: "The terminal couldn't start. Run mimux doctor on your computer, then try again.",
    no_checkout: "notebook has no checkout of work, so the session wasn't created.",
    went_away: "Your computers stopped answering",
    went_away_host: "notebook asleep or off since ",
    wake: "Wake notebook",
    waking: "Waking notebook… usually about 30 s",
    wake_other_network: "benchmark-host isn't on notebook's home network, so it can't wake it.",
    wake_relay: "Computers",
    relay_page: "Open the home phone's page",
    connections: "Connections",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br",
    browser_locale: Some("pt-BR"),
    asleep: "notebook está em suspensão ou desligado desde ",
    last_reached: "Último contato às",
    details_last_reached: "O último contato com notebook foi às",
    away_title: "notebook está em suspensão ou desligado",
    shelf_mark: "notebook, em suspensão ou desligado, 2 abas",
    chips_mark: "notebook em suspensão ou desligado, 1 sessão",
    check_again: "Verificar novamente",
    still_away: "notebook ainda não responde.",
    mimux_stopped: "notebook está ligado, mas o Mimux dele não responde",
    network_unreachable: "notebook não pode ser alcançado pela rede",
    create_session: "Criar sessão notebook: work-1",
    create_refused: "notebook não pode ser alcançado pela rede, então a sessão não foi criada.",
    delete_session: "Excluir sessão",
    delete_refused: "notebook não pode ser alcançado pela rede, então a sessão não foi excluída.",
    create_failed: "Não foi possível iniciar o terminal. Execute mimux doctor no computador e tente de novo.",
    no_checkout: "notebook não tem uma cópia local de work, então a sessão não foi criada.",
    went_away: "Seus computadores pararam de responder",
    went_away_host: "notebook em suspensão ou desligado desde ",
    wake: "Acordar notebook",
    waking: "Acordando notebook… costuma levar uns 30 s",
    wake_other_network: "benchmark-host não está na rede de casa de notebook, então não consegue acordá-lo.",
    wake_relay: "Computadores",
    relay_page: "Abrir a página do celular de casa",
    connections: "Conexões",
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
    let notes = fixture
        .project_directory()
        .parent()
        .context("the project folder sits in the fixture's home")?
        .join("notes");
    fs::create_dir_all(&notes)?;
    options
        .projects
        .push(TrackedProjectSeed::new(&notes, "NTS", "notes", "notes"));
    options.config = Some(format!(
        "hosts = [\"notebook\"]\n\
         wake = {{ notebook = {{ mac = \"02:00:00:00:00:aa\", home_gateway_mac = \"02:00:00:00:00:01\" }} }}\n\
         wake_relay = \"{WAKE_RELAY}\"\n"
    ));
    options.stream_network = true;
    options.arguments = vec![
        "--remote-host-timer-divisor".to_owned(),
        SERVER_TIMER_DIVISOR.to_owned(),
        "--local-networks-file".to_owned(),
        executables.join(LOCAL_NETWORKS_FILE).display().to_string(),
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
    fs::write(executables.join(LOCAL_NETWORKS_FILE), HOME_NETWORK)?;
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

/// The names of the tabs the rail shows, in its order.
async fn rail_tab_names(page: &Page) -> Result<Vec<String>> {
    let tabs = page.locator(format!("{RAIL} > .ui-tab-rail-item"));
    expect(tabs.first()).to_be_visible().await?;
    let mut names = Vec::new();
    for tab in tabs.all().await? {
        names.push(
            tab.get_attribute("data-tab-name")
                .await?
                .unwrap_or_default(),
        );
    }
    Ok(names)
}

/// Holds a finger on `target` past the app's long press, without moving or lifting it early.
async fn press_and_hold(target: &Locator) -> Result<()> {
    const LONG_PRESS_HELD: Duration = Duration::from_millis(800);
    target.scroll_into_view_if_needed().await?;
    let bounds = target
        .bounding_box()
        .await?
        .context("the held control has no layout")?;
    let pointer = |buttons: i32| {
        serde_json::json!({
            "bubbles": true,
            "cancelable": true,
            "pointerId": 1,
            "isPrimary": true,
            "button": 0,
            "buttons": buttons,
            "pointerType": "touch",
            "clientX": bounds.x + bounds.width / 2.0,
            "clientY": bounds.y + bounds.height / 2.0,
        })
    };
    target
        .dispatch_event("pointerdown", Some(pointer(1)))
        .await?;
    tokio::time::sleep(LONG_PRESS_HELD).await;
    target.dispatch_event("pointerup", Some(pointer(0))).await?;
    Ok(())
}

/// Checks that `control` is at least as tall as the app's touch target.
async fn expect_touch_target(control: &Locator, what: &str) -> Result<()> {
    expect(control.clone()).to_be_visible().await?;
    // Lets an opening sheet finish scaling in, which shrinks its rows until it rests.
    tokio::time::sleep(SETTLE).await;
    let height = control
        .bounding_box()
        .await?
        .with_context(|| format!("{what} has no layout"))?
        .height;
    ensure!(
        height >= TOUCH_TARGET_PX,
        "{what} is {height}px tall, under the {TOUCH_TARGET_PX}px touch target"
    );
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
        self.once_back_without_the_tabs_session(page).await?;
        self.opening_missing_sessions(page).await?;
        self.once_nothing_answers(page).await
    }

    /// Opens `notebook`'s tabs while it answers, then checks where the app lands, what the rail,
    /// chips, sheet, away panel, and each screen say of `notebook` asleep, and that its tabs
    /// return to their places once it answers.
    async fn while_asleep(&self, page: &Page) -> Result<()> {
        // The tab of `notes` stays open for this page's life only, since it is outside the profile.
        for path in [MAIN_TAB_PATH, NOTEBOOK_TAB_PATH, NOTEBOOK_NOTES_PATH] {
            page.goto(&self.server.url(path), None).await?;
            // The tmux status line of `work` here, or what `notebook`'s relay prints.
            let output = if path == MAIN_TAB_PATH {
                "[work]"
            } else {
                "notebook answers again"
            };
            expect(terminal::rows(page))
                .with_timeout(LISTING_WAIT_MAX)
                .to_contain_text(output)
                .await
                .with_context(|| format!("{path} attaches while notebook answers"))?;
        }
        let saved_rail = rail_tab_names(page).await?;
        ensure!(
            saved_rail.iter().any(|name| name == NOTES_RAIL_TAB),
            "the rail holds the tab of notes while notebook answers: {saved_rail:?}"
        );

        self.relaunch_while_asleep(page, &saved_rail).await?;
        self.expect_asleep_status(page).await?;
        self.open_the_shelf(page).await?;
        self.open_from_the_shelf_until_woken(page, &saved_rail)
            .await
    }

    /// Relaunches the app on its saved `notebook` tab with `notebook` asleep, and checks that it
    /// lands on the project's session here and what the rail shows.
    async fn relaunch_while_asleep(&self, page: &Page, saved_rail: &[String]) -> Result<()> {
        let words = self.words;
        page.goto("about:blank", None).await?;
        self.put_notebook(Notebook::Asleep).await?;
        page.goto(&self.server.url(HOME_PATH), None).await?;
        expect_page(page)
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_url_regex(MAIN_TAB_URL)
            .await
            .context("relaunching on notebook's saved tab lands on the tab of work here")?;
        println!("relaunched onto {}", page.url());
        let mark = page.locator(SHELF_MARK);
        expect(mark.clone())
            .to_have_attribute("aria-label", words.shelf_mark)
            .await
            .context("the rail marks notebook with the count of its tabs")?;
        expect(mark.locator(".host-shelf-mark-count"))
            .to_have_text("2")
            .await?;
        expect(page.locator(format!(".ui-tab-rail-trailing {SHELF_MARK}")))
            .to_have_count(1)
            .await
            .context(
                "the mark sits at the rail's end beside the gear, outside its scrolling tabs",
            )?;
        expect(page.locator(AWAY_PANEL)).to_have_count(0).await?;
        expect(page.locator(".terminal-connection-error"))
            .to_have_count(0)
            .await?;
        let asleep_rail = rail_tab_names(page).await?;
        ensure!(
            asleep_rail
                == saved_rail
                    .iter()
                    .filter(|name| *name != NOTES_RAIL_TAB)
                    .cloned()
                    .collect::<Vec<_>>(),
            "the rail tucks away only the tab of notes, whose open session runs on notebook: {asleep_rail:?}"
        );
        expect(page.locator(format!(r#"{RAIL} [data-health="failed"]"#)))
            .to_have_count(0)
            .await
            .context("no tab of notebook stays failing in the rail")?;
        self.screenshot(page, "asleep-rail").await
    }

    /// Checks the chips' mark and the rail's mark open `notebook`'s sheet, and what the sheet and
    /// its Check again say.
    async fn open_the_shelf(&self, page: &Page) -> Result<()> {
        let words = self.words;
        let mark = page.locator(SHELF_MARK);
        page.locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        let chips_mark = page.locator(r#"[data-testid="project-session-host-mark"]"#);
        expect(chips_mark.clone())
            .to_have_attribute("aria-label", words.chips_mark)
            .await
            .context("the project's chips end with notebook's mark")?;
        expect(page.locator(r#"[data-tab-name="notebook: work"]"#))
            .to_have_count(0)
            .await
            .context("the chips leave notebook's session to its mark")?;
        self.screenshot(page, "asleep-chips").await?;
        chips_mark.click(None).await?;
        expect(page.locator(SHELF_SHEET))
            .to_be_visible()
            .await
            .context("the chips' mark opens notebook's sheet")?;
        page.keyboard().press("Escape", None).await?;
        expect(page.locator(SHELF_SHEET))
            .not()
            .to_be_visible()
            .await?;

        mark.click(None).await?;
        let sheet = page.locator(SHELF_SHEET);
        expect(page.get_by_role(AriaRole::Dialog, None))
            .to_contain_text(words.away_title)
            .await
            .context("the sheet says notebook is asleep or off")?;
        expect(sheet.locator(r#"[data-testid="host-shelf-session"]"#))
            .to_have_count(2)
            .await
            .context("the sheet lists notebook's two tabs")?;
        expect(sheet.locator(".host-shelf-group-title"))
            .to_have_count(0)
            .await
            .context("a group whose one session reads as its project shows no title above it")?;
        for (what, control) in [
            (
                "a sheet row",
                sheet.locator(r#"[data-testid="host-shelf-session"]"#),
            ),
            (
                "a sheet row's close button",
                sheet.locator(r#"[data-testid="host-shelf-close-tab"]"#),
            ),
        ] {
            expect_touch_target(&control.first(), what).await?;
        }
        self.screenshot(page, "asleep-shelf-sheet").await?;
        sheet
            .locator(r#"[data-testid="host-shelf-check-again"]"#)
            .click(None)
            .await?;
        expect(sheet.locator(".remote-host-check-status"))
            .with_timeout(HOST_CHECK_WAIT_MAX)
            .to_have_text(words.still_away)
            .await
            .context("the sheet's Check again says notebook still does not answer")?;
        self.screenshot(page, "asleep-shelf-checked").await
    }

    /// Opens `notebook`'s tab from its open sheet, checks the away panel, then that the tab
    /// attaches in place and the rail returns to `saved_rail` once `notebook` answers.
    async fn open_from_the_shelf_until_woken(
        &self,
        page: &Page,
        saved_rail: &[String],
    ) -> Result<()> {
        let words = self.words;
        let sheet = page.locator(SHELF_SHEET);
        let panel = page.locator(AWAY_PANEL);
        sheet
            .locator(r#"[data-testid="host-shelf-session"][data-tab-name="notebook: notes"]"#)
            .click(None)
            .await?;
        expect(panel.locator(".terminal-host-away-title"))
            .with_timeout(REFUSAL_SHOWN_MAX)
            .to_have_text(words.away_title)
            .await
            .context(
                "the tab of notes, which left the rail, opens from the sheet into the away panel",
            )?;
        expect(panel.locator(".terminal-host-away-session"))
            .to_have_text("notes")
            .await
            .context("the away panel names the session it stands for")?;
        expect(page.locator(SHELF_MARK))
            .to_have_attribute("data-active", "true")
            .await
            .context("notebook's mark stands for the shown tab the rail tucked away")?;
        self.screenshot(page, "asleep-away-panel-tucked").await?;
        page.locator(SHELF_MARK).click(None).await?;
        let opened = Instant::now();
        sheet
            .locator(r#"[data-testid="host-shelf-session"][data-tab-name="notebook: work"]"#)
            .click(None)
            .await?;
        expect(panel.locator(".terminal-host-away-title"))
            .with_timeout(REFUSAL_SHOWN_MAX)
            .to_have_text(words.away_title)
            .await
            .context("a tab opened from the sheet shows the away panel")?;
        println!(
            "the away panel showed {:.0?} after the tab opened",
            opened.elapsed()
        );
        expect_page(page)
            .to_have_url(&self.server.url(NOTEBOOK_TAB_PATH))
            .await?;
        expect(page.locator(".terminal-connection-error"))
            .to_have_count(0)
            .await
            .context("the away panel replaces the refusal")?;
        for (what, control) in [
            (
                "the panel's Check again",
                panel.locator(r#"[data-testid="terminal-host-away-check"]"#),
            ),
            (
                "the panel's Close tab",
                panel.locator(r#"[data-testid="terminal-host-away-close"]"#),
            ),
        ] {
            expect_touch_target(&control, what).await?;
        }
        self.screenshot(page, "asleep-away-panel").await?;
        self.check_and_wake_from_the_away_panel(page).await?;

        self.put_notebook(Notebook::Answering).await?;
        expect(panel.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_count(0)
            .await
            .context("the tab attaches in place once notebook answers")?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        expect(page.locator(SHELF_MARK))
            .to_have_count(0)
            .await
            .context("notebook's mark leaves once it answers")?;
        expect_page(page)
            .to_have_url(&self.server.url(NOTEBOOK_TAB_PATH))
            .await
            .context("the shown tab stays as notebook's tabs return")?;
        let woke_rail = rail_tab_names(page).await?;
        ensure!(
            woke_rail == saved_rail,
            "notebook's tabs return to their places: {woke_rail:?}, saved {saved_rail:?}"
        );
        let shown_tab = page.locator(format!(r#"{RAIL} > .ui-tab-rail-item[data-active="true"]"#));
        expect(shown_tab.locator(".ui-tab-rail-label"))
            .to_have_text("work")
            .await
            .context("a tab on notebook names its session, not notebook, so the name survives truncation")?;
        expect(shown_tab.locator(r#".host-mark-glyph[data-outline="solid"]"#))
            .to_have_count(1)
            .await
            .context("a tab on notebook marks notebook, solid once it answers")?;
        self.screenshot(page, "woke-rail").await
    }

    /// Checks that the away panel's Check again says `notebook` still does not answer, then wakes
    /// `notebook` from the panel, which says it is waking `notebook` until it answers.
    async fn check_and_wake_from_the_away_panel(&self, page: &Page) -> Result<()> {
        let words = self.words;
        let panel = page.locator(AWAY_PANEL);
        panel
            .locator(r#"[data-testid="terminal-host-away-check"]"#)
            .click(None)
            .await?;
        expect(panel.locator(".terminal-host-away-check"))
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.still_away)
            .await
            .context("the panel's Check again says notebook still does not answer")?;
        self.screenshot(page, "asleep-away-panel-checked").await?;
        let wake = panel.locator(r#"[data-testid="host-wake"]"#);
        expect(wake.clone())
            .to_have_text(words.wake)
            .await
            .context("the away panel offers to wake notebook")?;
        expect_touch_target(&wake, "the panel's Wake").await?;
        wake.click(None).await?;
        let status = panel.locator(r#"[data-testid="home-phone-waking"]"#);
        expect(status.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_be_visible()
            .await
            .context("the server sent notebook's wake packet")?;
        expect(status)
            .to_contain_text(words.waking)
            .await
            .context("the away panel says it is waking notebook")?;
        self.screenshot(page, "waking-away-panel").await
    }

    /// Checks on Home what the status mark and its details say of `notebook` asleep, then returns
    /// to the tab, all within the page's life, which keeps the tabs it opened outside the
    /// profile.
    async fn expect_asleep_status(&self, page: &Page) -> Result<()> {
        let words = self.words;
        page.locator(r#"[data-testid="terminal-picker-navigation"]"#)
            .click(None)
            .await?;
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
        expect(page.locator(r#"[data-testid="home-phone-computer"][data-computer="notebook"] [data-testid="host-wake"]"#))
            .to_have_text(words.wake)
            .await
            .context("the status details offer to wake notebook")?;
        self.screenshot(page, "asleep-status-details").await?;
        page.go_back(None).await?;
        expect(mark).to_be_visible().await?;
        page.go_back(None).await?;
        expect_page(page)
            .to_have_url_regex(MAIN_TAB_URL)
            .await
            .context("going back from Home returns to the tab of work")?;
        Ok(())
    }

    /// Checks that the workspace leaves a shown tab whose host goes to sleep while the user gives
    /// it no input, and that a tab opened from the sheet, which the server refuses from a record of
    /// `notebook` asleep though `notebook` answers again, attaches on its own: the refusal has the
    /// server try `notebook`, and the app retries the tab once the server lists it answering.
    async fn once_refused_from_a_stale_record(&self, page: &Page) -> Result<()> {
        page.goto(&self.server.url(NOTEBOOK_TAB_PATH), None).await?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        self.put_notebook(Notebook::Asleep).await?;
        expect_page(page)
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_url_regex(MAIN_TAB_URL)
            .await
            .context("the workspace leaves a tab whose host went to sleep while left alone")?;
        // Tailscale still holds the machine as gone, so the server keeps its record without
        // trying `ssh`, which answers again.
        fs::remove_file(self.executables.join("notebook-away"))?;
        page.locator(SHELF_MARK).click(None).await?;
        let opened = Instant::now();
        page.locator(format!(
            r#"{SHELF_SHEET} [data-testid="host-shelf-session"][data-tab-name="notebook: work"]"#
        ))
        .click(None)
        .await?;
        terminal::expect_output_contains(page, "notebook answers again").await?;
        expect(page.locator(".terminal-connection-error"))
            .to_have_count(0)
            .await
            .context("the tab refused from a stale record attaches without a retry")?;
        expect(page.locator(AWAY_PANEL)).to_have_count(0).await?;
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

    /// Checks what a refused creation and deletion, the tab, and the mark say of `notebook` cut off
    /// from the network, and what the mark says of it with its Mimux stopped.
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
        press_and_hold(&page.locator(r#"[data-tab-name="notebook: work"] button"#)).await?;
        page.locator(r#"[data-testid="project-session-actions"] [role="menuitem"]"#)
            .get_by_text(words.delete_session, true)
            .click(None)
            .await
            .context("holding notebook's session offers to delete it")?;
        expect(page.locator(format!(
            ".ui-toast-error:has-text({:?})",
            words.delete_refused
        )))
        .to_be_visible()
        .await
        .context("a deletion refused on notebook says why")?;
        self.screenshot(page, "delete-refused").await?;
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
        expect(page.locator(AWAY_PANEL))
            .to_have_count(0)
            .await
            .context("network trouble keeps the tab's refusal in place")?;
        expect(page.locator(SHELF_MARK)).to_have_count(0).await?;
        expect(page.locator(".terminal-connection-recovery"))
            .to_have_attribute("data-tone", "warning")
            .await
            .context("network trouble shows its refusal as a warning, not a failure")?;
        expect(page.locator(format!(
            r#"{RAIL} .terminal-tab-failure[data-tone="warning"]"#
        )))
        .to_have_count(1)
        .await
        .context("the tab on notebook warns in the rail")?;
        self.screenshot(page, "network-tab").await?;
        self.expect_mark(page, words.network_unreachable, "network-status-mark")
            .await?;

        self.put_notebook(Notebook::MimuxStopped).await?;
        self.expect_mark(page, words.mimux_stopped, "mimux-status-mark")
            .await
    }

    /// Checks that `notebook`'s tab, which `notebook` refused while its Mimux was stopped, tries
    /// again on its own once `notebook` answers without the tab's session, which ended there
    /// meanwhile: it then starts the session, which `notebook` cannot start without a checkout
    /// of `work`, and says so instead of the refusal.
    async fn once_back_without_the_tabs_session(&self, page: &Page) -> Result<()> {
        let words = self.words;
        let failure = page.locator(".terminal-connection-error");
        page.goto(&self.server.url(NOTEBOOK_TAB_PATH), None).await?;
        expect(failure.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_contain_text(words.mimux_stopped)
            .await
            .context("the tab says notebook's Mimux isn't answering")?;
        let lost_work = self.executables.join("notebook-lost-work");
        fs::write(&lost_work, "")?;
        self.put_notebook(Notebook::Answering).await?;
        expect(failure)
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.no_checkout)
            .await
            .context(
                "once notebook answers without work, the tab tries again on its own and says why \
                 work could not start there",
            )?;
        self.screenshot(page, "returned-without-session").await?;
        fs::remove_file(lost_work)?;
        Ok(())
    }

    /// Opens a tab of a project session that runs nowhere, here and on `notebook`, and checks that
    /// each starts its session without a dialog: here it attaches; on `notebook` without a checkout
    /// of `work` the tab says so; and where `notebook` fails without saying why, the tab says the
    /// session wasn't created and tries again only on Retry.
    async fn opening_missing_sessions(&self, page: &Page) -> Result<()> {
        let words = self.words;
        self.put_notebook(Notebook::Answering).await?;
        page.goto(&self.server.url(MISSING_TAB_PATH), None).await?;
        expect(terminal::rows(page))
            .with_timeout(LISTING_WAIT_MAX)
            .to_contain_text("[work-2]")
            .await
            .context("a tab of work-2, which ran nowhere, starts it here and attaches")?;
        expect(page.locator("dialog[open]"))
            .to_have_count(0)
            .await
            .context("the app starts a missing session without asking")?;
        self.screenshot(page, "missing-session-started").await?;

        page.goto(&self.server.url(NOTEBOOK_NO_CHECKOUT_TAB_PATH), None)
            .await?;
        expect(page.locator(".terminal-connection-error"))
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.no_checkout)
            .await
            .context("a tab whose session notebook cannot start without a checkout says so")?;
        self.screenshot(page, "missing-session-no-checkout").await?;

        let creations = self.executables.join("notebook-creations");
        page.goto(&self.server.url(NOTEBOOK_MISSING_TAB_PATH), None)
            .await?;
        let failure = page.locator(".terminal-connection-error");
        expect(failure.clone())
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.create_failed)
            .await
            .context("a tab whose session notebook failed to start says so")?;
        expect(page.locator(".terminal-connection-recovery"))
            .to_have_attribute("data-tone", "danger")
            .await?;
        expect(page.locator("dialog[open]"))
            .to_have_count(0)
            .await?;
        self.screenshot(page, "missing-session-refused").await?;
        tokio::time::sleep(SETTLE * 3).await;
        let attempts = || fs::read_to_string(&creations).map_or(0, |log| log.lines().count());
        ensure!(
            attempts() == 1,
            "notebook was asked to start notes-1 {} times before any Retry",
            attempts()
        );
        page.locator(".terminal-connection-recovery button")
            .first()
            .click(None)
            .await?;
        let deadline = Instant::now() + LISTING_WAIT_MAX;
        while attempts() < 2 {
            ensure!(
                Instant::now() < deadline,
                "Retry did not ask notebook to start notes-1 again"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        expect(failure)
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.create_failed)
            .await
            .context("a retried creation that fails again says so again")?;
        Ok(())
    }

    /// Checks what Connections says of `notebook` asleep, then what the mark says once the server
    /// itself goes silent.
    async fn once_nothing_answers(&self, page: &Page) -> Result<()> {
        let words = self.words;
        let mark = page.locator(STATUS_MARK);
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
        expect_home_phone_link(page, WORKSPACE_BOXES, words)
            .await
            .context("Connections offers the home phone while this box answers")?;
        expect(page.locator(r#"[data-testid="host-wake"]"#))
            .to_have_count(0)
            .await?;
        let remote = page.locator(".connection-remote-host");
        let check = remote.locator(r#"[data-testid="check-remote-host"]"#);
        expect(check.clone())
            .to_have_text(words.check_again)
            .await?;
        check.click(None).await?;
        expect(check.clone())
            .to_have_attribute("aria-busy", "true")
            .await?;
        expect(remote.locator(".remote-host-check-status"))
            .with_timeout(HOST_CHECK_WAIT_MAX)
            .to_have_text(words.still_away)
            .await
            .context("Connections reports that notebook still does not answer")?;
        expect(check).to_be_enabled().await?;
        self.screenshot(page, "asleep-connections").await?;
        page.locator(format!("{WORKSPACE_BOXES} {HOME_PHONE_LINK}"))
            .click(None)
            .await?;
        let notebook =
            page.locator(r#"[data-testid="home-phone-computer"][data-computer="notebook"]"#);
        let wake = notebook.locator(r#"[data-testid="host-wake"]"#);
        expect(wake.clone())
            .to_have_text(words.wake)
            .await
            .context("Computers offers to wake notebook")?;
        fs::write(self.executables.join(LOCAL_NETWORKS_FILE), OTHER_NETWORK)?;
        // The server reads its networks again on its own every few seconds, which can take the
        // button away before the click; either way Computers says why it cannot wake notebook.
        let _ = wake
            .click(Some(
                playwright_rs::protocol::ClickOptions::builder()
                    .timeout(WAKE_CLICK_WAIT_MAX.as_secs_f64() * 1_000.0)
                    .build(),
            ))
            .await;
        expect(notebook.locator(r#"[data-testid="host-wake-status"]"#))
            .with_timeout(LISTING_WAIT_MAX)
            .to_have_text(words.wake_other_network)
            .await
            .context("Computers says this box is not on notebook's home network")?;
        self.screenshot(page, "wake-refused-computers").await?;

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
            label.starts_with(words.went_away)
                && label.contains(&format!(" · {}", words.went_away_host)),
            "the status mark says {label:?} once no box answers"
        );
        self.screenshot(page, "went-away-status-mark").await?;
        mark.click(None).await?;
        expect(page.locator(".connection-status-details .connection-description"))
            .to_contain_text(words.went_away_host)
            .await?;
        expect(page.locator(HOME_PHONE_RELAY_PAGE))
            .to_be_visible()
            .await?;
        self.screenshot(page, "went-away-status-details").await?;
        connections_button(page, words).click(None).await?;
        expect_home_phone_link(page, WORKSPACE_BOXES, words).await?;
        self.screenshot(page, "went-away-connections").await?;
        expect_home_phone_screen(page, words).await?;
        self.screenshot(page, "went-away-home-phone").await?;
        page.go_back(None).await?;
        expect(page.locator(WORKSPACE_BOXES))
            .to_be_visible()
            .await
            .context("back from the home phone screen returns to Connections")?;
        Ok(())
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
        signal_server(self.server, "-STOP");
    }

    fn resume_server(&self) {
        signal_server(self.server, "-CONT");
    }

    async fn screenshot(&self, page: &Page, name: &str) -> Result<()> {
        screenshot(page, self.artifacts, self.words, name).await
    }

    async fn keep_failure(&self, page: &Page, failed: bool) {
        keep_failure(page, self.artifacts, self.words, "", failed).await;
    }
}

/// Checks, against a server whose configuration names no wake relay, that once it goes silent
/// neither the status's details nor Connections link to one.
async fn run_without_wake_relay(artifacts: &Path, words: &Words) -> Result<()> {
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join(format!("server-no-relay{}.log", words.suffix))),
        ..ServerOptions::default()
    })
    .await?;
    let session = match words.browser_locale {
        None => browser::open().await?,
        Some(locale) => browser::open_with(|options| options.locale(locale.to_owned())).await?,
    };
    let page = &session.page;
    let outcome = async {
        server.authorize(page).await?;
        page.goto(&server.url(SETTINGS_PATH), None).await?;
        expect(page.locator("#app"))
            .to_be_visible()
            .await
            .context("the app starts before the server goes silent")?;
        signal_server(&server, "-STOP");
        let mark = page.locator(STATUS_MARK);
        expect(mark.clone())
            .with_timeout(SILENCE_NOTICED_MAX)
            .to_have_attribute("data-state", "nothing-answers")
            .await
            .context("with the only box silent, the mark says no computer answers")?;
        mark.click(None).await?;
        expect(page.locator(STATUS_DETAILS)).to_be_visible().await?;
        expect(page.locator(HOME_PHONE_LINK))
            .to_have_count(0)
            .await
            .context("without a configured wake relay, the details offer no home phone")?;
        screenshot(page, artifacts, words, "no-relay-status-details").await?;
        connections_button(page, words).click(None).await?;
        expect(page.locator(r#"[data-connection-state="disconnected"]"#))
            .to_be_visible()
            .await
            .context("Connections says the only computer is disconnected")?;
        expect(page.locator(WORKSPACE_BOXES))
            .to_have_count(0)
            .await
            .context("a single computer is not listed as one to move to")?;
        expect(page.locator(HOME_PHONE_LINK))
            .to_have_count(0)
            .await
            .context("without a configured wake relay, Connections offers no home phone")?;
        screenshot(page, artifacts, words, "no-relay-connections").await
    }
    .await;
    signal_server(&server, "-CONT");
    keep_failure(page, artifacts, words, "-no-relay", outcome.is_err()).await;
    session.close().await?;
    outcome
}

/// Checks that the element `scope` selects opens the home phone screen within the app.
async fn expect_home_phone_link(page: &Page, scope: &str, words: &Words) -> Result<()> {
    let link = page.locator(format!("{scope} {HOME_PHONE_LINK}"));
    expect(link.clone())
        .to_have_text(words.wake_relay)
        .await
        .with_context(|| format!("{scope} offers to wake through the home phone"))?;
    expect(link.clone())
        .to_have_attribute("href", HOME_PHONE_PATH)
        .await
        .with_context(|| format!("{scope} opens the home phone screen"))?;
    ensure!(
        link.get_attribute("target").await?.is_none(),
        "{scope} opens the home phone screen in the app rather than in a new browsing context"
    );
    expect_touch_target(&link, "the home phone link").await
}

/// Follows Connections' home phone link and checks that the screen, which cannot open a session
/// to a relay the server names only by address, links to [`WAKE_RELAY`]'s own page.
async fn expect_home_phone_screen(page: &Page, words: &Words) -> Result<()> {
    page.locator(format!("{WORKSPACE_BOXES} {HOME_PHONE_LINK}"))
        .click(None)
        .await?;
    expect(page.locator(HOME_PHONE))
        .to_be_visible()
        .await
        .context("the home phone link opens the home phone screen")?;
    ensure!(
        page.url().ends_with(HOME_PHONE_PATH),
        "the home phone screen has its own address, not {}",
        page.url()
    );
    let relay_page = page.locator(HOME_PHONE_RELAY_PAGE);
    expect(relay_page.clone())
        .to_have_text(words.relay_page)
        .await
        .context("the home phone screen offers the relay's own page")?;
    expect(relay_page.clone())
        .to_have_attribute("href", WAKE_RELAY)
        .await
        .context("the relay page link goes to the configured wake relay")?;
    expect(relay_page.clone())
        .to_have_attribute("target", "_blank")
        .await?;
    expect(page.locator(".home-phone-relay-page-opens"))
        .to_contain_text(WAKE_RELAY)
        .await
        .context("the home phone screen says where the relay page link goes")?;
    expect_touch_target(&relay_page, "the relay page link").await
}

/// The status details' button that opens Connections in place.
fn connections_button(page: &Page, words: &Words) -> Locator {
    page.locator(STATUS_DETAILS).get_by_role(
        AriaRole::Button,
        Some(
            playwright_rs::protocol::GetByRoleOptions::default()
                .name(words.connections)
                .exact(true),
        ),
    )
}

fn signal_server(server: &ServerProcess, signal: &str) {
    if let Some(pid) = server.pid() {
        let _ = Command::new("kill")
            .args([signal, &pid.to_string()])
            .status();
    }
}

async fn screenshot(page: &Page, artifacts: &Path, words: &Words, name: &str) -> Result<()> {
    // Lets drawers and dialogs finish opening, so the picture shows them at rest.
    tokio::time::sleep(SETTLE).await;
    page.screenshot_to_file(&artifacts.join(format!("{name}{}.png", words.suffix)), None)
        .await?;
    Ok(())
}

/// Keeps a failed run's screenshot and accessibility tree, named with `run` after "failure".
async fn keep_failure(page: &Page, artifacts: &Path, words: &Words, run: &str, failed: bool) {
    if !failed {
        return;
    }
    let suffix = words.suffix;
    let _ = page
        .screenshot_to_file(&artifacts.join(format!("failure{run}{suffix}.png")), None)
        .await;
    if let Ok(tree) = page.aria_snapshot(None).await {
        let _ = fs::write(
            artifacts.join(format!("failure{run}{suffix}-accessibility.yaml")),
            tree,
        );
    }
}
