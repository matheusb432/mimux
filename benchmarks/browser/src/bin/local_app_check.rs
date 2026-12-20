//! Checks mimux in front of a local app in a headless browser at phone size: by default the bundled
//! stand-in, or the app the adapter [`fixture::ADAPTER_VARIABLE`] names prepares, as
//! [`fixture`] describes. The isolated server's projects are generated git repositories, of which
//! the active profile holds lighthouse. Opening a project's app tab starts the stopped app and
//! lists the items under the project's folder; a frame a second browser shows outlives the pairing
//! it mounted under; Home's project button reopens the selected context; Home files the profile
//! project's items under it and the rest, birdsong's and a loose folder's, under Other; an item
//! opens on its project's tab at its link; Terminal and back keeps the frame's page; a reload
//! returns to the item the frame last reported; the loose item and the header's button open the
//! app's own screen; and a launch at Home returns to that screen at the frame's link. Linux
//! `WebKit` has no WebTransport, which Home activity rides, so it opens an item from the tab's own
//! list instead.
//!
//! `just e2e-local-app` runs it in Chromium and `WebKit`, writing screenshots under
//! `.artifacts/local-app-check/`.

#[path = "local_app_check/fixture.rs"]
mod fixture;
#[path = "local_app_check/stand_in.rs"]
mod stand_in;

use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, ServerProcess, TrackedProjectSeed},
    browser::{self, Engine},
    handles,
};
use mimux_client::request;
use mimux_models::apps::AppLink;
use mimux_wire::pb::{ListAppsRequest, LocalAppState};
use parking_lot::Mutex;
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, FilterOptions, FrameLocator, GetByRoleOptions, Locator, Page},
};

use self::fixture::{
    APP_ID, APP_NAME, Adapter, BEAM_SWEEP, BIRDSONG, DAWN_CHORUS, FOG_SIGNAL, Fixture, ITEMS, Item,
    LIGHTHOUSE, LOOSE_CHIME, WING_BEATS,
};

const FOLLOW_TIMEOUT: Duration = Duration::from_secs(30);
/// Covers the app's start and its first page.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// The items monitor retries an app it found stopped with delays that reach a minute.
const FEED_TIMEOUT: Duration = Duration::from_secs(90);
const GONE: u16 = 410;
/// Marks the frame's document, which survives only while the frame keeps it.
const MARK_PAGE_SCRIPT: &str =
    "(root) => { root.ownerDocument.defaultView.localAppCheckMark = true; return true; }";
const PAGE_MARKED_SCRIPT: &str =
    "(root) => root.ownerDocument.defaultView.localAppCheckMark === true";
const FRAME_LOCATION_SCRIPT: &str =
    "(root) => root.ownerDocument.location.pathname + root.ownerDocument.location.search";

/// The adoption's first call, which only adoption and the Connections screen make.
const ADOPTION_FIRST_CALL: &str = "**/mimux.v1.ConnectionService/ListPairedDevices";
const ADOPTION_REVOCATION_CALL: &str = "/mimux.v1.ConnectionService/RevokePairedDevice";

/// Bounds how long the adoption is held, under the time the app lets streams wait for it, past
/// which the app keeps its cookie's pairing.
const ADOPTION_HOLD_MAX: Duration = Duration::from_secs(8);

/// The app's device credential adoption, held until released.
struct HeldAdoption {
    release: tokio::sync::watch::Sender<bool>,
    calls: Arc<Mutex<usize>>,
    revocations: Arc<Mutex<usize>>,
}

impl HeldAdoption {
    /// Holds the first device credential adoption of `page`'s app, which pairs again and revokes
    /// the cookie's pairing, until it is released.
    async fn hold(page: &Page) -> Result<Self> {
        let (release, released) = tokio::sync::watch::channel(false);
        let calls = Arc::new(Mutex::new(0_usize));
        let held = Arc::clone(&calls);
        page.route(ADOPTION_FIRST_CALL, move |route| {
            *held.lock() += 1;
            let mut released = released.clone();
            tokio::spawn(async move {
                // Ends when released or when the hold drops.
                let _ = released.wait_for(|released| *released).await;
                let _ = route.continue_(None).await;
            });
            std::future::ready(Ok(()))
        })
        .await?;
        let revocations = Arc::new(Mutex::new(0_usize));
        let sink = Arc::clone(&revocations);
        page.on_response(move |response| {
            if response.url().ends_with(ADOPTION_REVOCATION_CALL) {
                *sink.lock() += 1;
            }
            std::future::ready(Ok(()))
        })
        .await?;
        Ok(Self {
            release,
            calls,
            revocations,
        })
    }

