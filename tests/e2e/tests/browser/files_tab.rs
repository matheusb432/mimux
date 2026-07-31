//! The Files tab: listing `$HOME`, walking into a directory, and viewing a file.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    fixtures::{self, RepositoryRow},
    handles,
};
use playwright_rs::expect;

use crate::support::{Spec, expect_texts};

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
            profile: Some(ProfileSeed {
                profile_name: "files".into(),
                project_session_names: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        // The home listing shows the seeded directory and file.
        let docs_row = page.locator(handles::file_row("docs"));
        let notes_row = page.locator(handles::file_row("notes.md"));
        expect(docs_row.clone()).to_be_visible().await?;
        expect(notes_row.clone()).to_be_visible().await?;

        // Into docs/, then open the file in the viewer.
        docs_row.click(None).await?;
        let inner_row = page.locator(handles::file_row("inner.txt"));
        expect(inner_row.clone()).to_be_visible().await?;
        inner_row.click(None).await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("inner.txt")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("inner file body")
            .await?;

        // Back to the docs listing, then up to home through the header.
        page.locator(handles::APPBAR_NAV).click(None).await?;
        expect(inner_row).to_be_visible().await?;
        page.locator(handles::APPBAR_NAV).click(None).await?;
        expect(notes_row).to_be_visible().await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn project_pathline_keeps_the_comfortable_files_layout() -> Result<()> {
    let Some(spec) = Spec::start("files_reference_layout").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = tempfile::tempdir()?;
        let project = home.path().join("mux");
        let frontend = project.join("crates/frontend");
        for directory in ["src", "tests", "assets", "docs"] {
            std::fs::create_dir_all(frontend.join(directory))?;
        }
        for (name, body) in [
            ("Cargo.toml", "[package]\nname = \"mux\"\n"),
            ("README.md", "# mux\n"),
            ("AGENTS.md", "# Agents\n"),
            ("LICENSE", "MIT\n"),
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n"),
            (".gitignore", "/target\n"),
            ("clippy.toml", "avoid-breaking-exported-api = false\n"),
        ] {
            std::fs::write(frontend.join(name), body)?;
        }
        let repositories = [RepositoryRow {
            path: project,
            code: "MUX".into(),
            slug: "mux".into(),
        }];
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            loom: Some(fixtures::loom(&repositories)?),
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: vec!["mux".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("mux")).click(None).await?;
        page.locator(handles::file_row("crates"))
            .click(None)
            .await?;
        page.locator(handles::file_row("frontend"))
            .click(None)
            .await?;

        expect(page.locator(handles::FILES_TITLE))
            .to_have_text("mux")
            .await?;
        expect_texts(
            &page.locator(handles::FILES_CRUMB),
            &["work", "mux", "crates", "frontend"],
        )
        .await?;
        expect(page.locator(handles::file_row("Cargo.toml")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("clippy.toml")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
