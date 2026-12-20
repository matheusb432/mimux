//! Checks immediate profile edits on Home in headless Chromium and `WebKit`.

use std::{convert::Infallible, fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, bail, ensure};
use axum::{
    Router,
    response::sse::{Event, KeepAlive, Sse},
    routing::get,
};
use futures_util::{StreamExt as _, stream};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerProcess},
    browser::{self, Session},
    handles,
    pointer::PointerPath,
    profile_projects,
};
use mimux_client::request;
use mimux_models::PROFILE_PROJECTS_MAX;
use mimux_wire::{apps::items_feed::ITEMS_FEED_PATH, pb::OpenProfileTerminalTabRequest};
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilterOptions, GetByRoleOptions, Locator, Page, Position, Viewport},
};
use serde_json::json;
use tokio::net::UnixListener;

const BUSY: &str = "project-00";
const REVIEW: &str = "Review meadow survey";
const INITIAL_MEMBERS: usize = PROFILE_PROJECTS_MAX - 2;
const CATALOG_SIZE: usize = INITIAL_MEMBERS + 30;

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let artifacts = custom_report::workspace_root()?
        .join(".artifacts/home-projects-check")
        .join(browser::Engine::from_env()?.name());
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    let socket = root.join("reviews.sock");
    let listener = UnixListener::bind(&socket)?;
    let mut options = profile_projects::server_options(root, CATALOG_SIZE, INITIAL_MEMBERS)?;
    options.config = Some(format!(
        "[[apps]]\nid = \"reviews\"\nname = \"Reviews\"\nsocket = {}\n",
        serde_json::to_string(&socket)?
    ));
    options.log_path = Some(artifacts.join("server.log"));
    let feed = tokio::spawn(axum::serve(listener, reviews(root)).into_future());
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let outcome = journey(&server, &session, &artifacts).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
    }
    let closed = session.close().await;
    outcome?;
    closed?;
    // Linux WebKit lacks WebTransport, which the live activity checks use.
    if browser::Engine::from_env()? == browser::Engine::Chromium {
        let desktop = browser::open_with(|options| {
            options
                .is_mobile(false)
                .has_touch(false)
                .viewport(Viewport {
                    width: 1200,
                    height: 820,
                })
        })
        .await?;
        let outcome = desktop_journey(&server, &desktop.page, &artifacts).await;
        let closed = desktop.close().await;
        outcome?;
        closed?;
    }
    feed.abort();
    println!(
        "Home project checks passed. Screenshots in {}",
        artifacts.display()
    );
    Ok(())
}

/// Keeps one item live while its project leaves and rejoins the profile.
fn reviews(root: &Path) -> Router {
    let snapshot = json!({
        "items": [{
            "id": "survey",
            "title": REVIEW,
            "state": "needs_you",
            "path": root.join(BUSY),
            "link": "survey",
        }],
    });
    Router::new().route(
        ITEMS_FEED_PATH,
        get(move || async move {
            let item = Event::default().event("items").data(snapshot.to_string());
            let events =
                stream::once(async move { Ok::<_, Infallible>(item) }).chain(stream::pending());
            Sse::new(events).keep_alive(KeepAlive::default())
        }),
    )
}

