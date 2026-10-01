use std::fmt::Write as _;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ProfileSeed, ServerOptions},
    browser::PHONE_VIEWPORT,
    handles, poll,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page, SelectOption},
};

const HTML_FIXTURE: &str = r"<!doctype html>
<html>
  <body>
    <h1>Rendered preview</h1>
  </body>
</html>
";

#[tokio::test]
async fn markdown_images_load_and_release_document_urls() -> Result<()> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::write(
        home.path().join("docs/diagram one.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="100"><rect width="240" height="100" rx="12" fill="#2563eb"/><text x="120" y="56" text-anchor="middle" fill="white" font-size="20">Local diagram</text></svg>"##,
    )?;
    std::fs::write(
        home.path().join("guide.md"),
        "# Local image guide\n\n![Diagram](docs/diagram%20one.svg)\n\n![Repeated diagram](./docs/diagram%20one.svg)\n",
    )?;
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
    let spec = Spec::start("markdown_image_lifecycle", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("guide.md"))
            .click(None)
            .await?;
        let first_url = loaded_markdown_image_url(page).await?;
        let mode = page.locator(handles::FILES_PREVIEW_MODE);
        mode.select_option(SelectOption::Value("source".to_owned()), None)
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_be_visible()
            .await?;
        assert_object_url_revoked(page, &first_url).await?;
        mode.select_option(SelectOption::Value("rendered".to_owned()), None)
            .await?;
        let second_url = loaded_markdown_image_url(page).await?;
        ensure!(
            first_url != second_url,
            "remount must create a new object URL"
        );
        page.get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("Close: guide.md")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
        expect(page.locator(handles::BOTTOM_SHELF))
            .to_be_hidden()
            .await?;
        assert_object_url_revoked(page, &second_url).await?;
        page.locator(handles::file_row("guide.md"))
            .click(None)
            .await?;
        loaded_markdown_image_url(page).await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn loaded_markdown_image_url(page: &Page) -> Result<String> {
    let images = page.locator(handles::FILES_MARKDOWN_PREVIEW).locator("img");
    expect(images.clone()).to_have_count(2).await?;
    for index in 0..2 {
        // playwright-rs has no binding for image decode completion or intrinsic dimensions.
        images
            .nth(index)
            .wait_for_function(
                "image => image.complete && image.naturalWidth === 240",
                None,
            )
            .await?;
    }
    let url = images
        .nth(0)
        .get_attribute("src")
        .await?
        .context("local image URL")?;
    ensure!(
        url.starts_with("blob:"),
        "local images must use object URLs"
    );
    ensure!(
        images.nth(1).get_attribute("src").await?.as_deref() == Some(url.as_str()),
        "repeated images must share their object URL"
    );
    Ok(url)
}

async fn assert_object_url_revoked(page: &Page, url: &str) -> Result<()> {
    // Object URL lifetime belongs to the browser; Playwright has no typed probe for revocation.
    let revoked: bool = page
        .evaluate(
            "async url => { try { await fetch(url); return false; } catch { return true; } }",
            Some(&url),
        )
        .await?;
    ensure!(revoked, "the old document's object URL remains readable");
    Ok(())
}

#[tokio::test]
async fn local_html_links_keep_recovery_controls_available() -> Result<()> {
    let home = tempfile::tempdir()?;
    std::fs::write(
        home.path().join("index.html"),
        r#"<!doctype html>
        <h1>Local documentation</h1>
        <a href="chapter.html" target="_blank">Open chapter window</a>
        <a href="missing.html">Read missing chapter</a>"#,
    )?;
    std::fs::write(home.path().join("chapter.html"), "<h1>Linked chapter</h1>")?;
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
    let spec = Spec::start("html_preview_recovery", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        // Playwright has no cross-engine binding for the page's controlling service worker.
        page.wait_for_function("() => navigator.serviceWorker.controller !== null", None)
            .await?;
        page.reload(None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("index.html"))
            .click(None)
            .await?;
        let frame = page.frame_locator(handles::FILES_HTML_FRAME.selector());
        expect(frame.locator("h1"))
            .to_have_text("Local documentation")
            .await?;
        assert_preview_window_returns(page).await?;
        expect(frame.locator("h1"))
            .to_have_text("Local documentation")
            .await?;

        frame
            .get_by_role(
                AriaRole::Link,
                Some(
                    GetByRoleOptions::default()
                        .name("Read missing chapter")
                        .exact(true),
                ),
            )
            .click(None)
            .await?;
        expect(frame.get_by_role(AriaRole::Alert, None))
            .to_contain_text("The file was not found.")
            .await?;
        page.get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("Restore original file")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
        expect(frame.locator("h1"))
            .to_have_text("Local documentation")
            .await?;
        let close = page.get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("Close: index.html")
                    .exact(true),
            ),
        );
        close.click(None).await?;
        expect(page.locator(handles::BOTTOM_SHELF))
            .to_be_hidden()
            .await?;
        page.locator(handles::file_row("index.html"))
            .click(None)
            .await?;
        expect(frame.locator("h1"))
            .to_have_text("Local documentation")
            .await?;
        assert_shelf_geometry(page).await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn assert_preview_window_returns(page: &Page) -> Result<()> {
    let waiter = page.expect_popup(Some(5000.0)).await?;
    page.frame_locator(handles::FILES_HTML_FRAME.selector())
        .get_by_role(
            AriaRole::Link,
            Some(
                GetByRoleOptions::default()
                    .name("Open chapter window")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    let popup = waiter.wait().await?;
    expect(popup.frame_locator("iframe").locator("h1"))
        .to_have_text("Linked chapter")
        .await?;
    popup
        .get_by_role(
            AriaRole::Link,
            Some(
                GetByRoleOptions::default()
                    .name("Return to Mimux")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    poll::until_sync("preview window closes", poll::TIMEOUT, || popup.is_closed()).await
}

#[tokio::test]
async fn file_previews_fill_the_phone_viewport() -> Result<()> {
    assert_file_preview_layout("file_preview_layout", "no-preference").await
}

#[tokio::test]
async fn file_previews_fill_the_phone_viewport_with_reduced_motion() -> Result<()> {
    assert_file_preview_layout("file_preview_layout_reduced_motion", "reduce").await
}

#[tokio::test]
async fn source_reading_controls_preserve_the_visible_line() -> Result<()> {
    let home = tempfile::tempdir()?;
    let mut source = String::new();
    for line in 0..500 {
        writeln!(
            source,
            "line_{line:04}: {}",
            "source reading example ".repeat(12)
        )?;
    }
    std::fs::write(home.path().join("reading.txt"), source)?;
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
    let spec = Spec::start("source_reading_anchor", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("reading.txt")).click(None).await?;
        assert_shelf_geometry(page).await?;
        let font_size = page.get_by_role(AriaRole::Combobox, Some(GetByRoleOptions::default().name("Text size").exact(true)));
        font_size.select_option(SelectOption::Value("18".to_owned()), None).await?;
        page.get_by_role(AriaRole::Button, Some(GetByRoleOptions::default().name("Wrap on").exact(true))).click(None).await?;
        let source_preview = page.locator(handles::FILES_SOURCE_PREVIEW);
        settle_source_layout(page).await?;
        // playwright-rs has no scroll-offset binding; align a virtualized logical line using its measured row height.
        let _: () = source_preview.evaluate("element => { const style = getComputedStyle(element); element.scrollTop = 100 * parseFloat(style.lineHeight) + parseFloat(style.paddingTop); }", None::<()>).await?;
        assert_source_anchor(page).await?;
        page.get_by_role(AriaRole::Button, Some(GetByRoleOptions::default().name("Wrap off").exact(true))).click(None).await?;
        assert_source_anchor(page).await?;
        font_size.select_option(SelectOption::Value("12".to_owned()), None).await?;
        assert_source_anchor(page).await?;
        Ok(())
    }.await;
    spec.finish(outcome).await
}

async fn assert_source_anchor(page: &Page) -> Result<()> {
    settle_source_layout(page).await?;
    // Element-scoped geometry polling has no typed binding; visibility alone also accepts overscan
    // rows outside the pane.
    page.locator(handles::FILES_SOURCE_PREVIEW).wait_for_function(
        "element => { const row = element.querySelector('[data-line-number=\"101\"]'); if (!row) return false; const offset = row.getBoundingClientRect().top - element.getBoundingClientRect().top; return offset >= -1 && offset <= parseFloat(getComputedStyle(element).lineHeight); }",
        None,
    ).await?;
    Ok(())
}

async fn settle_source_layout(page: &Page) -> Result<()> {
    // The browser publishes font measurement after paint, then applies the preserved scroll anchor
    // in the following frame.
    let _: () = page.locator(handles::FILES_SOURCE_PREVIEW).evaluate(
        "async () => { await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))); }",
        None::<()>,
    ).await?;
    Ok(())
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
    // Bounding-box reads do not wait for the opening transition to finish.
    shelf
        .wait_for_function(
            "element => Math.abs(element.getBoundingClientRect().bottom - innerHeight) <= 1",
            None,
        )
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
