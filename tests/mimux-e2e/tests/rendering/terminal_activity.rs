//! Browser subscription effects must preserve the shared activity observers.

use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, poll,
    spec::Spec,
};
use playwright_rs::expect;

#[tokio::test]
async fn selecting_terminals_keeps_the_activity_observers_alive() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let one = workspace.path().join("one");
    let two = workspace.path().join("two");
    std::fs::create_dir(&one)?;
    std::fs::create_dir(&two)?;
    let mut options = ServerOptions::tracked_profile(
        "work",
        vec![
            TrackedProjectSeed::new(one, "ONE", "one", "one"),
            TrackedProjectSeed::new(two, "TWO", "two", "two"),
        ],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let fixture = options
        .multiplexer
        .as_ref()
        .context("tmux fixture")?
        .directory
        .path();
    let observers = fixture.join("observers");
    std::fs::write(&observers, "")?;
    let executable = fixture.join("tmux");
    let script = std::fs::read_to_string(&executable)?;
    std::fs::write(
        &executable,
        script.replace(
            "touch \"$root/output-$target\"",
            "printf '%s\\n' \"$target\" >> \"$root/observers\"\n  touch \"$root/output-$target\"",
        ),
    )?;
    options.log_path = Some(workspace.path().join("server.log"));
    let spec = Spec::start("terminal-activity-subscriptions", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.url("/terminal?term=one"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;
        poll::until(
            "the first activity observer started",
            Duration::from_secs(5),
            || async {
                let started = std::fs::read_to_string(&observers)?;
                Ok(started.lines().any(|name| name == "one"))
            },
        )
        .await?;

        for name in ["two", "one", "two"] {
            page.locator(handles::terminal_tab(name))
                .click(None)
                .await?;
            expect(page.locator(handles::TERMINAL_KEYBAR))
                .to_be_visible()
                .await?;
            // Cover a full monitor scan and reconnect interval after each subscription update.
            tokio::time::sleep(Duration::from_millis(2300)).await;
        }
        let mut started: Vec<_> = std::fs::read_to_string(&observers)?
            .lines()
            .map(str::to_owned)
            .collect();
        started.sort();
        ensure!(
            started == ["one", "two"],
            "subscription updates restarted activity helpers: {started:?}"
        );
        errors.assert_silent()
    }
    .await;
    if outcome.is_err() {
        if let Ok(started) = std::fs::read_to_string(&observers) {
            eprintln!("observer launches: {started}");
        }
        if let Ok(log) = std::fs::read_to_string(workspace.path().join("server.log")) {
            eprintln!("server log: {log}");
        }
    }
    spec.finish(outcome).await
}
