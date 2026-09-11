//! Persistent settings-detail navigation across unavailable route content.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::expect;

use crate::support::Spec;

/// Detail routes retain their navigation chrome when their content cannot be loaded.
#[tokio::test]
async fn missing_detail_routes_keep_their_app_bar() -> Result<()> {
    let Some(spec) = Spec::start("missing_detail_route_app_bars").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        for (path, title) in [
            ("/settings/projects/MISS", "MISS"),
            ("/settings/profiles/999", "Profiles"),
            ("/settings/profiles/999/command-palette", "Command palette"),
            ("/settings/profiles/999/keybar", "Keybar"),
            ("/settings/terminal/actions/999", "Edit shared action"),
            ("/settings/terminal/actions/999/placements", "Placements"),
        ] {
            server.authorize(page).await?;
            page.goto(&server.url(path), None).await?;
            expect(page.locator(handles::APP_BAR))
                .to_have_count(1)
                .await?;
            expect(page.locator(handles::APP_BAR_TITLE))
                .to_have_text(title)
                .await?;
            expect(page.locator(handles::APP_BAR_NAVIGATION))
                .to_be_visible()
                .await?;
        }

        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
