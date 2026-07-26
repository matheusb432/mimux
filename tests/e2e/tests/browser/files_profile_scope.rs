//! Profile-scoped Files navigation and the active profile's header control.

use std::path::Path;

use anyhow::Result;
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Locator, Page, Viewport, WaitForOptions, WaitForState},
};
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    fixtures::{self, RepositoryRow},
    handles, poll,
};

use crate::support::{Spec, expect_texts, filter_has_text, get_button};

const HOLD_FILE_REQUESTS: &str = r"
    const nativeFetch = window.fetch.bind(window);
    const newHoldState = () => ({
        requestCount: 0,
        requestHoldId: 0,
        requestHeldId: 0,
        requestCompletedId: 0,
        releaseRequest: null,
        completionPromise: null,
    });
    const holdStates = {
        patch: newHoldState(),
        path: newHoldState(),
        root: newHoldState(),
    };
    window.__fileRequestHolds = holdStates;
    window.__holdFileRequest = (kind) => {
        const state = holdStates[kind];
        if (state.requestHoldId !== 0 || state.releaseRequest !== null) {
            throw new Error(`${kind} request already held`);
        }
        const requestId = state.requestCount + 1;
        state.requestHoldId = requestId;
        state.requestHeldId = 0;
        state.releaseRequest = null;
        state.completionPromise = null;
        return requestId;
    };
    window.__releaseFileRequest = async (kind, requestId) => {
        const state = holdStates[kind];
        if (state.requestHeldId !== requestId
            || typeof state.releaseRequest !== 'function'
            || !(state.completionPromise instanceof Promise)) {
            throw new Error(`${kind} request ${requestId} is not held`);
        }
        const completionPromise = state.completionPromise;
        state.releaseRequest();
        await completionPromise;
        await new Promise((resolve) => {
            requestAnimationFrame(() => requestAnimationFrame(resolve));
        });
        return state.requestCompletedId;
    };
    const fetchHeld = async (state, args) => {
        const requestId = ++state.requestCount;
        if (state.requestHoldId !== requestId) {
            return nativeFetch(...args);
        }
        state.requestHoldId = 0;
        state.requestHeldId = requestId;
        let releaseRequest;
        const releasePromise = new Promise((resolve) => { releaseRequest = resolve; });
        state.releaseRequest = releaseRequest;
        let completeRequest;
        state.completionPromise = new Promise((resolve) => { completeRequest = resolve; });
        await releasePromise;
        const response = await nativeFetch(...args);
        await response.clone().json();
        state.requestCompletedId = requestId;
        state.releaseRequest = null;
        completeRequest();
        return response;
    };
    window.fetch = async (...args) => {
        const request = args[0] instanceof Request ? args[0] : new Request(...args);
        const url = new URL(request.url);
        const isFileAccessPatch = request.method === 'PATCH'
            && url.pathname.endsWith('/file-access');
        const isPathList = request.method === 'GET'
            && url.pathname === '/fs/v2/list'
            && url.searchParams.has('path');
        const isRootList = request.method === 'GET'
            && url.pathname === '/fs/v2/list'
            && !url.searchParams.has('path');
        if (isFileAccessPatch) {
            return fetchHeld(holdStates.patch, args);
        }
        if (isPathList) {
            return fetchHeld(holdStates.path, args);
        }
        if (isRootList) {
            return fetchHeld(holdStates.root, args);
        }
        return nativeFetch(...args);
    };
";

struct ProfileScopeFixture {
    root: tempfile::TempDir,
    outside_file: std::path::PathBuf,
    repositories: [RepositoryRow; 3],
}

fn profile_scope_fixture() -> Result<ProfileScopeFixture> {
    let root = tempfile::tempdir()?;
    let project_b = root.path().join("project-b");
    let project_a = root.path().join("project-a");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(project_b.join("nested"))?;
    std::fs::create_dir(&project_a)?;
    std::fs::create_dir(&outside)?;
    std::fs::write(project_b.join("nested/inside.txt"), "inside project B\n")?;
    let outside_file = outside.join("outside.txt");
    std::fs::write(&outside_file, "outside profile roots\n")?;

    let repositories = [
        RepositoryRow {
            path: project_b.clone(),
            code: String::new(),
            slug: "project-b".into(),
        },
        RepositoryRow {
            path: project_a,
            code: String::new(),
            slug: "project-a".into(),
        },
        RepositoryRow {
            path: outside,
            code: String::new(),
            slug: "outside".into(),
        },
    ];

    Ok(ProfileScopeFixture {
        root,
        outside_file,
        repositories,
    })
}

