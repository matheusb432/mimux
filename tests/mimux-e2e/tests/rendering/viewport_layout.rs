use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ServerOptions, TrackedProjectSeed},
    browser::PHONE_VIEWPORT,
    evidence::Recording,
    handles, pointer, poll, profile_projects,
    spec::Spec,
    terminal,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Viewport},
};

#[tokio::test]
async fn touch_terminal_fits_after_startup_and_rotation() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let server_options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
        workspace.path(),
        "FIT",
        "fit",
        "fit",
    )])?;
    let spec = Spec::start("touch_terminal_fit", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=fit"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        page.locator(handles::XTERM_HELPER_TEXTAREA).focus().await?;
        page.keyboard().type_text("fit-ready", None).await?;
        terminal::expect_output_contains(page, "fit-ready").await?;
        expect_touch_terminal_fit(page).await?;
        for (width, height) in [(393, 851), (851, 393), (414, 896)] {
            page.set_viewport_size(Viewport { width, height }).await?;
            expect_touch_terminal_fit(page).await?;
        }
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn expect_touch_terminal_fit(page: &playwright_rs::Page) -> Result<()> {
    poll::until(
        "terminal grid fits the touch viewport",
        std::time::Duration::from_secs(5),
        || touch_terminal_fills_viewport(page),
    )
    .await
}

async fn touch_terminal_fills_viewport(page: &playwright_rs::Page) -> Result<bool> {
    let host = page
        .locator(handles::TERM_HOST)
        .bounding_box()
        .await?
        .context("terminal host bounds")?;
    let screen = page
        .locator(".xterm-screen")
        .bounding_box()
        .await?
        .context("terminal screen bounds")?;
    let grid = crate::xterm::snapshot(page).await?;
    let cell_width = screen.width / f64::from(grid.columns);
    let cell_height = screen.height / f64::from(grid.rows);
    let unused_width = host.width - screen.width;
    let unused_height = host.height - screen.height;
    Ok(unused_width >= 0.0
        && unused_width < cell_width + 2.1
        && unused_height >= 0.0
        && unused_height < cell_height + 0.1)
}

#[tokio::test]
async fn settings_screen_uses_the_full_phone_viewport() -> Result<()> {
    let server_options = ServerOptions::default();
    let spec = Spec::start("phone_viewport_layout", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/settings/projects/MISS"), None)
            .await?;
        expect(page.locator(".ui-screen")).to_be_visible().await?;
        let screen = page
            .locator(".ui-screen")
            .bounding_box()
            .await?
            .context("screen bounds")?;
        ensure!(
            screen.y.abs() <= 1.0,
            "screen starts outside the viewport: {screen:?}"
        );
        ensure!(
            (screen.y + screen.height - f64::from(PHONE_VIEWPORT.height)).abs() <= 1.0,
            "screen must use the available viewport: {screen:?}"
        );
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn project_manager_keeps_its_viewport_size_while_filtering_and_scrolling() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let options = profile_projects::server_options(workspace.path(), 40, 0)?;
    let spec = Spec::start("project_manager_layout", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        for (width, height, evidence) in [
            (390, 844, "profile-projects-manager-phone"),
            (320, 480, "profile-projects-manager-short-phone"),
            (1280, 900, "profile-projects-manager-desktop"),
        ] {
            assert_project_manager_viewport(&spec, width, height, evidence).await?;
        }
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn assert_project_manager_viewport(
    spec: &Spec,
    width: u32,
    height: u32,
    evidence: &str,
) -> Result<()> {
    let page = &spec.session.page;
    page.set_viewport_size(Viewport { width, height }).await?;
    page.locator(handles::PROFILE_MANAGE_PROJECTS_TRIGGER)
        .click(None)
        .await?;
    let dialog = page.get_by_role(
        AriaRole::Dialog,
        Some(
            GetByRoleOptions::default()
                .name("Manage projects in work")
                .exact(true),
        ),
    );
    let filter = dialog.get_by_placeholder("Filter projects", true);
    expect(filter.clone()).not().to_be_visible().await?;
    expect(page.locator("dialog[open] input:focus"))
        .to_have_count(0)
        .await?;
    let search = dialog.get_by_role(
        AriaRole::Button,
        Some(
            GetByRoleOptions::default()
                .name("Search projects")
                .exact(true),
        ),
    );
    let surface = dialog.locator(".ui-dialog-surface");
    search.hover(None).await?;
    let before = surface
        .bounding_box()
        .await?
        .context("project manager bounds")?;
    ensure!(
        before.height > f64::from(height) * 0.85,
        "project manager does not fill the screen: {before:?}"
    );
    let project = dialog.get_by_test_id(&handles::profile_project_option("PBN"));
    pointer::swipe_horizontal(page, &project.locator(".profile-project-row-surface"), -0.9).await?;
    expect(project.locator(".profile-project-row"))
        .to_have_attribute("data-membership", "selected")
        .await?;
    if width == 390 {
        assert_project_swipe_states(spec, &project).await?;
        if spec.session.engine == mimux_e2e::browser::Engine::Chromium {
            assert_project_touch_capture(spec, &project).await?;
        }
    }
    let scrolled = surface
        .bounding_box()
        .await?
        .context("scrolled project manager bounds")?;
    ensure!(
        (before.y - scrolled.y).abs() < 1.0,
        "scrolling moved the dialog"
    );
    expect(search.clone()).to_be_visible().await?;
    expect(
        dialog.get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("About project gestures")
                    .exact(true),
            ),
        ),
    )
    .to_be_visible()
    .await?;
    let save = dialog.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Save changes").exact(true)),
    );
    expect(save.clone()).to_be_enabled().await?;
    let action_bounds = save
        .bounding_box()
        .await?
        .context("project manager action bounds")?;
    ensure!(
        action_bounds.y >= before.y
            && action_bounds.y + action_bounds.height <= before.y + before.height,
        "project manager action is outside its fixed surface: {action_bounds:?}"
    );
    assert_project_manager_search(spec, &dialog, before.height, evidence).await?;
    Recording::new(spec.session.engine, evidence)?
        .finish(page, true)
        .await?;
    dialog
        .get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Close").exact(true)),
        )
        .click(None)
        .await?;
    expect(dialog).not().to_be_visible().await?;
    expect(page.locator(":focus"))
        .to_have_attribute("aria-label", "Manage projects")
        .await?;
    Ok(())
}