    /// Lets the adoption run and waits until it revoked the cookie's pairing.
    async fn release_and_wait(self) -> Result<()> {
        ensure!(*self.calls.lock() > 0, "the adoption was not held");
        self.release.send_replace(true);
        let deadline = Instant::now() + FOLLOW_TIMEOUT;
        while *self.revocations.lock() == 0 {
            ensure!(
                Instant::now() < deadline,
                "the app never revoked the pairing its cookie names"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    match arguments.next() {
        Some(first) if first == stand_in::COMMAND => stand_in::run(arguments).await,
        Some(_) => bail!(
            "usage: local_app_check, with {} naming an adapter to check another app",
            fixture::ADAPTER_VARIABLE
        ),
        None => check().await,
    }
}

async fn check() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let engine = Engine::from_env()?;
    let artifacts = custom_report::workspace_root()?
        .join(".artifacts/local-app-check")
        .join(engine.name());
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let fixture = Fixture::create(Adapter::from_env()?).await?;
    let projects = [BIRDSONG, LIGHTHOUSE]
        .into_iter()
        .map(|name| {
            TrackedProjectSeed::new(
                fixture.project(name),
                name[..3].to_ascii_uppercase(),
                name,
                name,
            )
        })
        .collect();
    let mut options = ServerOptions::tracked_projects(projects)?;
    options.profile = Some(app::ProfileSeed {
        profile_name: "Check".to_owned(),
        project_ids: vec!["LIG".to_owned()],
        file_filter: ProfileFileFilterSeed::ProfileProjects,
    });
    options.config = Some(fixture.mimux_config()?);
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let check = Check {
        server: &server,
        fixture: &fixture,
        page: &session.page,
        artifacts: &artifacts,
    };
    let outcome = check.run(engine).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
    }
    let closed = session.close().await;
    outcome?;
    closed?;
    println!(
        "mimux fronted the local app end to end in {}; screenshots in {}",
        engine.name(),
        artifacts.display()
    );
    Ok(())
}

struct Check<'run> {
    server: &'run ServerProcess,
    fixture: &'run Fixture,
    page: &'run Page,
    artifacts: &'run Path,
}