fn project_button(page: &Page, label: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(format!("{label}/"))),
    )
}

fn tab_profiles_button(page: &Page) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Tab profiles")),
    )
}

async fn expect_project_order(page: &Page, labels: &[&str]) -> Result<()> {
    let buttons = page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("project-")),
    );
    poll::until("ordered project rows", poll::TIMEOUT, || async {
        let seen = buttons.all_text_contents().await?;
        let seen = seen
            .iter()
            .map(|text| {
                text.trim()
                    .trim_end_matches('\u{203a}')
                    .trim()
                    .trim_end_matches('/')
            })
            .collect::<Vec<_>>();
        Ok(seen == labels)
    })
    .await
}

#[derive(Clone, Copy)]
enum HeldFileRequest {
    Patch,
    PathList,
    RootList,
}

impl HeldFileRequest {
    const fn key(self) -> &'static str {
        match self {
            Self::Patch => "patch",
            Self::PathList => "path",
            Self::RootList => "root",
        }
    }
}

async fn hold_next_file_request(page: &Page, request: HeldFileRequest) -> Result<u64> {
    let expression = format!("() => window.__holdFileRequest('{}')", request.key());
    page.evaluate(&expression, None::<&()>)
        .await
        .map_err(Into::into)
}

async fn wait_for_held_file_request(
    page: &Page,
    request: HeldFileRequest,
    request_id: u64,
) -> Result<()> {
    let description = format!("held {} request {request_id}", request.key());
    let expression = format!(
        "() => window.__fileRequestHolds.{}.requestHeldId === {request_id}",
        request.key()
    );
    poll::until(&description, poll::TIMEOUT, || async {
        page.evaluate(&expression, None::<&()>)
            .await
            .map_err(Into::into)
    })
    .await
}

async fn release_file_request(
    page: &Page,
    request: HeldFileRequest,
    request_id: u64,
) -> Result<()> {
    let expression = format!(
        "async () => window.__releaseFileRequest('{}', {request_id})",
        request.key()
    );
    let completed_request_id: u64 = page.evaluate(&expression, None::<&()>).await?;
    anyhow::ensure!(
        completed_request_id == request_id,
        "{} request {request_id} returned after request {completed_request_id}",
        request.key()
    );
    Ok(())
}

async fn release_path_list(page: &Page, request_id: u64) -> Result<()> {
    release_file_request(page, HeldFileRequest::PathList, request_id).await
}

async fn release_root_list(page: &Page, request_id: u64) -> Result<()> {
    release_file_request(page, HeldFileRequest::RootList, request_id).await
}

async fn release_file_access(page: &Page, request_id: u64) -> Result<()> {
    release_file_request(page, HeldFileRequest::Patch, request_id).await
}

struct HeldAccessChange {
    patch_request_id: u64,
    path_list_request_id: u64,
}

async fn expect_active_aria_label(page: &Page, expected: &str) -> Result<()> {
    let actual: Option<String> = page
        .evaluate(
            "() => document.activeElement?.getAttribute('aria-label')",
            None::<&()>,
        )
        .await?;
    anyhow::ensure!(
        actual.as_deref() == Some(expected),
        "active element label was {actual:?}, expected {expected:?}"
    );
    Ok(())
}

async fn assert_restricted_profile_navigation(page: &Page, outside_file: &Path) -> Result<()> {
    expect_project_order(page, &["project-b", "project-a"]).await?;
    expect(filter_has_text(
        &page.locator(handles::FILES_ROW),
        "outside",
    ))
    .to_have_count(0)
    .await?;

    filter_has_text(&page.locator(handles::FILES_ROW), "project-b/")
        .click(None)
        .await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["project-b"]).await?;
    expect(filter_has_text(&page.locator(handles::FILES_ROW), ".."))
        .to_have_count(0)
        .await?;

    filter_has_text(&page.locator(handles::FILES_ROW), "nested/")
        .click(None)
        .await?;
    expect_texts(
        &page.locator(handles::FILES_CRUMB),
        &["project-b", "nested"],
    )
    .await?;
    filter_has_text(&page.locator(handles::FILES_ROW), "..")
        .click(None)
        .await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["project-b"]).await?;
    expect(filter_has_text(&page.locator(handles::FILES_ROW), ".."))
        .to_have_count(0)
        .await?;

    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    search.fill(&outside_file.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    expect(page.get_by_text("access denied", true))
        .to_be_visible()
        .await?;
    page.locator(handles::APPBAR_NAV).click(None).await?;
    Ok(())
}

