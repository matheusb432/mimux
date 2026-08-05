//! Profile-scoped Files navigation and the active profile's header control.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    fixtures::{self, ProjectRow},
    handles, poll,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Locator, Page, WaitForOptions, WaitForState},
};

use crate::support::{Spec, attribute_values, expect_texts, filter_has_text, get_button};

#[derive(Default)]
struct FileRequestSlot {
    request_count: AtomicU64,
    request_hold_id: AtomicU64,
    request_held_id: AtomicU64,
    request_completed_id: AtomicU64,
    release_request: tokio::sync::Notify,
}

#[derive(Clone, Default)]
struct FileRequestControl {
    patch: Arc<FileRequestSlot>,
    path: Arc<FileRequestSlot>,
    root: Arc<FileRequestSlot>,
}

struct ProfileScopeFixture {
    root: tempfile::TempDir,
    outside_file: std::path::PathBuf,
    projects: [ProjectRow; 3],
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

    let projects = [
        ProjectRow {
            path: project_b.clone(),
            code: "TERMINAL-B".into(),
            slug: "project-b".into(),
        },
        ProjectRow {
            path: project_a,
            code: "TERMINAL-A".into(),
            slug: "project-a".into(),
        },
        ProjectRow {
            path: outside,
            code: String::new(),
            slug: "outside".into(),
        },
    ];

    Ok(ProfileScopeFixture {
        root,
        outside_file,
        projects,
    })
}

fn project_button(page: &Page, label: &str) -> Locator {
    page.locator(handles::file_row(label))
}

fn profiles_button(page: &Page) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Profiles")),
    )
}

