//! Checks, in headless Chromium at phone size, that the Details screen's Closed list finds a
//! closed thread older than the newest it lists: an isolated server holds more closed threads than
//! the list shows, the oldest titled apart from the rest, which the check saves through the agent
//! thread store into the database the server starts from.
//!
//! The check opens the Closed list, which shows the newest threads, types words of the oldest
//! one's title into its search, which finds it alone, reopens it from its row, which moves it to
//! the threads to review and leaves the search with no match, and searches words no thread holds.
//!
//! `just e2e-closed-search` builds the debug application and runs it, writing screenshots under
//! `.artifacts/closed-search-check/`, with a failure's page and accessibility tree beside them.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, bail};
use mimux_application::agents::{
    open_agent_store::{self, OpenAgentStore},
    save_agent_threads::{self, SaveAgentThreads},
};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, MACHINE_NAME, ServerOptions, ServerProcess},
    browser,
};
use mimux_infra::app_db::SqliteAppDb;
use mimux_models::{
    SessionName,
    agents::{
        AGENT_THREADS_CLOSED_SHOWN, AgentActivity, AgentActivityRevision, AgentConversationId,
        AgentHarness, AgentHostName, AgentOwnerEpoch, AgentSubagents, AgentTaskIds, AgentText,
        AgentThread, AgentThreadEnd, AgentThreadEndReason, AgentThreadKey, AgentThreadVersion,
        AgentTime, AgentTurnEnding, AgentWorkingDirectory,
    },
    terminal_activity::TerminalPaneId,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Locator, Page},
};

/// The session and title of the oldest closed thread, which the newest the list shows leave out.
const OLDEST_SESSION: &str = "harbor";
const OLDEST_TITLE: &str = "Rework the sync worker's retries";
/// The newest closed thread's session.
const NEWEST_SESSION: &str = "fern-22";
const OLDEST_SEARCH: &str = "sync worker";
const UNMATCHED_SEARCH: &str = "telescope";
/// Covers the search's pause for typing and its request.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
const DAY_MICROS: i64 = 86_400_000_000;

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let artifacts = custom_report::workspace_root()?.join(".artifacts/closed-search-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let directory = tempfile::tempdir()?;
    let database = directory.path().join("closed-threads.db");
    save_closed_threads(&database).await?;
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server.log")),
        database: Some(database),
        ..ServerOptions::default()
    })
    .await?;
    let session = browser::open().await?;
    server.authorize(&session.page).await?;
    let outcome = run(&server, &session.page, &artifacts).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
        if let Ok(tree) = session.page.aria_snapshot(None).await {
            let _ = fs::write(artifacts.join("failure-accessibility.yaml"), tree);
        }
    }
    let closed = session.close().await;
    drop(server);
    outcome?;
    closed?;
    println!(
        "the Closed list's search found the oldest closed thread; screenshots in {}",
        artifacts.display()
    );
    Ok(())
}

/// Migrates a database at `path` whose agent store names the server's host, as the server
/// keeps it, and saves there more ended threads than the Closed list shows, each idle long enough
/// to count as closed, the oldest titled [`OLDEST_TITLE`].
async fn save_closed_threads(path: &Path) -> Result<()> {
    let migration = mimux_infra::db::build_migration_pool(path).await?;
    mimux_infra::db::migrate_database(path, &migration).await?;
    migration.close().await;
    let pool = mimux_infra::db::build_runtime_pool(path).await?;
    let db = SqliteAppDb::new(pool.clone());
    let host = AgentHostName::try_new(MACHINE_NAME.to_owned())?;
    let now = AgentTime::from_unix_micros(i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_micros(),
    )?);
    open_agent_store::execute(
        OpenAgentStore {
            host: host.clone(),
            fresh_incarnation: mimux_infra::agent_threads::random_incarnation()?,
            now,
        },
        &db,
    )
    .await
    .context("opening the agent store as the server's host")?;
    let threads = (0..=AGENT_THREADS_CLOSED_SHOWN + 2)
        .map(|index| {
            let (session, title) = if index == 0 {
                (OLDEST_SESSION.to_owned(), OLDEST_TITLE.to_owned())
            } else {
                (
                    format!("fern-{index}"),
                    format!("Tidy the release notes, part {index}"),
                )
            };
            let days_ago = 60 - i64::try_from(index)?;
            ended_thread(&session, &title, now.unix_micros() - days_ago * DAY_MICROS)
        })
        .collect::<Result<_>>()?;
    save_agent_threads::execute(SaveAgentThreads { host, threads }, &db)
        .await
        .context("saving the closed threads")?;
    pool.close().await;
    Ok(())
}