impl Check<'_> {
    async fn run(&self, engine: Engine) -> Result<()> {
        let page_errors = watch_page_errors(self.page).await?;
        self.server.authorize(self.page).await?;

        ensure!(
            self.app_state().await? == LocalAppState::Stopped,
            "the app runs before anything opened it"
        );
        self.tab_starts_the_app().await?;
        self.frame_outlives_the_adoption().await?;
        match engine {
            Engine::Chromium => self.chromium_journey().await?,
            Engine::Webkit => self.webkit_journey().await?,
        }
        ensure_no_page_errors(&page_errors)
    }

    /// Opening birdsong's app tab starts the stopped app, whose list holds birdsong's items and
    /// nothing else.
    async fn tab_starts_the_app(&self) -> Result<()> {
        self.page
            .goto(
                &self.server.url("/workspaces/projects/BIR/1/terminal"),
                None,
            )
            .await?;
        expect(
            self.page
                .locator(handles::WORKSPACE_PROJECT_SETTINGS.selector()),
        )
        .to_be_visible()
        .await?;
        self.open_section(APP_NAME).await?;
        let list = self.tab_frame(BIRDSONG);
        expect(item_link(&list, DAWN_CHORUS))
            .with_timeout(START_TIMEOUT)
            .to_be_visible()
            .await
            .context("the tab started the app and shows its list")?;
        ensure!(
            self.app_state().await? == LocalAppState::Ready,
            "the app isn't ready once its tab shows"
        );
        expect(item_link(&list, WING_BEATS)).to_be_visible().await?;
        for foreign in [FOG_SIGNAL, LOOSE_CHIME] {
            expect(item_link(&list, foreign))
                .to_have_count(0)
                .await
                .with_context(|| format!("birdsong's list leaves out {}", foreign.title))?;
        }
        self.screenshot("01-birdsong-tab").await?;
        if self.fixture.uses_stand_in() {
            list.get_by_role(AriaRole::Button, Some(named("Computers")))
                .click(None)
                .await?;
            expect_page(self.page)
                .to_have_url(&self.server.url("/home-phone"))
                .await?;
            self.page
                .locator(handles::APP_BAR_NAVIGATION.selector())
                .click(None)
                .await?;
            expect(item_link(&list, DAWN_CHORUS))
                .to_be_visible()
                .await?;
        }
        Ok(())
    }

    /// In an app of its own that holds only its pairing cookie, the running app's frame reopens
    /// under the new pairing once the app trades that cookie for a device credential, which revokes
    /// the cookie's pairing, rather than after a request under its old grant fails. The app
    /// that an earlier step started lets the frame show while the adoption is held.
    async fn frame_outlives_the_adoption(&self) -> Result<()> {
        let session = browser::open().await?;
        let outcome = self.adopt_under_a_shown_frame(&session.page).await;
        if outcome.is_err() {
            let _ = session
                .page
                .screenshot_to_file(&self.artifacts.join("failure-adoption.png"), None)
                .await;
        }
        let closed = session.close().await;
        outcome?;
        closed
    }

    async fn adopt_under_a_shown_frame(&self, page: &Page) -> Result<()> {
        let page_errors = watch_page_errors(page).await?;
        let expired = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&expired);
        page.on_response(move |response| {
            if response.status() == GONE {
                sink.lock().push(response.url().to_owned());
            }
            std::future::ready(Ok(()))
        })
        .await?;
        self.server.authorize_anew(page).await?;
        let adoption = HeldAdoption::hold(page).await?;
        let frame = tab_frame(page, BIRDSONG);
        tokio::time::timeout(ADOPTION_HOLD_MAX, async {
            page.goto(&self.server.url(&app_tab_path("bir")), None)
                .await?;
            expect(item_link(&frame, DAWN_CHORUS))
                .with_timeout(ADOPTION_HOLD_MAX)
                .to_be_visible()
                .await?;
            anyhow::Ok(())
        })
        .await
        .context("the running app's list didn't show while the adoption was held")??;
        let element = page.locator(tab_frame_selector(BIRDSONG));
        let grant_src = element
            .get_attribute("src")
            .await?
            .context("the frame has no address")?;
        adoption.release_and_wait().await?;
        let deadline = Instant::now() + FOLLOW_TIMEOUT;
        loop {
            let src = element.get_attribute("src").await?;
            if src.as_deref().is_some_and(|src| src != grant_src) {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "the frame stayed on the revoked pairing's grant"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        expect(item_link(&frame, DAWN_CHORUS))
            .with_timeout(START_TIMEOUT)
            .to_be_visible()
            .await
            .context("the frame works after the cookie's pairing is revoked")?;
        let expired = expired.lock().clone();
        ensure!(
            expired.is_empty(),
            "the frame used the revoked pairing's grant: {expired:?}"
        );
        ensure_no_page_errors(&page_errors)
    }

    async fn chromium_journey(&self) -> Result<()> {
        self.home_reopens_the_selected_context().await?;
        self.home_files_the_items().await?;
        self.item_opens_on_its_tab().await?;
        self.terminal_and_back_keeps_the_page(Engine::Chromium)
            .await?;
        self.page
            .goto(&self.server.url(&app_tab_path("bir")), None)
            .await?;
        self.list_link_reports_its_item(WING_BEATS).await?;
        self.reload_returns_to_the_reported_item(WING_BEATS).await?;
        self.loose_item_opens_the_screen().await
    }

    /// Without the activity stream, an item opens from the tab's list, which the tab shows since
    /// the app started.
    async fn webkit_journey(&self) -> Result<()> {
        self.list_link_reports_its_item(DAWN_CHORUS).await?;
        self.terminal_and_back_keeps_the_page(Engine::Webkit).await
    }

    /// Home's project button returns to the context last selected in the project, and the
    /// drawer selects the first context again for the steps that open items.
    async fn home_reopens_the_selected_context(&self) -> Result<()> {
        self.open_home().await?;
        self.home_project_button(LIGHTHOUSE).click(None).await?;
        self.expect_place("/workspaces/projects/lig/1/terminal", None)
            .await?;
        self.page
            .locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        self.page
            .get_by_role(AriaRole::Button, Some(named("Create session lighthouse-1")))
            .click(None)
            .await?;
        let selected = "/workspaces/projects/lig/2/terminal";
        self.expect_place(selected, None).await?;
        self.open_home().await?;
        self.home_project_button(LIGHTHOUSE).click(None).await?;
        self.expect_place(selected, None)
            .await
            .context("Home reopens the project's selected context")?;
        self.page
            .locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        self.page
            .locator(format!(
                r#".terminal-project-sessions :is([data-tab-name="{LIGHTHOUSE}"], [data-tab-name$=": {LIGHTHOUSE}"]) button"#
            ))
            .click(None)
            .await?;
        self.expect_place("/workspaces/projects/lig/1/terminal", None)
            .await
    }

    /// Home groups the profile's waiting items under their projects and files the rest under
    /// Other: those of birdsong, which the profile leaves out, and the loose folder's.
    async fn home_files_the_items(&self) -> Result<()> {
        self.open_home().await?;
        expect(self.page.locator(".app-item-row"))
            .with_timeout(FEED_TIMEOUT)
            .to_have_count(ITEMS.len())
            .await?;
        expect(self.page.locator(".details-project-name"))
            .to_have_count(2)
            .await?;
        expect(self.page.locator(".details-project-name").first())
            .to_have_text(LIGHTHOUSE)
            .await?;
        expect(self.page.locator(".details-project-name").last())
            .to_have_text("Other")
            .await?;
        self.screenshot("02-home-projects").await?;
        for (project, items) in [
            (LIGHTHOUSE, [FOG_SIGNAL, BEAM_SWEEP].as_slice()),
            ("Other", &[DAWN_CHORUS, WING_BEATS, LOOSE_CHIME]),
        ] {
            self.expect_home_project(project).await?;
            let rows = self
                .page
                .locator(".details-project")
                .filter(has_text(project))
                .locator(".app-item-row");
            expect(rows.clone())
                .to_have_count(items.len())
                .await
                .with_context(|| format!("{project} holds {} items", items.len()))?;
            for item in items {
                expect(rows.clone().filter(has_text(item.title)))
                    .to_be_visible()
                    .await
                    .with_context(|| format!("{} is filed under {project}", item.title))?;
            }
        }
        self.screenshot("03-home-other").await?;
        for route in ["/details", "/agents"] {
            self.page.goto(&self.server.url(route), None).await?;
            expect_page(self.page)
                .to_have_url(&self.server.url("/"))
                .await?;
            expect(self.page.locator(".app-item-row"))
                .with_timeout(FEED_TIMEOUT)
                .to_have_count(ITEMS.len())
                .await?;
        }
        Ok(())
    }

    /// An item Home files under Other still opens on the tab of the project its folder names.
    async fn item_opens_on_its_tab(&self) -> Result<()> {
        self.open_item(DAWN_CHORUS).await?;
        let link = self.fixture.link(DAWN_CHORUS);
        self.expect_place(&app_tab_path("bir"), Some(link))
            .await
            .context("the item opens on birdsong's app tab at its link")?;
        expect_frame_at(&self.tab_frame(BIRDSONG), link)
            .await
            .context("birdsong's frame shows the item's page")?;
        self.screenshot("04-item-in-birdsong-tab").await
    }

    /// Opening an item from the list birdsong's tab shows makes its page the tab's place.
    async fn list_link_reports_its_item(&self, item: Item) -> Result<()> {
        let frame = self.tab_frame(BIRDSONG);
        item_link(&frame, item)
            .click(None)
            .await
            .with_context(|| format!("opening {} from the tab's list", item.title))?;
        let link = self.fixture.link(item);
        expect_frame_at(&frame, link).await?;
        self.expect_place(&app_tab_path("bir"), Some(link))
            .await
            .context("the item's page reports its link")
    }

    /// The frame's document, with what its scripts hold, survives Terminal and back. The
    /// project's terminal connects where the engine has WebTransport, which terminal streams ride.
    async fn terminal_and_back_keeps_the_page(&self, engine: Engine) -> Result<()> {
        let frame = self.tab_frame(BIRDSONG);
        let marked: bool = frame
            .locator(":root")
            .evaluate(MARK_PAGE_SCRIPT, None::<()>)
            .await?;
        ensure!(marked, "the frame's page took no mark");
        self.open_section("Terminal").await?;
        if engine == Engine::Chromium {
            expect(self.page.locator(".terminal-status-announcement"))
                .with_timeout(FOLLOW_TIMEOUT)
                .to_have_text("Connected")
                .await
                .context("the project's terminal connects")?;
        }
        self.screenshot("05-terminal").await?;
        self.open_section(APP_NAME).await?;
        let kept: bool = frame
            .locator(":root")
            .evaluate(PAGE_MARKED_SCRIPT, None::<()>)
            .await?;
        ensure!(kept, "Terminal and back loaded the frame's page again");
        Ok(())
    }

    async fn reload_returns_to_the_reported_item(&self, item: Item) -> Result<()> {
        self.page.reload(None).await?;
        expect_frame_at(&self.tab_frame(BIRDSONG), self.fixture.link(item))
            .await
            .context("a reload returns to the item the frame reported")?;
        self.screenshot("06-after-reload").await
    }

    /// The loose folder's item opens on the app's own screen, and the header's button opens the
    /// full list there.
    async fn loose_item_opens_the_screen(&self) -> Result<()> {
        self.open_home().await?;
        self.expect_home_project("Other").await?;
        self.open_item(LOOSE_CHIME).await?;
        let link = self.fixture.link(LOOSE_CHIME);
        self.expect_place(&format!("/apps/{APP_ID}"), Some(link))
            .await?;
        expect_frame_at(&self.screen_frame(), link).await?;
        self.screenshot("07-loose-item-on-screen").await?;
        self.page.goto(&self.server.url("/"), None).await?;
        self.expect_place(&format!("/apps/{APP_ID}"), Some(link))
            .await
            .context("a launch at Home returns to the app's screen")?;
        expect_frame_at(&self.screen_frame(), link).await?;
        self.page
            .locator(handles::APP_BAR_NAVIGATION.selector())
            .click(None)
            .await?;
        let app_button = self.page.locator(".details-app-button button");
        expect(app_button.locator(".details-app-count"))
            .with_timeout(FOLLOW_TIMEOUT)
            .to_have_text(&ITEMS.len().to_string())
            .await
            .context("the header's button counts the waiting items")?;
        app_button.click(None).await?;
        expect_page(self.page)
            .to_have_url(&self.server.url(&format!("/apps/{APP_ID}")))
            .await?;
        let list = self.screen_frame();
        for item in ITEMS {
            expect(item_link(&list, item))
                .with_timeout(START_TIMEOUT)
                .to_be_visible()
                .await
                .with_context(|| format!("the full list holds {}", item.title))?;
        }
        self.screenshot("08-full-list").await
    }

    async fn app_state(&self) -> Result<LocalAppState> {
        let listing = self
            .server
            .client()
            .await?
            .apps()
            .list_apps(request(ListAppsRequest {}))
            .await?
            .into_inner();
        Ok(listing
            .apps
            .first()
            .context("the server lists no app")?
            .state())
    }

    async fn open_section(&self, label: &str) -> Result<()> {
        self.page
            .locator(".ui-tab-rail-drawer-trigger")
            .click(None)
            .await?;
        let mode = self
            .page
            .locator(".terminal-drawer-mode")
            .filter(has_text(label));
        mode.click(None).await?;
        expect(mode)
            .to_have_attribute("aria-pressed", "true")
            .await?;
        Ok(())
    }

    async fn open_home(&self) -> Result<()> {
        self.page
            .locator(handles::TERMINAL_PICKER_NAVIGATION.selector())
            .click(None)
            .await?;
        expect(self.page.locator(".details-project").first())
            .with_timeout(FOLLOW_TIMEOUT)
            .to_be_visible()
            .await?;
        Ok(())
    }

    async fn expect_home_project(&self, name: &str) -> Result<()> {
        expect(
            self.page
                .locator(".details-project")
                .filter(has_text(name))
                .locator(".details-project-entries"),
        )
        .with_timeout(FOLLOW_TIMEOUT)
        .to_be_visible()
        .await?;
        Ok(())
    }

    /// The Home button that opens the project `name` at its selected context.
    fn home_project_button(&self, name: &str) -> Locator {
        self.page
            .locator(".details-project")
            .locator(handles::SESSION_BUTTON.selector())
            .filter(has_text(name))
    }

    async fn open_item(&self, item: Item) -> Result<()> {
        self.page
            .locator(".app-item-row")
            .filter(has_text(item.title))
            .locator(".list-row")
            .click(None)
            .await?;
        Ok(())
    }

    /// The app frame in the panel of the session `context`, which the panel names with its
    /// machine, as `<machine>: <session>`, once the box names itself.
    fn tab_frame(&self, context: &str) -> FrameLocator {
        tab_frame(self.page, context)
    }

    fn screen_frame(&self) -> FrameLocator {
        self.page
            .frame_locator(format!("{} iframe:visible", handles::APP_FRAME.selector()).as_str())
    }

    /// Waits until the page shows `path`, whose workspace slot may name the server's machine, as
    /// the app names a context once it learns the machine's name, with `link` as its app link.
    async fn expect_place(&self, path: &str, link: Option<&AppLink>) -> Result<()> {
        let accepted = [
            self.server.url(path),
            self.server.url(&machine_slot_path(path)),
        ];
        let expected_link = link.map(AsRef::as_ref);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let url = self.page.url();
            let (shown, query) = url.split_once('?').unwrap_or((&url, ""));
            if accepted.iter().any(|accepted| accepted == shown)
                && link_parameter(query).as_deref() == expected_link
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!(
                    "expected the page at {accepted:?} with the link {expected_link:?}, but it showed {url}"
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn screenshot(&self, name: &str) -> Result<()> {
        self.page
            .screenshot_to_file(&self.artifacts.join(format!("{name}.png")), None)
            .await?;
        Ok(())
    }
}

async fn watch_page_errors(page: &Page) -> Result<Arc<Mutex<Vec<String>>>> {
    let page_errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&page_errors);
    page.on_pageerror(move |error| {
        sink.lock().push(error);
        std::future::ready(Ok(()))
    })
    .await?;
    Ok(page_errors)
}

fn ensure_no_page_errors(page_errors: &Mutex<Vec<String>>) -> Result<()> {
    let errors = page_errors.lock().clone();
    ensure!(errors.is_empty(), "the page threw: {errors:?}");
    Ok(())
}

/// Waits until the frame's document is the app's page at `link`.
async fn expect_frame_at(frame: &FrameLocator, link: &AppLink) -> Result<()> {
    let expected = format!("/{link}");
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        // A document that is still loading answers nothing, or an error.
        let location = tokio::time::timeout(
            Duration::from_secs(2),
            frame
                .locator(":root")
                .evaluate::<String, ()>(FRAME_LOCATION_SCRIPT, None),
        )
        .await;
        let shown = match location {
            Ok(Ok(location)) => Some(location),
            Ok(Err(_)) | Err(_) => None,
        };
        if shown
            .as_deref()
            .is_some_and(|shown| shown.ends_with(&expected))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("the frame never showed the app at {link:?}; it last showed {shown:?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The decoded `link` parameter of the page's query, if any.
fn link_parameter(query: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("link="))
        .and_then(stand_in::percent_decode)
}

fn named(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

fn has_text(text: &str) -> FilterOptions {
    FilterOptions::default().has_text(text)
}

/// The list's link to `item`, which its title names.
fn item_link(frame: &FrameLocator, item: Item) -> Locator {
    frame
        .get_by_role(AriaRole::Link, None)
        .filter(has_text(item.title))
}

fn tab_frame(page: &Page, context: &str) -> FrameLocator {
    page.frame_locator(tab_frame_selector(context).as_str())
}

fn tab_frame_selector(context: &str) -> String {
    format!(
        r#".terminal-session-panel:is([data-context-name="{context}"], [data-context-name$=": {context}"]) {} iframe"#,
        handles::APP_FRAME.selector()
    )
}

/// The app's section in the first context of the project whose lowercase ID is `project`.
fn app_tab_path(project: &str) -> String {
    format!("/workspaces/projects/{project}/1/apps/{APP_ID}")
}

/// `path` with its workspace slot naming the server's machine, such as `benchmark-host:2` for `2`.
fn machine_slot_path(path: &str) -> String {
    let mut segments: Vec<String> = path.split('/').map(str::to_owned).collect();
    if let Some(slot) = segments.get_mut(4) {
        *slot = format!("{}:{slot}", app::MACHINE_NAME);
    }
    segments.join("/")
}