async fn expect_project_order(page: &Page, labels: &[&str]) -> Result<()> {
    let buttons = page.locator(format!(
        "{}[data-file-name^=\"project-\"]",
        handles::FILES_ROW.selector()
    ));
    poll::until("ordered project rows", poll::TIMEOUT, || async {
        let seen = attribute_values(&buttons, "data-file-name").await?;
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
    fn key(self) -> &'static str {
        match self {
            Self::Patch => "patch",
            Self::PathList => "path",
            Self::RootList => "root",
        }
    }
}

impl FileRequestControl {
    fn slot(&self, request: HeldFileRequest) -> Arc<FileRequestSlot> {
        match request {
            HeldFileRequest::Patch => Arc::clone(&self.patch),
            HeldFileRequest::PathList => Arc::clone(&self.path),
            HeldFileRequest::RootList => Arc::clone(&self.root),
        }
    }
}

async fn control_file_requests(page: &Page, control: FileRequestControl) -> Result<()> {
    page.route("**/*", move |route| {
        let control = control.clone();
        async move {
            let request = route.request();
            let slot = if request.method() == "PATCH" && request.url().ends_with("/file-access") {
                Some(Arc::clone(&control.patch))
            } else if request.method() == "GET"
                && request.url().contains("/fs/v2/list")
                && request.url().contains("?path=")
            {
                Some(Arc::clone(&control.path))
            } else if request.method() == "GET"
                && request.url().contains("/fs/v2/list")
                && !request.url().contains("?path=")
            {
                Some(Arc::clone(&control.root))
            } else {
                None
            };
            let Some(slot) = slot else {
                return route.continue_(None).await;
            };
            let request_id = slot.request_count.fetch_add(1, Ordering::SeqCst) + 1;
            if slot
                .request_hold_id
                .compare_exchange(request_id, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return route.continue_(None).await;
            }
            slot.request_held_id.store(request_id, Ordering::SeqCst);
            slot.release_request.notified().await;
            route.continue_(None).await?;
            slot.request_completed_id
                .store(request_id, Ordering::SeqCst);
            Ok(())
        }
    })
    .await?;
    Ok(())
}

fn hold_next_file_request(control: &FileRequestControl, request: HeldFileRequest) -> Result<u64> {
    let slot = control.slot(request);
    let request_id = slot.request_count.load(Ordering::SeqCst) + 1;
    anyhow::ensure!(
        slot.request_hold_id
            .compare_exchange(0, request_id, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok(),
        "{} request is already held",
        request.key()
    );
    Ok(request_id)
}

async fn wait_for_held_file_request(
    control: &FileRequestControl,
    request: HeldFileRequest,
    request_id: u64,
) -> Result<()> {
    let description = format!("held {} request {request_id}", request.key());
    let slot = control.slot(request);
    poll::until(&description, poll::TIMEOUT, || async {
        Ok(slot.request_held_id.load(Ordering::SeqCst) == request_id)
    })
    .await
}

async fn release_file_request(
    control: &FileRequestControl,
    request: HeldFileRequest,
    request_id: u64,
) -> Result<()> {
    anyhow::ensure!(
        control.slot(request).request_held_id.load(Ordering::SeqCst) == request_id,
        "{} request {request_id} is not held",
        request.key()
    );
    let slot = control.slot(request);
    slot.release_request.notify_one();
    poll::until(
        &format!("{} request {request_id} to complete", request.key()),
        poll::TIMEOUT,
        || async { Ok(slot.request_completed_id.load(Ordering::SeqCst) == request_id) },
    )
    .await
}

async fn release_path_list(control: &FileRequestControl, request_id: u64) -> Result<()> {
    release_file_request(control, HeldFileRequest::PathList, request_id).await
}

async fn release_root_list(control: &FileRequestControl, request_id: u64) -> Result<()> {
    release_file_request(control, HeldFileRequest::RootList, request_id).await
}

async fn release_file_access(control: &FileRequestControl, request_id: u64) -> Result<()> {
    release_file_request(control, HeldFileRequest::Patch, request_id).await
}

struct HeldAccessChange {
    patch_request_id: u64,
    path_list_request_id: u64,
}

async fn expect_active_aria_label(page: &Page, expected: &str) -> Result<()> {
    let target = page.locator(format!("[aria-label=\"{expected}\"]"));
    let result = poll::until(
        &format!("{expected} to receive focus"),
        poll::TIMEOUT,
        || {
            let target = target.clone();
            async move { target.is_focused().await.map_err(Into::into) }
        },
    )
    .await;
    if let Err(error) = result {
        let mut focused_labels = Vec::new();
        for button in page.locator("button:focus").all().await? {
            focused_labels.push(button.get_attribute("aria-label").await?);
        }
        return Err(error.context(format!("focused buttons: {focused_labels:?}")));
    }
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

    page.locator(handles::file_row("project-b"))
        .click(None)
        .await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["work", "project-b"]).await?;
    expect(page.locator(handles::APPBAR_NAV))
        .to_be_visible()
        .await?;
    page.locator(handles::APPBAR_NAV).click(None).await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;
    page.locator(handles::file_row("project-b"))
        .click(None)
        .await?;

    page.locator(handles::file_row("nested"))
        .click(None)
        .await?;
    expect_texts(
        &page.locator(handles::FILES_CRUMB),
        &["work", "project-b", "nested"],
    )
    .await?;
    page.locator(handles::APPBAR_NAV).click(None).await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["work", "project-b"]).await?;
    expect(page.locator(handles::APPBAR_NAV))
        .to_be_visible()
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
    expect(page.locator("[aria-label=\"Files options\"]:focus-visible"))
        .to_have_count(1)
        .await?;

    page.keyboard().press("Enter", None).await?;
    expect(trigger.clone())
        .to_have_attribute("aria-expanded", "true")
        .await?;
    expect(trigger.clone())
        .to_have_attribute("aria-controls", handles::FILES_OPTIONS_MENU_ID)
        .await?;
    expect(get_button(page, "Allow all files for work"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Tab", None).await?;
    expect_active_aria_label(page, "Allow all files for work").await?;
    expect(page.locator("[aria-label=\"Allow all files for work\"]:focus-visible"))
        .to_have_count(1)
        .await?;

    page.keyboard().press("Escape", None).await?;
    expect(trigger.clone())
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect_active_aria_label(page, "Files options").await?;
    expect(page.locator(handles::FILES_OPTIONS_MENU))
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
    expect(page.locator(handles::FILES_OPTIONS_MENU))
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
    profiles_button(page).click(None).await?;
    page.locator(handles::profile_trigger(profile))
        .click(None)
        .await?;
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

async fn assert_access_key_navigation(
    page: &Page,
    project_a: &Path,
    control: &FileRequestControl,
) -> Result<()> {
    page.locator(handles::TERMINAL_TAB_BUTTON)
        .click(None)
        .await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect_texts(&page.locator(handles::FILES_CRUMB), &["work", "project-b"]).await?;

    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    let path_list_request_id = hold_next_file_request(control, HeldFileRequest::PathList)?;
    search.fill(&project_a.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    expect(search).to_be_disabled().await?;
    wait_for_held_file_request(control, HeldFileRequest::PathList, path_list_request_id).await?;
    page.locator(handles::TERMINAL_TAB_BUTTON)
        .click(None)
        .await?;
    switch_active_profile(page, "personal").await?;
    expect(page.get_by_text("No project folders in the active profile.", true))
        .to_be_visible()
        .await?;
    release_path_list(control, path_list_request_id).await?;
    expect(page.get_by_text("No project folders in the active profile.", true))
        .to_be_visible()
        .await?;

    switch_active_profile(page, "work").await?;
    expect_project_order(page, &["project-b", "project-a"]).await?;
    Ok(())
}

async fn start_held_file_access_with_search(
    page: &Page,
    project_a: &Path,
    control: &FileRequestControl,
) -> Result<HeldAccessChange> {
    get_button(page, "Files options").click(None).await?;
    let all_files = get_button(page, "Allow all files for work");
    expect(all_files.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect(all_files.get_by_text("work", true))
        .to_be_visible()
        .await?;
    let patch_request_id = hold_next_file_request(control, HeldFileRequest::Patch)?;
    all_files.click(None).await?;
    wait_for_held_file_request(control, HeldFileRequest::Patch, patch_request_id).await?;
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
    let path_list_request_id = hold_next_file_request(control, HeldFileRequest::PathList)?;
    search.fill(&project_a.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    expect(search.clone()).to_be_disabled().await?;
    wait_for_held_file_request(control, HeldFileRequest::PathList, path_list_request_id).await?;
    Ok(HeldAccessChange {
        patch_request_id,
        path_list_request_id,
    })
}

async fn confirm_all_files_without_stale_state(
    page: &Page,
    held: HeldAccessChange,
    control: &FileRequestControl,
) -> Result<()> {
    let root_list_request_id = hold_next_file_request(control, HeldFileRequest::RootList)?;
    release_file_access(control, held.patch_request_id).await?;
    wait_for_held_file_request(control, HeldFileRequest::RootList, root_list_request_id).await?;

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

    release_path_list(control, held.path_list_request_id).await?;
    expect(get_button(page, "Search files"))
        .to_be_visible()
        .await?;
    get_button(page, "Search files").click(None).await?;
    let search_reset = page.locator(handles::FILES_SEARCH_INPUT);
    expect(search_reset.clone()).to_be_enabled().await?;
    expect(search_reset).to_have_value("").await?;
    get_button(page, "Close file search").click(None).await?;

    release_root_list(control, root_list_request_id).await?;
    page.locator(handles::file_row("outside"))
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
    let Some(spec) = Spec::start_with("files_profile_scope", |options| {
        options.service_workers("block".to_owned())
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let control = FileRequestControl::default();
        control_file_requests(&spec.session.page, control.clone()).await?;
        let fixture = profile_scope_fixture()?;
        let home = fixture.root.path().to_path_buf();
        let server = app::start(ServerOptions {
            cwd: Some(home.clone()),
            home: Some(home),
            loom: Some(fixtures::loom(&fixture.projects)?),
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: vec!["terminal-b".into(), "terminal-a".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        reqwest::Client::new()
            .post(server.url("/profiles"))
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
        assert_access_key_navigation(page, &project_a, &control).await?;
        let held = start_held_file_access_with_search(page, &project_a, &control).await?;
        confirm_all_files_without_stale_state(page, held, &control).await?;
        assert_all_files_access_and_disable(page, &fixture.outside_file).await?;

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
            loom: Some(fixtures::loom(&fixture.projects)?),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text(
            "No active profile. Choose one in Settings to browse project folders.",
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
        expect(profiles_button(page)).to_be_visible().await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text(
            "No active profile. Choose one in Settings to browse project folders.",
            true,
        ))
        .to_be_visible()
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
