use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ProfileSeed, ServerOptions},
    browser::PHONE_VIEWPORT,
    handles,
    spec::Spec,
};
use playwright_rs::{expect, protocol::Page};

const HTML_FIXTURE: &str = r"<!doctype html>
<html>
  <body>
    <h1>Rendered preview</h1>
  </body>
</html>
";

#[tokio::test]
async fn file_previews_fill_the_phone_viewport() -> Result<()> {
    assert_file_preview_layout("file_preview_layout", "no-preference").await
}

#[tokio::test]
async fn file_previews_fill_the_phone_viewport_with_reduced_motion() -> Result<()> {
    assert_file_preview_layout("file_preview_layout_reduced_motion", "reduce").await
}

async fn assert_file_preview_layout(evidence: &str, motion: &str) -> Result<()> {
    let home = tempfile::tempdir()?;
    for index in 0..30 {
        std::fs::write(
            home.path().join(format!("file-{index:02}.txt")),
            "Preview content",
        )?;
    }
    std::fs::write(home.path().join("preview.html"), HTML_FIXTURE)?;
    let options = ServerOptions {
        cwd: Some(home.path().to_path_buf()),
        home: Some(home.path().to_path_buf()),
        profile: Some(ProfileSeed {
            profile_name: "files".to_owned(),
            project_ids: Vec::new(),
            file_filter: ProfileFileFilterSeed::AllFiles,
        }),
        ..ServerOptions::default()
    };
    let spec = Spec::start_with(evidence, options, |options| {
        options
            .reduced_motion(motion.to_owned())
            .device_scale_factor(2.0)
    })
    .await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("file-29.txt"))
            .tap(None)
            .await?;
        assert_shelf_geometry(page).await?;
        let close = page.locator("button[aria-label='Close: file-29.txt']");
        close.tap(None).await?;
        expect(page.locator(handles::BOTTOM_SHELF))
            .not()
            .to_be_visible()
            .await?;
        page.locator(handles::file_row("preview.html"))
            .click(None)
            .await?;

        expect(
            page.frame_locator(handles::FILES_HTML_FRAME.selector())
                .locator("h1"),
        )
        .to_have_text("Rendered preview")
        .await?;
        expect(page.locator("button[aria-label='Close: preview.html']"))
            .to_be_focused()
            .await?;

        assert_shelf_geometry(page).await?;
        let mode = page.locator(handles::FILES_PREVIEW_MODE);
        // playwright-rs has no computed-style binding for the iOS focus-zoom contract.
        let font_size: String = mode
            .evaluate("element => getComputedStyle(element).fontSize", None::<()>)
            .await?;
        let font_size = font_size
            .strip_suffix("px")
            .context("preview mode font size is not expressed in pixels")?
            .parse::<f64>()
            .context("preview mode font size")?;
        ensure!(
            font_size >= 16.0,
            "preview mode can trigger iOS focus zoom: {font_size}px"
        );

        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn assert_shelf_geometry(page: &Page) -> Result<()> {
    let shelf = page.locator(handles::BOTTOM_SHELF);
    expect(shelf.clone())
        .to_have_attribute("data-state", "open")
        .await?;
    let shelf = shelf.bounding_box().await?.context("bottom shelf bounds")?;
    ensure!(
        shelf.height > f64::from(PHONE_VIEWPORT.height) * 0.85,
        "preview shelf does not fill the phone viewport: {shelf:?}"
    );
    ensure!(
        shelf.y >= 0.0 && (shelf.y + shelf.height - f64::from(PHONE_VIEWPORT.height)).abs() <= 1.0,
        "preview shelf is displaced outside the viewport: {shelf:?}"
    );
    let header = page
        .locator(handles::BOTTOM_SHELF_DRAG_SURFACE)
        .bounding_box()
        .await?
        .context("preview header bounds")?;
    ensure!(
        header.y >= shelf.y && header.y + header.height <= shelf.y + shelf.height,
        "preview header is outside the shelf: {header:?}"
    );
    Ok(())
}
