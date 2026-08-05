//! Canonical client paths, direct refreshes, and settings return navigation.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::expect;

use crate::support::{Spec, get_button};

#[tokio::test]
async fn canonical_paths_load_directly_and_settings_return_to_files() -> Result<()> {
    let Some(spec) = Spec::start("client_path_routes").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        page.goto(&server.url("/files"), None).await?;
        expect(get_button(page, "Search files"))
            .to_be_visible()
            .await?;
        assert_eq!(page.url(), server.url("/files"));

        page.reload(None).await?;
        expect(get_button(page, "Search files"))
            .to_be_visible()
            .await?;
        assert_eq!(page.url(), server.url("/files"));

        get_button(page, "Files options").click(None).await?;
        get_button(page, "Settings").click(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Settings")
            .await?;
        assert_eq!(page.url(), server.url("/settings"));

        page.locator(handles::APPBAR_NAV).click(None).await?;
        expect(get_button(page, "Search files"))
            .to_be_visible()
            .await?;
        assert_eq!(page.url(), server.url("/files"));

        page.goto(&server.url("/settings/terminal"), None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Terminal")
            .await?;
        page.reload(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("Terminal")
            .await?;
        assert_eq!(page.url(), server.url("/settings/terminal"));
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