async fn assert_options_keyboard_and_dismissal(page: &Page) -> Result<()> {
    get_button(page, "Search files").focus().await?;
    page.keyboard().press("Tab", None).await?;
    let trigger = get_button(page, "Files options");
    expect_active_aria_label(page, "Files options").await?;
    let focus_visible: bool = page
        .evaluate(
            "() => document.activeElement?.matches(':focus-visible') === true",
            None::<&()>,
        )
        .await?;
    anyhow::ensure!(focus_visible, "Files options keyboard focus is not visible");

    page.keyboard().press("Enter", None).await?;
    expect(trigger.clone())
        .to_have_attribute("aria-expanded", "true")
        .await?;
    expect(trigger.clone())
        .to_have_attribute("aria-controls", "files-options-menu")
        .await?;
    page.keyboard().press("Tab", None).await?;
    expect_active_aria_label(page, "Allow all files for work").await?;
    let focus_visible: bool = page
        .evaluate(
            "() => document.activeElement?.matches(':focus-visible') === true",
            None::<&()>,
        )
        .await?;
    anyhow::ensure!(focus_visible, "All files keyboard focus is not visible");

    page.keyboard().press("Escape", None).await?;
    expect(trigger.clone())
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect_active_aria_label(page, "Files options").await?;
    expect(page.locator("#files-options-menu"))
        .to_have_count(0)
        .await?;

    page.keyboard().press("Enter", None).await?;
    expect(trigger.clone())
        .to_have_attribute("aria-expanded", "true")
        .await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect(trigger)
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect(page.locator("#files-options-menu"))
        .to_have_count(0)
        .await?;
    Ok(())
}

async fn switch_active_profile(page: &Page, profile: &str) -> Result<()> {
    let files_options = get_button(page, "Files options");
    if files_options.count().await? == 1 {
        files_options.click(None).await?;
    }
    get_button(page, "Settings").click(None).await?;
    tab_profiles_button(page).click(None).await?;
    get_button(page, &format!("Set {profile} active"))
        .click(None)
        .await?;
    expect(get_button(page, &format!("Set {profile} active")))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    expect(page.get_by_text(&format!("Switched to \"{profile}\""), true))
        .to_be_visible()
        .await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    Ok(())
}

async fn assert_access_key_navigation(page: &Page, project_a: &Path) -> Result<()> {
    page.locator(handles::TERMINAL_TAB_BUTTON)
        .click(None)
        .await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["project-b"]).await?;

    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    let path_list_request_id = hold_next_file_request(page, HeldFileRequest::PathList).await?;
    search.fill(&project_a.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    expect(search).to_be_disabled().await?;
    wait_for_held_file_request(page, HeldFileRequest::PathList, path_list_request_id).await?;
    page.locator(handles::TERMINAL_TAB_BUTTON)
        .click(None)
        .await?;
    switch_active_profile(page, "personal").await?;
    expect(page.get_by_text("No project folders in the active tab profile.", true))
        .to_be_visible()
        .await?;
    release_path_list(page, path_list_request_id).await?;
    expect(page.get_by_text("No project folders in the active tab profile.", true))
        .to_be_visible()
        .await?;

    switch_active_profile(page, "work").await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;
    Ok(())
}

