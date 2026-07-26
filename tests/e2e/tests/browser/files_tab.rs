//! The Files tab: listing `$HOME`, walking into a directory, and viewing a file.

use anyhow::Result;
use playwright_rs::expect;
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    handles,
};

use crate::support::{Spec, filter_has_text};

/// A hermetic `$HOME`: `docs/inner.txt` plus a top-level `notes.md`.
fn home_fixture() -> Result<tempfile::TempDir> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::write(home.path().join("docs/inner.txt"), "inner file body\n")?;
    std::fs::write(home.path().join("notes.md"), "# phone notes\n")?;
    Ok(home)
}

#[tokio::test]
async fn lists_home_navigates_directories_and_views_a_text_file() -> Result<()> {
    let Some(spec) = Spec::start("files_tab").await? else {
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

        // The home listing shows the seeded directory and file.
        let docs_row = filter_has_text(&page.locator(handles::FILES_ROW), "docs/");
        let notes_row = filter_has_text(&page.locator(handles::FILES_ROW), "notes.md");
        expect(docs_row.clone()).to_be_visible().await?;
        expect(notes_row.clone()).to_be_visible().await?;

        // Into docs/, then open the file in the viewer.
        docs_row.click(None).await?;
        let inner_row = filter_has_text(&page.locator(handles::FILES_ROW), "inner.txt");
        expect(inner_row.clone()).to_be_visible().await?;
        inner_row.click(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("inner.txt")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("inner file body")
            .await?;

        // Back to the docs listing, then up to home through the ".." row.
        page.locator(handles::APPBAR_NAV).click(None).await?;
        expect(inner_row).to_be_visible().await?;
        filter_has_text(&page.locator(handles::FILES_ROW), "..")
            .first()
            .click(None)
            .await?;
        expect(notes_row).to_be_visible().await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
