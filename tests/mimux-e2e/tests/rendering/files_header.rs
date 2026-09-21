use anyhow::{Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    handles,
    spec::Spec,
};
use playwright_rs::expect;

#[tokio::test]
async fn project_roots_never_mount_the_upload_action_on_entry() -> Result<()> {
    let home = tempfile::tempdir()?;
    let project = home.path().join("docs");
    std::fs::create_dir(&project)?;
    let mut options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(&project, "DOC", "docs", "docs")],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.home = Some(home.path().to_path_buf());
    let spec = Spec::start("files_header_entry", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        let app = page.locator(handles::APPLICATION_ROOT);
        expect(page.locator(handles::FILES_TAB_BUTTON))
            .to_be_visible()
            .await?;

        // playwright-rs has no DOM mutation observer binding to catch transient insertions.
        app.evaluate::<(), _>(
            r"(app, selector) => {
                app.uploadMounted = false;
                app.uploadObserver = new MutationObserver(records => {
                    for (const record of records) {
                        for (const node of record.addedNodes) {
                            if (node instanceof Element &&
                                (node.matches(selector) || node.querySelector(selector))) {
                                app.uploadMounted = true;
                            }
                        }
                    }
                });
                app.uploadObserver.observe(app, { childList: true, subtree: true });
            }",
            Some(handles::FILES_UPLOAD_BUTTON.selector()),
        )
        .await?;

        for _ in 0..2 {
            page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
            expect(page.locator(handles::file_row("docs")))
                .to_be_visible()
                .await?;
            expect(page.locator(handles::FILES_UPLOAD_BUTTON))
                .to_have_count(0)
                .await?;
            page.locator(handles::TERMINAL_TAB_BUTTON)
                .click(None)
                .await?;
        }

        let upload_mounted: bool = app
            .evaluate(
                "app => { app.uploadObserver.disconnect(); return app.uploadMounted; }",
                None::<()>,
            )
            .await?;
        ensure!(
            !upload_mounted,
            "the project-root header briefly mounted an upload action"
        );
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
