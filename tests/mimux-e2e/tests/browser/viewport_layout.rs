use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    browser::PHONE_VIEWPORT,
    handles, poll, terminal,
};
use playwright_rs::expect;

use crate::support::Spec;

#[tokio::test]
async fn touch_terminal_uses_available_width_after_rotation() -> Result<()> {
    let Some(spec) = Spec::start("touch_terminal_width").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let server = app::start(ServerOptions::tracked_projects(vec![
            TrackedProjectSeed::new(workspace.path(), "FIT", "fit", "fit"),
        ])?)
        .await?;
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
    let columns = terminal::snapshot(page).await?.columns;
    let cell_width = screen.width / f64::from(columns);
    let unused_width = host.width - screen.width;
    Ok(unused_width >= 0.0 && unused_width < cell_width + 2.1)
}

#[tokio::test]
async fn screen_and_navigation_share_the_phone_viewport() -> Result<()> {
    let Some(spec) = Spec::start("phone_viewport_layout").await? else {
        return Ok(());
    };
    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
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