async fn assert_project_manager_search(
    spec: &Spec,
    dialog: &playwright_rs::Locator,
    height: f64,
    evidence: &str,
) -> Result<()> {
    let page = &spec.session.page;
    let filter = dialog.get_by_placeholder("Filter projects", true);
    let search = dialog.get_by_role(
        AriaRole::Button,
        Some(
            GetByRoleOptions::default()
                .name("Search projects")
                .exact(true),
        ),
    );
    let results = dialog.locator(".profile-projects-results");
    let results_before = results
        .bounding_box()
        .await?
        .context("project list bounds")?;
    search.click(None).await?;
    expect(filter.clone()).to_be_visible().await?;
    // playwright-rs 0.18 resolves focus assertions as CSS selectors.
    expect(page.locator("dialog[open] input[type=search]"))
        .to_be_focused()
        .await?;
    let results_after = results
        .bounding_box()
        .await?
        .context("search overlay list bounds")?;
    ensure!(
        (results_before.y - results_after.y).abs() < 1.0
            && (results_before.height - results_after.height).abs() < 1.0,
        "opening floating search displaced the list"
    );
    let search_bounds = dialog
        .locator("[data-search-input-surface]")
        .bounding_box()
        .await?
        .context("floating search bounds")?;
    ensure!(
        search_bounds.y + search_bounds.height <= results_after.y + 1.0,
        "floating search covers the first results"
    );
    assert_project_manager_filter_geometry(dialog, height).await?;
    Recording::new(spec.session.engine, &format!("{evidence}-search"))?
        .finish(page, true)
        .await?;
    filter.fill("PAB", None).await?;
    page.keyboard().press("Escape", None).await?;
    expect(dialog.clone()).to_be_visible().await?;
    expect(filter.clone()).not().to_be_visible().await?;
    expect(page.locator("dialog[open] [data-testid=profile-projects-search-trigger]"))
        .to_be_focused()
        .await?;
    expect(dialog.locator(".profile-project-row"))
        .to_have_count(40)
        .await?;
    search.click(None).await?;
    filter.fill("PAB", None).await?;
    dialog
        .get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("Close project search")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(filter).not().to_be_visible().await?;
    expect(dialog.locator(".profile-project-row"))
        .to_have_count(40)
        .await?;
    Ok(())
}

async fn assert_project_swipe_states(spec: &Spec, project: &playwright_rs::Locator) -> Result<()> {
    let page = &spec.session.page;
    let row = project.locator(".profile-project-row");
    row.scroll_into_view_if_needed().await?;
    let bounds = row.bounding_box().await?.context("swipe row bounds")?;
    let start_x = bounds.x + bounds.width * 0.95;
    let y = bounds.y + bounds.height / 2.0;
    let action = project.get_by_role(
        AriaRole::Button,
        Some(
            GetByRoleOptions::default()
                .name("Remove PBN from work")
                .exact(true),
        ),
    );
    let mouse = page.mouse();
    mouse.move_to(start_x, y, None).await?;
    mouse.down(None).await?;
    mouse.move_to(start_x - bounds.width * 0.3, y, None).await?;
    expect(action.clone()).to_be_visible().await?;
    Recording::new(spec.session.engine, "profile-project-swipe-partial")?
        .finish(page, true)
        .await?;
    let partial = visible_action_width(&action).await?;
    mouse.move_to(start_x - bounds.width * 0.4, y, None).await?;
    let growing = visible_action_width(&action).await?;
    ensure!(growing > partial, "swipe action must grow with the pointer");
    // Leaving the row vertically must not cancel a horizontally locked gesture.
    mouse
        .move_to(start_x - bounds.width * 0.51, y + bounds.height * 1.5, None)
        .await?;
    expect(action.clone())
        .to_have_attribute("data-armed", "true")
        .await?;
    expect(row.clone())
        .to_have_attribute("data-membership", "selected")
        .await?;
    let armed = action
        .bounding_box()
        .await?
        .context("armed action bounds")?;
    ensure!(
        armed.width > bounds.width * 0.9,
        "armed pill must span the row"
    );
    Recording::new(spec.session.engine, "profile-project-swipe-armed")?
        .finish(page, true)
        .await?;
    mouse
        .move_to(start_x - bounds.width * 0.3, y + bounds.height * 1.5, None)
        .await?;
    mouse.up(None).await?;
    expect(row.clone())
        .to_have_attribute("data-membership", "selected")
        .await?;
    expect(action.clone()).to_be_visible().await?;
    Recording::new(spec.session.engine, "profile-project-swipe-revealed")?
        .finish(page, true)
        .await?;
    action.click(None).await?;
    expect(row)
        .to_have_attribute("data-membership", "available")
        .await?;
    pointer::swipe_horizontal(page, &project.locator(".profile-project-row-surface"), -0.9).await?;
    expect(project.locator(".profile-project-row"))
        .to_have_attribute("data-membership", "selected")
        .await?;
    Ok(())
}