async fn journey(server: &ServerProcess, session: &Session, artifacts: &Path) -> Result<()> {
    let page = &session.page;
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    let headings = page.get_by_test_id(handles::SESSION_BUTTON.value());
    expect(headings.clone())
        .to_have_count(INITIAL_MEMBERS)
        .await?;
    if browser::Engine::from_env()? == browser::Engine::Chromium {
        busy_project(session, artifacts).await?;
    }

    let idle = heading(page, "project-02");
    let resting_x = idle
        .bounding_box()
        .await?
        .context("missing idle heading")?
        .x;
    swipe_left(session, &idle, 0.35).await?;
    profile_projects::settle(page).await?;
    let returned = idle
        .bounding_box()
        .await?
        .context("missing heading after short swipe")?;
    ensure!(
        (returned.x - resting_x).abs() <= 1.0,
        "short swipe left the heading displaced"
    );
    expect(button(page, "Remove project-02 from profile"))
        .to_be_enabled()
        .await?;
    swipe_left(session, &idle, 0.70).await?;
    expect(headings.nth(2))
        .to_contain_text("project-03")
        .await?;
    undo(page, "project-02").click(None).await?;
    expect(headings.nth(2))
        .to_contain_text("project-02")
        .await
        .context("Undo restored the idle project in its original position")?;

    session.context.set_offline(true).await?;
    remove_by_keyboard(page, "project-01").await?;
    let error = page.locator(r#"[role="status"] [data-level="error"]"#);
    expect(error.clone())
        .to_contain_text("could not reach")
        .await?;
    expect(headings.nth(1))
        .to_contain_text("project-01")
        .await
        .context("the failed removal restored the project")?;
    session.context.set_offline(false).await?;
    error.click(None).await?;
    expect(error).to_be_hidden().await?;
    add_projects(session, artifacts).await?;
    undo_after_another_removal(page).await?;
    button(page, "Add project").click(None).await?;
    button(page, "New project…").click(None).await?;
    expect(button(page, "Create project"))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn busy_project(session: &Session, artifacts: &Path) -> Result<()> {
    let page = &session.page;
    let item = |name: &str| card(page, name).get_by_text(REVIEW, true);
    expect(item(BUSY))
        .with_timeout(Duration::from_secs(30))
        .to_be_visible()
        .await
        .context("the reviews app has a waiting item under its project")?;

    swipe_left(session, &heading(page, BUSY), 0.70).await?;
    expect(heading(page, BUSY)).to_have_count(0).await?;
    expect(item("Other"))
        .to_be_visible()
        .await
        .context("the waiting item moved to Other")?;
    expect(undo(page, BUSY)).to_be_enabled().await?;
    screenshot(page, &artifacts.join("busy-removed.png")).await?;
    undo(page, BUSY).click(None).await?;
    expect(item(BUSY)).to_be_visible().await?;
    Ok(())
}

async fn desktop_journey(server: &ServerProcess, page: &Page, artifacts: &Path) -> Result<()> {
    let client = server.client().await?;
    let profile = client
        .active_profile()
        .await?
        .context("missing seeded profile")?;
    client
        .profile_terminal_tabs()
        .open_profile_terminal_tab(request(OpenProfileTerminalTabRequest {
            profile_id: *profile.id().as_ref(),
            session_name: BUSY.to_owned(),
            host: None,
            insert_after: None,
        }))
        .await?;
    server.authorize_anew(page).await?;
    page.goto(&server.origin(), None).await?;
    expect(card(page, BUSY).get_by_text(REVIEW, true))
        .to_be_visible()
        .await?;
    close_saved_tabs(page, artifacts).await?;
    heading(page, BUSY).hover(None).await?;
    screenshot(page, &artifacts.join("desktop-hover.png")).await?;
    button(page, "Remove project-00 from profile")
        .click(None)
        .await?;
    expect(card(page, "Other").get_by_text(REVIEW, true))
        .to_be_visible()
        .await?;
    undo(page, BUSY).click(None).await?;
    expect(heading(page, BUSY)).to_be_visible().await?;
    profile_projects::open_editor(page, CATALOG_SIZE).await
}

async fn close_saved_tabs(page: &Page, artifacts: &Path) -> Result<()> {
    let trigger = page.get_by_test_id("close-all-terminal-tabs");
    let dialog = page.get_by_role(AriaRole::Alertdialog, None);
    trigger.click(None).await?;
    dialog
        .get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Close").exact(true)),
        )
        .click(None)
        .await?;
    expect(dialog.clone()).to_be_hidden().await?;
    trigger.click(None).await?;
    expect(dialog.clone()).to_be_visible().await?;
    page.keyboard().press("Escape", None).await?;
    expect(dialog.clone()).to_be_hidden().await?;
    trigger.click(None).await?;
    let confirm = dialog.get_by_role(
        AriaRole::Button,
        Some(
            GetByRoleOptions::default()
                .name("Close all tabs")
                .exact(true),
        ),
    );
    expect(confirm.clone())
        .to_have_text("Close all tabs")
        .await?;
    screenshot(page, &artifacts.join("close-all-tabs.png")).await?;
    confirm.click(None).await?;
    expect(dialog).to_be_hidden().await?;
    expect(trigger).to_have_count(0).await?;
    Ok(())
}

async fn screenshot(page: &Page, path: &Path) -> Result<()> {
    profile_projects::settle(page).await?;
    page.screenshot_to_file(path, None).await?;
    Ok(())
}

async fn remove_by_keyboard(page: &Page, project: &str) -> Result<()> {
    // playwright-rs checks focus with querySelectorAll, which requires CSS.
    let remove = page.locator(format!(
        r#"button[aria-label="Remove {project} from profile"]"#
    ));
    expect(remove.clone()).to_be_enabled().await?;
    heading(page, project).press("Tab", None).await?;
    expect(remove).to_be_focused().await?;
    page.keyboard().press("Enter", None).await?;
    Ok(())
}

fn undo(page: &Page, project: &str) -> Locator {
    page.locator(".ui-toast")
        .filter(FilterOptions::default().has_text(format!("{project} removed from profile")))
        .get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Undo").exact(true)),
        )
}

async fn undo_after_another_removal(page: &Page) -> Result<()> {
    for project in ["project-01", "project-02"] {
        remove_by_keyboard(page, project).await?;
        expect(undo(page, project)).to_be_enabled().await?;
    }
    undo(page, "project-01").click(None).await?;
    let headings = page.get_by_test_id(handles::SESSION_BUTTON.value());
    expect(headings.last())
        .to_contain_text("project-01")
        .await
        .context("Undo after another edit appended the first project")?;
    expect(heading(page, "project-02")).to_have_count(0).await?;
    expect(headings)
        .to_have_count(PROFILE_PROJECTS_MAX - 1)
        .await?;
    Ok(())
}

