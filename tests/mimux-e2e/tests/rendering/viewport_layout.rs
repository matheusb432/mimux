use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ServerOptions, TrackedProjectSeed},
    browser::PHONE_VIEWPORT,
    handles, poll,
    spec::Spec,
};
use playwright_rs::expect;

#[tokio::test]
async fn touch_terminal_uses_available_width_after_rotation() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let server_options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
        workspace.path(),
        "FIT",
        "fit",
        "fit",
    )])?;
    let spec = Spec::start("touch_terminal_width", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=fit"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        for (width, height) in [(414, 896), (393, 851), (851, 393), (414, 896)] {
            page.set_viewport_size(playwright_rs::protocol::Viewport { width, height })
                .await?;
            poll::until(
                "terminal grid fits the touch viewport",
                std::time::Duration::from_secs(5),
                || touch_terminal_fills_width(page),
            )
            .await?;
        }
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn touch_terminal_fills_width(page: &playwright_rs::Page) -> Result<bool> {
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
    let columns = crate::xterm::snapshot(page).await?.columns;
    let cell_width = screen.width / f64::from(columns);
    let unused_width = host.width - screen.width;
    Ok(unused_width >= 0.0 && unused_width < cell_width + 2.1)
}

#[tokio::test]
async fn screen_and_navigation_share_the_phone_viewport() -> Result<()> {
    let server_options = ServerOptions::default();
    let spec = Spec::start("phone_viewport_layout", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/settings/projects/MISS"), None)
            .await?;
        let navigation = page.locator(".application-tab-bar");
        expect(navigation.clone()).to_be_visible().await?;
        let screen = page
            .locator(".ui-screen")
            .bounding_box()
            .await?
            .context("screen bounds")?;
        let navigation = navigation
            .bounding_box()
            .await?
            .context("navigation bounds")?;
        ensure!(
            screen.y.abs() <= 1.0,
            "screen starts outside the viewport: {screen:?}"
        );
        ensure!(
            (screen.y + screen.height - navigation.y).abs() <= 1.0,
            "screen and navigation must meet without a gap or overlap: {screen:?}, {navigation:?}"
        );
        ensure!(
            (navigation.y + navigation.height - f64::from(PHONE_VIEWPORT.height)).abs() <= 1.0,
            "navigation must reach the bottom of the viewport: {navigation:?}"
        );
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn project_picker_keeps_its_viewport_size_while_filtering_and_scrolling() -> Result<()> {
    use mimux_e2e::evidence::Recording;
    use playwright_rs::protocol::{AriaRole, GetByRoleOptions, Viewport};

    let workspace = tempfile::tempdir()?;
    let options = dense_project_picker_options(workspace.path())?;
    let spec = Spec::start("project_picker_layout", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        let add_project = page.get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("+ Add project")
                    .exact(true),
            ),
        );
        for (width, height, evidence) in [
            (414, 896, "project-picker-phone"),
            (320, 480, "project-picker-short-phone"),
            (1280, 900, "project-picker-desktop"),
        ] {
            page.set_viewport_size(Viewport { width, height }).await?;
            add_project.click(None).await?;
            let dialog = page.get_by_role(
                AriaRole::Dialog,
                Some(
                    GetByRoleOptions::default()
                        .name("Add projects to \"work\"")
                        .exact(true),
                ),
            );
            let filter = dialog.get_by_placeholder("Filter projects", true);
            expect(filter.clone()).to_be_visible().await?;
            // playwright-rs 0.18 resolves focus assertions as CSS selectors.
            expect(page.locator("dialog[open] input[autofocus]"))
                .to_be_focused()
                .await?;
            filter.fill("", None).await?;
            let surface = dialog.locator(".ui-dialog-surface");
            // Hover waits for the entrance animation to settle before measuring.
            filter.hover(None).await?;
            let before = surface
                .bounding_box()
                .await?
                .context("project picker bounds")?;
            ensure!(
                before.height > f64::from(height) * 0.85,
                "picker does not fill the screen: {before:?}"
            );
            dialog
                .get_by_test_id(&handles::profile_project_option("PBN"))
                .click(None)
                .await?;
            let scrolled = surface
                .bounding_box()
                .await?
                .context("scrolled picker bounds")?;
            ensure!(
                (before.y - scrolled.y).abs() < 1.0,
                "scrolling moved the dialog"
            );
            expect(filter.clone()).to_be_visible().await?;
            let add = dialog.get_by_role(
                AriaRole::Button,
                Some(
                    GetByRoleOptions::default()
                        .name("Add 1 project")
                        .exact(true),
                ),
            );
            expect(add.clone()).to_be_visible().await?;
            let action_bounds = add.bounding_box().await?.context("picker action bounds")?;
            ensure!(
                action_bounds.y >= before.y
                    && action_bounds.y + action_bounds.height <= before.y + before.height,
                "picker action is outside its fixed surface: {action_bounds:?}"
            );
            assert_picker_filter_geometry(&dialog, before.height).await?;
            Recording::new(spec.session.engine, evidence)?
                .finish(page, true)
                .await?;
            dialog
                .get_by_test_id(&handles::profile_project_option("PBN"))
                .click(None)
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
                .to_have_attribute("aria-label", "+ Add project")
                .await?;
        }
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

fn dense_project_picker_options(workspace: &std::path::Path) -> Result<ServerOptions> {
    use mimux_e2e::app::{ProfileFileFilterSeed, ProfileSeed};

    let mut projects = Vec::new();
    for index in 0_u8..40 {
        let directory = workspace.join(format!("project-{index:02}"));
        std::fs::create_dir(&directory)?;
        projects.push(TrackedProjectSeed::new(
            &directory,
            format!(
                "P{}{}",
                char::from(b'A' + index / 26),
                char::from(b'A' + index % 26)
            ),
            format!("project-{index:02}"),
            format!("project-{index:02}"),
        ));
    }
    let mut options = ServerOptions::tracked_projects(projects)?;
    options.profile = Some(ProfileSeed {
        profile_name: "work".to_owned(),
        project_ids: vec![],
        file_filter: ProfileFileFilterSeed::ProfileProjects,
    });
    Ok(options)
}

async fn assert_picker_filter_geometry(dialog: &playwright_rs::Locator, height: f64) -> Result<()> {
    let filter = dialog.get_by_placeholder("Filter projects", true);
    for query in ["PAB", "no-match", ""] {
        filter.fill(query, None).await?;
        let after = dialog
            .locator(".ui-dialog-surface")
            .bounding_box()
            .await?
            .context("filtered picker bounds")?;
        ensure!(
            (height - after.height).abs() < 1.0,
            "filtering resized the picker"
        );
    }
    Ok(())
}