async fn assert_project_touch_capture(spec: &Spec, project: &playwright_rs::Locator) -> Result<()> {
    let page = &spec.session.page;
    let row = project.locator(".profile-project-row");
    row.scroll_into_view_if_needed().await?;
    let bounds = row.bounding_box().await?.context("touch row bounds")?;
    let x = bounds.x + bounds.width * 0.9;
    let y = bounds.y + bounds.height / 2.0;
    // Playwright's touchscreen binding only exposes tap. Native CDP touch input
    // exercises scroll arbitration and pointercancel, unlike dispatched DOM events.
    let cdp = spec.session.context.new_cdp_session(page).await?;
    let grip = row
        .locator(".profile-project-drag-handle")
        .bounding_box()
        .await?
        .context("touch grip bounds")?;
    let grip_x = grip.x + grip.width / 2.0;
    send_touch(&cdp, "touchStart", Some((grip_x, y))).await?;
    expect(row.clone())
        .to_have_attribute("data-dragging", "true")
        .await?;
    send_touch(&cdp, "touchMove", Some((grip_x, y + bounds.height * 1.5))).await?;
    expect(row.clone())
        .to_have_attribute("data-dragging", "true")
        .await?;
    send_touch(&cdp, "touchEnd", None).await?;
    row.hover(None).await?;
    // Begin horizontally, then move outside the row without releasing.
    send_touch(&cdp, "touchStart", Some((x, y))).await?;
    send_touch(&cdp, "touchMove", Some((x - bounds.width * 0.2, y))).await?;
    send_touch(
        &cdp,
        "touchMove",
        Some((x - bounds.width * 0.85, y + bounds.height * 1.5)),
    )
    .await?;
    expect(project.locator(".profile-project-row-action"))
        .to_have_attribute("data-armed", "true")
        .await?;
    send_touch(&cdp, "touchEnd", None).await?;
    expect(row)
        .to_have_attribute("data-membership", "available")
        .await?;
    cdp.detach().await?;
    pointer::swipe_horizontal(page, &project.locator(".profile-project-row-surface"), -0.9).await?;
    expect(project.locator(".profile-project-row"))
        .to_have_attribute("data-membership", "selected")
        .await?;
    Ok(())
}

async fn send_touch(
    cdp: &playwright_rs::protocol::CDPSession,
    kind: &str,
    point: Option<(f64, f64)>,
) -> Result<()> {
    let points: Vec<_> = point
        .into_iter()
        .map(|(x, y)| serde_json::json!({ "x": x, "y": y, "id": 1 }))
        .collect();
    cdp.send(
        "Input.dispatchTouchEvent",
        Some(serde_json::json!({ "type": kind, "touchPoints": points })),
    )
    .await?;
    Ok(())
}

async fn assert_project_manager_filter_geometry(
    dialog: &playwright_rs::Locator,
    height: f64,
) -> Result<()> {
    let filter = dialog.get_by_placeholder("Filter projects", true);
    for query in ["PAB", "no-match", ""] {
        filter.fill(query, None).await?;
        let after = dialog
            .locator(".ui-dialog-surface")
            .bounding_box()
            .await?
            .context("filtered project manager bounds")?;
        ensure!(
            (height - after.height).abs() < 1.0,
            "filtering resized the project manager"
        );
    }
    Ok(())
}

async fn visible_action_width(action: &playwright_rs::Locator) -> Result<f64> {
    // playwright-rs has no hit-test binding; clipping changes the visible target, not its layout
    // box.
    Ok(action
        .evaluate(
            r"element => {
        const bounds = element.getBoundingClientRect();
        const y = bounds.y + bounds.height / 2;
        let left = bounds.left;
        let right = bounds.right;
        for (let step = 0; step < 12; step++) {
            const middle = (left + right) / 2;
            const hit = document.elementFromPoint(middle, y);
            if (hit && element.contains(hit)) right = middle;
            else left = middle;
        }
        return bounds.right - right;
    }",
            None::<()>,
        )
        .await?)
}