async fn add_projects(session: &Session, artifacts: &Path) -> Result<()> {
    let page = &session.page;
    button(page, "Add project").click(None).await?;
    let sheet = page.get_by_role(AriaRole::Dialog, None);
    let search = sheet.get_by_role(AriaRole::Searchbox, None);
    let choice = |name: &str| {
        sheet.get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name(name)),
        )
    };
    let first = format!("project-{:02}", INITIAL_MEMBERS + 1);
    let second = format!("project-{INITIAL_MEMBERS:02}");
    let remaining = format!("project-{PROFILE_PROJECTS_MAX:02}");
    expect(choice(&second)).to_be_visible().await?;
    expect(choice(BUSY)).to_have_count(0).await?;
    screenshot(page, &artifacts.join("add-sheet.png")).await?;
    let last = format!("project-{:02}", CATALOG_SIZE - 1);
    expect(choice(&last)).to_have_count(0).await?;
    search.fill(&last, None).await?;
    expect(choice(&last)).to_be_visible().await?;
    button(page, "Close").click(None).await?;
    expect(sheet.clone()).to_be_hidden().await?;
    button(page, "Add project").click(None).await?;
    expect(choice(&second)).to_be_visible().await?;
    expect(choice(&last)).to_have_count(0).await?;
    sheet
        .locator(".ui-dialog-body button")
        .last()
        .scroll_into_view_if_needed()
        .await?;
    expect(choice(&last))
        .to_have_count(1)
        .await
        .context("scrolling reveals the rest of the catalog")?;
    search.fill(&first, None).await?;
    expect(choice(&second)).to_be_hidden().await?;
    session.context.set_offline(true).await?;
    choice(&first).click(None).await?;
    let error = sheet.locator(r#"[data-level="error"]"#);
    expect(error.clone())
        .to_contain_text("could not reach")
        .await?;
    expect(choice(&first))
        .to_be_enabled()
        .await
        .context("the failed add can be retried")?;
    session.context.set_offline(false).await?;
    error.click(None).await?;
    search.clear(None).await?;
    for project in [&first, &second] {
        choice(project).click(None).await?;
        expect(button(page, &format!("{project} added")))
            .to_be_visible()
            .await?;
        expect(choice(project)).to_have_count(0).await?;
    }
    expect(sheet.clone())
        .to_contain_text(&format!("{PROFILE_PROJECTS_MAX}/{PROFILE_PROJECTS_MAX}"))
        .await?;
    expect(choice(&remaining)).to_be_disabled().await?;
    screenshot(page, &artifacts.join("full.png")).await?;
    page.keyboard().press("Escape", None).await?;
    expect(sheet).to_be_hidden().await?;
    let headings = page.get_by_test_id(handles::SESSION_BUTTON.value());
    expect(headings.clone())
        .to_have_count(PROFILE_PROJECTS_MAX)
        .await?;
    expect(headings.nth(-2)).to_contain_text(&first).await?;
    expect(headings.last()).to_contain_text(&second).await?;
    Ok(())
}

fn button(page: &Page, name: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

fn card(page: &Page, name: &str) -> Locator {
    page.locator(".details-project")
        .filter(FilterOptions::default().has(page.get_by_text(name, true)))
}

fn heading(page: &Page, name: &str) -> Locator {
    card(page, name).get_by_test_id(handles::SESSION_BUTTON.value())
}

async fn swipe_left(session: &Session, target: &Locator, distance: f64) -> Result<()> {
    target.scroll_into_view_if_needed().await?;
    let bounds = target
        .bounding_box()
        .await?
        .context("project heading has no layout")?;
    let y = bounds.y + bounds.height / 2.0;
    let start = Position {
        x: bounds.x + bounds.width * 0.8,
        y,
    };
    let end = Position {
        x: start.x - bounds.width * distance,
        y,
    };
    // Playwright exposes native multi-step touch input through Chromium's protocol.
    if browser::Engine::from_env()? == browser::Engine::Webkit {
        return PointerPath::new(target.clone(), start, end).run().await;
    }
    let cdp = session.context.new_cdp_session(&session.page).await?;
    for (kind, x) in [
        ("touchStart", start.x),
        ("touchMove", start.x.midpoint(end.x)),
        ("touchMove", end.x),
    ] {
        cdp.send(
            "Input.dispatchTouchEvent",
            Some(json!({
                "type": kind,
                "touchPoints": [{"x": x, "y": y}],
            })),
        )
        .await?;
    }
    profile_projects::settle(&session.page).await?;
    let dragged = target
        .bounding_box()
        .await?
        .context("missing heading during swipe")?;
    ensure!(
        (bounds.x - dragged.x - (start.x - end.x)).abs() <= 2.0,
        "heading did not follow the touch before release"
    );
    cdp.send(
        "Input.dispatchTouchEvent",
        Some(json!({"type": "touchEnd", "touchPoints": []})),
    )
    .await?;
    cdp.detach().await?;
    Ok(())
}
