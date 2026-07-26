//! Files search filtering and absolute-path submission.

use anyhow::Result;
use playwright_rs::expect;
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    handles,
};

use crate::support::{Spec, filter_has_text, get_button};

fn home_fixture() -> Result<tempfile::TempDir> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("cache"))?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::write(home.path().join("docs/inner.txt"), "inner search body\n")?;
    std::fs::write(home.path().join("notes.md"), "# searchable notes\n")?;
    Ok(home)
}

#[tokio::test]
async fn search_filters_loaded_entries_and_closes_cleanly() -> Result<()> {
    let Some(spec) = Spec::start("files_search_filter").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            tab_profile: Some(TabProfileSeed {
                profile: "files".into(),
                tabs: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        let notes = filter_has_text(&page.locator(handles::FILES_ROW), "notes.md");
        let cache = filter_has_text(&page.locator(handles::FILES_ROW), "cache/");
        expect(notes.clone()).to_be_visible().await?;
        expect(cache.clone()).to_be_visible().await?;

        get_button(page, "Search files").click(None).await?;
        let input = page.locator(handles::FILES_SEARCH_INPUT);
        expect(input.clone()).to_be_focused().await?;
        input.fill("nmd", None).await?;

        expect(notes.clone()).to_be_visible().await?;
        expect(cache.clone()).to_have_count(0).await?;
        expect(page.locator(handles::FILES_CRUMB).first())
            .to_be_visible()
            .await?;
        expect(filter_has_text(&page.locator(handles::FILES_ROW), "..").first())
            .to_be_visible()
            .await?;

        page.locator(handles::FILES_SEARCH_CLOSE)
            .click(None)
            .await?;
        expect(page.locator(handles::FILES_SEARCH_INPUT))
            .to_have_count(0)
            .await?;
        expect(notes.clone()).to_be_visible().await?;
        expect(cache.clone()).to_be_visible().await?;

        // Leave retained evidence on the filtered phone layout after proving
        // that Close cleared the first query and restored the complete list.
        get_button(page, "Search files").click(None).await?;
        let input = page.locator(handles::FILES_SEARCH_INPUT);
        input.fill("nmd", None).await?;
        expect(notes).to_be_visible().await?;
        expect(cache).to_have_count(0).await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn absolute_submission_opens_files_and_canonical_directories() -> Result<()> {
    let Some(spec) = Spec::start("files_search_absolute_paths").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        let note_path = home.path().join("notes.md");
        let directory_path = home.path().join("docs/../docs");
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            tab_profile: Some(TabProfileSeed {
                profile: "files".into(),
                tabs: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        get_button(page, "Search files").click(None).await?;
        let input = page.locator(handles::FILES_SEARCH_INPUT);
        input.fill(&note_path.to_string_lossy(), None).await?;
        expect(page.get_by_text("Enter to open path", false))
            .to_be_visible()
            .await?;
        input.press("Enter", None).await?;

        expect(page.locator(handles::APP_TITLE))
            .to_have_text("notes.md")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("searchable notes")
            .await?;

        page.locator(handles::APPBAR_NAV).click(None).await?;
        get_button(page, "Search files").click(None).await?;
        let input = page.locator(handles::FILES_SEARCH_INPUT);
        input.fill(&directory_path.to_string_lossy(), None).await?;
        input.press("Enter", None).await?;

        expect(page.locator(handles::FILES_CRUMB).last())
            .to_have_text("docs")
            .await?;
        expect(filter_has_text(
            &page.locator(handles::FILES_ROW),
            "inner.txt",
        ))
        .to_be_visible()
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
