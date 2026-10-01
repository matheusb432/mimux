use std::time::Duration;

use anyhow::{Context as _, Result};
use mimux_e2e::{app::ServerOptions, poll, spec::Spec};
use playwright_rs::{
    expect,
    protocol::{AriaRole, Page, Viewport},
};

#[tokio::test]
async fn tour_spotlight_follows_steps_and_resize_and_restores_focus() -> Result<()> {
    let spec = Spec::start("guided_tour", ServerOptions::default()).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.url("/settings"), None).await?;
        let guide = page.locator(r#"button[aria-label="Show screen guide"]"#);
        guide.click(None).await?;
        let dialog = page.get_by_role(AriaRole::Dialog, None);
        expect(dialog.clone()).to_be_visible().await?;
        expect(page.locator(r#"button[aria-label="Next tip"]"#))
            .to_be_focused()
            .await?;
        expect_spotlight(page, "application-settings-connections").await?;

        page.keyboard().press("ArrowRight", None).await?;
        expect_spotlight(page, "application-settings-system").await?;
        page.set_viewport_size(Viewport {
            width: 844,
            height: 390,
        })
        .await?;
        expect_spotlight(page, "application-settings-system").await?;
        page.keyboard().press("ArrowLeft", None).await?;
        expect_spotlight(page, "application-settings-connections").await?;
        page.keyboard().press("Escape", None).await?;
        expect(dialog.clone()).to_have_count(0).await?;
        expect(guide.clone()).to_be_focused().await?;

        guide.click(None).await?;
        expect_spotlight(page, "application-settings-connections").await?;
        page.get_by_label("Next tip", true).click(None).await?;
        page.get_by_label("Next tip", true).click(None).await?;
        page.get_by_label("Finish guide", true).click(None).await?;
        expect(dialog).to_have_count(0).await?;
        expect(guide).to_be_focused().await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn expect_spotlight(page: &Page, anchor: &str) -> Result<()> {
    let target = page.locator(format!(r#"[data-tour="{anchor}"]"#));
    let spotlight = page.locator(".ui-guided-tour-spotlight");
    poll::until(
        "spotlight surrounds the current target",
        Duration::from_secs(5),
        || async {
            let target = target.bounding_box().await?.context("tour target bounds")?;
            let spotlight = spotlight
                .bounding_box()
                .await?
                .context("spotlight bounds")?;
            Ok(spotlight.width >= target.width
                && spotlight.height >= target.height
                && spotlight.x <= target.x
                && spotlight.y <= target.y
                && spotlight.x + spotlight.width >= target.x + target.width
                && spotlight.y + spotlight.height >= target.y + target.height)
        },
    )
    .await
}