async fn start_held_file_access_with_search(
    page: &Page,
    project_a: &Path,
) -> Result<HeldAccessChange> {
    get_button(page, "Files options").click(None).await?;
    let all_files = get_button(page, "Allow all files for work");
    expect(all_files.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect(all_files.get_by_text("work", true))
        .to_be_visible()
        .await?;
    let patch_request_id = hold_next_file_request(page, HeldFileRequest::Patch).await?;
    all_files.click(None).await?;
    wait_for_held_file_request(page, HeldFileRequest::Patch, patch_request_id).await?;
    expect(all_files.clone()).to_be_disabled().await?;
    expect(all_files.clone())
        .to_have_attribute("aria-busy", "true")
        .await?;
    expect(all_files.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;

    get_button(page, "Files options").click(None).await?;
    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    let path_list_request_id = hold_next_file_request(page, HeldFileRequest::PathList).await?;
    search.fill(&project_a.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    expect(search.clone()).to_be_disabled().await?;
    wait_for_held_file_request(page, HeldFileRequest::PathList, path_list_request_id).await?;
    Ok(HeldAccessChange {
        patch_request_id,
        path_list_request_id,
    })
}

async fn confirm_all_files_without_stale_state(page: &Page, held: HeldAccessChange) -> Result<()> {
    let root_list_request_id = hold_next_file_request(page, HeldFileRequest::RootList).await?;
    release_file_access(page, held.patch_request_id).await?;
    wait_for_held_file_request(page, HeldFileRequest::RootList, root_list_request_id).await?;

    expect(page.locator(handles::FILES_CRUMB))
        .to_have_count(0)
        .await?;
    expect(project_button(page, "project-b"))
        .to_have_count(0)
        .await?;
    expect(project_button(page, "project-a"))
        .to_have_count(0)
        .await?;
    expect(get_button(page, "Search files"))
        .to_be_visible()
        .await?;

    release_path_list(page, held.path_list_request_id).await?;
    expect(get_button(page, "Search files"))
        .to_be_visible()
        .await?;
    get_button(page, "Search files").click(None).await?;
    let search_reset = page.locator(handles::FILES_SEARCH_INPUT);
    expect(search_reset.clone()).to_be_enabled().await?;
    expect(search_reset).to_have_value("").await?;
    get_button(page, "Close file search").click(None).await?;

    release_root_list(page, root_list_request_id).await?;
    filter_has_text(&page.locator(handles::FILES_ROW), "outside/")
        .wait_for(
            WaitForOptions::builder()
                .state(WaitForState::Visible)
                .build(),
        )
        .await?;
    get_button(page, "Files options").click(None).await?;
    expect(get_button(page, "Allow all files for work"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    get_button(page, "Files options").click(None).await?;
    Ok(())
}

async fn assert_all_files_access_and_disable(page: &Page, outside_file: &Path) -> Result<()> {
    get_button(page, "Search files").click(None).await?;
    let search_outside = page.locator(handles::FILES_SEARCH_INPUT);
    search_outside
        .fill(&outside_file.to_string_lossy(), None)
        .await?;
    search_outside.press("Enter", None).await?;
    expect(page.locator(handles::FILES_PRE))
        .to_contain_text("outside profile roots")
        .await?;
    page.locator(handles::APPBAR_NAV).click(None).await?;

    get_button(page, "Files options").click(None).await?;
    get_button(page, "Allow all files for work")
        .click(None)
        .await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;
    get_button(page, "Files options").click(None).await?;
    expect(get_button(page, "Allow all files for work"))
        .to_have_attribute("aria-pressed", "false")
        .await?;
    get_button(page, "Files options").click(None).await?;

    page.reload(None).await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;
    get_button(page, "Files options").click(None).await?;
    expect(get_button(page, "Allow all files for work"))
        .to_have_attribute("aria-pressed", "false")
        .await?;
    Ok(())
}

#[tokio::test]
async fn active_profile_roots_bound_navigation_and_follow_the_confirmed_header_setting()
-> Result<()> {
    let Some(spec) = Spec::start("files_profile_scope").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(HOLD_FILE_REQUESTS)
            .await?;
        let fixture = profile_scope_fixture()?;
        let home = fixture.root.path().to_path_buf();
        let server = app::start(ServerOptions {
            cwd: Some(home.clone()),
            home: Some(home),
            loom: Some(fixtures::loom(&fixture.repositories)?),
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: vec!["project-b".into(), "project-a".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        reqwest::Client::new()
            .post(server.url("/tab-profiles"))
            .json(&serde_json::json!({ "name": "personal" }))
            .send()
            .await?
            .error_for_status()?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        assert_restricted_profile_navigation(page, &fixture.outside_file).await?;
        assert_options_keyboard_and_dismissal(page).await?;
        let project_a = fixture.root.path().join("project-a");
        assert_access_key_navigation(page, &project_a).await?;
        let held = start_held_file_access_with_search(page, &project_a).await?;
        confirm_all_files_without_stale_state(page, held).await?;
        assert_all_files_access_and_disable(page, &fixture.outside_file).await?;

        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_without_matching_projects_explains_the_empty_root() -> Result<()> {
    let Some(spec) = Spec::start("files_profile_scope_empty").await? else {
        return Ok(());
    };

    let outcome = async {
        let fixture = profile_scope_fixture()?;
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom(&fixture.repositories)?),
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: vec!["missing-project".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text("No project folders in the active tab profile.", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Add tracked projects in Settings.", true))
            .to_be_visible()
            .await?;
        get_button(page, "Open Settings").click(None).await?;
        expect(tab_profiles_button(page)).to_be_visible().await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text("No project folders in the active tab profile.", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Add tracked projects in Settings.", true))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn missing_active_profile_explains_how_to_recover() -> Result<()> {
    let Some(spec) = Spec::start("files_profile_scope_no_active").await? else {
        return Ok(());
    };

    let outcome = async {
        let fixture = profile_scope_fixture()?;
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom(&fixture.repositories)?),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text(
            "No active tab profile. Choose one in Settings to browse project folders.",
            true,
        ))
        .to_be_visible()
        .await?;
        get_button(page, "Files options").click(None).await?;
        let all_files = get_button(page, "Allow all files");
        expect(all_files.clone()).to_be_disabled().await?;
        expect(all_files.get_by_text("No active profile", true))
            .to_be_visible()
            .await?;
        get_button(page, "Files options").click(None).await?;
        get_button(page, "Open Settings").click(None).await?;
        expect(tab_profiles_button(page)).to_be_visible().await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text(
            "No active tab profile. Choose one in Settings to browse project folders.",
            true,
        ))
        .to_be_visible()
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_roots_and_header_setting_render_at_desktop_viewport() -> Result<()> {
    let Some(spec) = Spec::start_with("files_profile_scope_desktop", |options| {
        options
            .viewport(Viewport {
                width: 1280,
                height: 720,
            })
            .has_touch(false)
            .is_mobile(false)
    })
    .await?
    else {
        return Ok(());
    };
    let fixture = profile_scope_fixture()?;
    let fixture_root = fixture.root.path().to_path_buf();
    let server = app::start(ServerOptions {
        cwd: Some(fixture_root.clone()),
        home: Some(fixture_root),
        loom: Some(fixtures::loom(&fixture.repositories)?),
        tab_profile: Some(TabProfileSeed {
            profile: "work".into(),
            tabs: vec!["project-b".into(), "project-a".into()],
            all_files_enabled: false,
        }),
        ..ServerOptions::default()
    })
    .await?;
    let page = &spec.session.page;

    let outcome = async {
        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect_project_order(page, &["project-b", "project-a"]).await?;
        get_button(page, "Files options").click(None).await?;
        let control = get_button(page, "Allow all files for work");
        expect(control.clone()).to_be_visible().await?;
        expect(control.clone())
            .to_have_attribute("aria-pressed", "false")
            .await?;
        let menu_bounds = page
            .locator("#files-options-menu")
            .bounding_box()
            .await?
            .ok_or_else(|| anyhow::anyhow!("desktop Files options has no layout box"))?;
        anyhow::ensure!(menu_bounds.width >= 200.0, "desktop menu is too narrow");
        anyhow::ensure!(
            menu_bounds.x >= 0.0 && menu_bounds.x + menu_bounds.width <= 1280.0,
            "desktop menu overflows horizontally"
        );
        control.click(None).await?;
        expect(page.locator(handles::FILES_CRUMB).nth(0))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::FILES_ROW))
            .to_have_count(4)
            .await?;
        expect(project_button(page, "project-b"))
            .to_be_visible()
            .await?;
        expect(project_button(page, "project-a"))
            .to_be_visible()
            .await?;
        expect(project_button(page, "outside"))
            .to_be_visible()
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator("#files-options-menu"))
            .to_have_count(0)
            .await?;
        get_button(page, "Files options").click(None).await?;
        expect(get_button(page, "Allow all files for work"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