/// A thread in `session` whose agent answered and left at `ended_at`.
fn ended_thread(session: &str, title: &str, ended_at: i64) -> Result<AgentThread> {
    let at = AgentTime::from_unix_micros(ended_at);
    Ok(AgentThread {
        key: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("conversation-{session}"))?,
        },
        owner: AgentHostName::try_new(MACHINE_NAME.to_owned())?,
        version: AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(1),
            activity_revision: AgentActivityRevision::new(3),
        },
        session: Some(SessionName::try_new(session.to_owned())?),
        pane: TerminalPaneId::new(1),
        working_directory: Some(AgentWorkingDirectory::try_new(format!("/work/{session}"))?),
        claude_home: None,
        title: Some(AgentText::try_new(title.to_owned())?),
        tasks: AgentTaskIds::default(),
        activity: AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        typed_answer: None,
        turn_started_at: Some(at),
        activity_changed_at: at,
        reported_at: at,
        context: None,
        context_tokens: None,
        subagents: AgentSubagents::default(),
        first_seen_at: at,
        ended: Some(AgentThreadEnd {
            at,
            reason: AgentThreadEndReason::SessionEnd,
        }),
    })
}

async fn run(server: &ServerProcess, page: &Page, artifacts: &Path) -> Result<()> {
    page.goto(&server.url("/"), None).await?;
    let toggle = page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Closed")),
    );
    expect(toggle.clone())
        .with_timeout(SEARCH_TIMEOUT)
        .to_be_visible()
        .await
        .context("the Closed list shows")?;
    toggle.click(None).await?;
    let search = page.get_by_test_id("details-closed-search");
    expect(search.clone())
        .to_be_visible()
        .await
        .context("the Closed list offers its search")?;
    expect(thread_row(page, NEWEST_SESSION))
        .to_be_visible()
        .await?;
    expect(thread_row(page, OLDEST_SESSION))
        .to_have_count(0)
        .await
        .context("the newest closed threads leave the oldest out")?;
    shoot(page, &search, &artifacts.join("newest.png")).await?;

    search.fill(OLDEST_SEARCH, None).await?;
    let found = thread_row(page, OLDEST_SESSION);
    expect(found.clone())
        .with_timeout(SEARCH_TIMEOUT)
        .to_be_visible()
        .await
        .context("the search finds the oldest closed thread by its title")?;
    expect(thread_row(page, NEWEST_SESSION))
        .to_have_count(0)
        .await
        .context("the search shows only what it found")?;
    expect(page.locator("[data-thread-action=\"resume\"]"))
        .to_have_count(1)
        .await
        .context("the found thread offers Resume")?;
    shoot(page, &search, &artifacts.join("found.png")).await?;

    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Reopen thread")),
    )
    .click(None)
    .await?;
    expect(page.get_by_text("No closed thread matches", false))
        .with_timeout(SEARCH_TIMEOUT)
        .to_be_visible()
        .await
        .context("the reopened thread leaves the search's rows")?;
    expect(found)
        .to_be_visible()
        .await
        .context("the reopened thread waits for review")?;
    shoot(page, &search, &artifacts.join("reopened.png")).await?;

    search.fill(UNMATCHED_SEARCH, None).await?;
    expect(page.get_by_text("No closed thread matches", false))
        .with_timeout(SEARCH_TIMEOUT)
        .to_be_visible()
        .await?;
    shoot(page, &search, &artifacts.join("no-match.png")).await
}

/// The row of the thread in `session`, which its button names first after its maker.
fn thread_row(page: &Page, session: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(format!("Claude Code {session} "))),
    )
}

/// Scrolls the search to the top of the screen, so the picture shows it and the rows below it.
async fn shoot(page: &Page, search: &Locator, path: &Path) -> Result<()> {
    search
        .evaluate::<serde_json::Value, ()>(
            "element => element.scrollIntoView({ block: 'start' })",
            None,
        )
        .await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    page.screenshot_to_file(path, None).await?;
    Ok(())
}
