//! Files browsing, search, and preview through the served application.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    handles,
};
use playwright_rs::expect;

use crate::support::{Spec, get_button};

const HTML_FIXTURE: &str = r#"<!doctype html>
<html>
  <body>
    <h1>Rendered fixture</h1>
    <p>literal source marker</p>
    <script>
      parent.document.documentElement.dataset.htmlEscape = "attempted";
    </script>
  </body>
</html>
"#;

fn home_fixture() -> Result<tempfile::TempDir> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("cache"))?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::write(home.path().join("docs/inner.txt"), "inner file body\n")?;
    std::fs::write(home.path().join("notes.md"), "# searchable notes\n")?;
    std::fs::write(home.path().join("preview.html"), HTML_FIXTURE)?;
    Ok(home)
}

/// A user can browse, search, and inspect text and HTML files in one Files session.
#[tokio::test]
async fn user_browses_searches_and_previews_files() -> Result<()> {
    let Some(spec) = Spec::start("files_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            profile: Some(ProfileSeed {
                profile_name: "files".into(),
                project_ids: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        let docs = page.locator(handles::file_row("docs"));
        let notes = page.locator(handles::file_row("notes.md"));
        let preview = page.locator(handles::file_row("preview.html"));
        expect(docs.clone()).to_be_visible().await?;
        expect(notes.clone()).to_be_visible().await?;
        expect(preview.clone()).to_be_visible().await?;

        docs.click(None).await?;
        let inner = page.locator(handles::file_row("inner.txt"));
        expect(inner.clone()).to_be_visible().await?;
        inner.click(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("inner.txt")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("inner file body")
            .await?;

        page.locator(handles::APPBAR_NAV).click(None).await?;
        page.locator(handles::APPBAR_NAV).click(None).await?;
        expect(notes.clone()).to_be_visible().await?;

        get_button(page, "Search files").click(None).await?;
        let search = page.locator(handles::FILES_SEARCH_INPUT);
        search.fill("nmd", None).await?;
        expect(notes).to_be_visible().await?;
        expect(page.locator(handles::file_row("cache")))
            .to_have_count(0)
            .await?;
        page.locator(handles::FILES_SEARCH_CLOSE)
            .click(None)
            .await?;

        preview.click(None).await?;
        let rendered = page.locator(handles::FILES_HTML_FRAME);
        expect(rendered.clone())
            .to_have_attribute("sandbox", "")
            .await?;
        expect(rendered)
            .to_have_attribute("referrerpolicy", "no-referrer")
            .await?;
        expect(
            page.frame_locator(handles::FILES_HTML_FRAME.selector())
                .locator("h1"),
        )
        .to_have_text("Rendered fixture")
        .await?;
        assert_eq!(
            page.locator("html")
                .get_attribute("data-html-escape")
                .await?,
            None,
            "sandboxed HTML must not mutate the application document"
        );

        page.locator(handles::FILES_SOURCE_MODE).click(None).await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("<h1>Rendered fixture</h1>")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("literal source marker")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
