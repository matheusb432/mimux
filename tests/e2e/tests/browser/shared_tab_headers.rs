//! Header spacing and settings access shared by the top-level tabs.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::expect;

use crate::support::{Spec, expect_texts, get_button};

#[tokio::test]
async fn top_level_tabs_share_header_spacing_and_app_settings_access() -> Result<()> {
    let Some(spec) = Spec::start("shared_tab_headers").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;

        let destinations = page
            .locator(handles::TABBAR)
            .get_by_role(playwright_rs::protocol::AriaRole::Button, None);
        expect(destinations.clone()).to_have_count(2).await?;
        expect_texts(&destinations, &["Terminal", "Files"]).await?;

        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Terminal")
            .await?;
        expect(get_button(page, "Settings")).to_be_visible().await?;

        // The live-session eyebrow must clear the app bar rather than slide
        // under it.
        let header_bottom: f64 = page
            .locator(handles::APPBAR)
            .evaluate(
                "(header) => header.getBoundingClientRect().bottom",
                None::<()>,
            )
            .await?;
        let eyebrow_top: f64 = page
            .locator(handles::TERMINAL_PICKER_EYEBROW)
            .first()
            .evaluate(
                "(eyebrow) => eyebrow.getBoundingClientRect().top",
                None::<()>,
            )
            .await?;
        assert!(
            eyebrow_top >= header_bottom,
            "eyebrow top {eyebrow_top} slid above the app bar bottom {header_bottom}"
        );

        get_button(page, "Settings").click(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Settings")
            .await?;
        page.locator(handles::APPBAR_NAV).click(None).await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::APPBAR))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Files")
            .await?;
        expect(get_button(page, "Search files"))
            .to_be_visible()
            .await?;
        expect(get_button(page, "Files options"))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
