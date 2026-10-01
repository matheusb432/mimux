//! Files browsing, search, and preview through the served application.

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ProfileSeed, ServerOptions, TrackedProjectSeed},
    browser::PHONE_VIEWPORT,
    console, handles,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{
        AriaRole, EmulateMediaOptions, FilePayload, GetByRoleOptions, Locator, Page, ReducedMotion,
        SelectOption,
    },
};
use serde_json::json;

use crate::support::{attribute_values, dialog, get_button, get_button_within};

const HTML_FIXTURE: &str = r##"<!doctype html>
<html>
  <head><meta http-equiv="Content-Security-Policy" content="base-uri 'none'"></head>
  <body>
    <h1>Rendered fixture</h1>
    <p>literal source marker</p>
    <p><a href="#review-section">Read review section</a></p>
    <p><a href="docs/chapter.html">Read local chapter</a></p>
    <p id="script-status">embedded script did not run</p>
    <p id="isolation-status">isolation not checked</p>
    <script>
      document.getElementById("script-status").textContent = "embedded script ran";
      try {
        parent.document.documentElement.dataset.htmlEscape = "attempted";
      } catch {}
      const isolated = [() => parent.document, () => localStorage, () => document.cookie]
        .every(read => {
          try { read(); return false; }
          catch (error) { return error.name === "SecurityError"; }
        });
      document.getElementById("isolation-status").textContent =
        isolated ? "sandbox isolated" : "sandbox exposed";
    </script>
    <h2 id="review-section" style="margin-top: 120vh">Review section</h2>
  </body>
</html>
"##;

fn home_fixture() -> Result<tempfile::TempDir> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("cache"))?;
    std::fs::create_dir(home.path().join("browse"))?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::create_dir(home.path().join("docs/.git"))?;
    std::fs::create_dir(home.path().join("docs/target"))?;
    std::fs::write(home.path().join("browse/inner.txt"), "inner file body\n")?;
    std::fs::write(home.path().join("docs/project.txt"), "project file body\n")?;
    std::fs::write(
        home.path().join("docs/chapter.html"),
        "<h1>Local chapter</h1><a href='../preview.html'>Return to review</a>",
    )?;
    std::fs::write(home.path().join("docs/ignored.txt"), "ignored file body\n")?;
    std::fs::write(
        home.path().join("docs/.gitignore"),
        "target/\nignored.txt\n",
    )?;
    std::fs::write(
        home.path().join("notes.md"),
        "# searchable notes\n\n[Read project notes](docs/project.txt)\n",
    )?;
    // Exceed the browser's navigation URL limit without adding visible content.
    std::fs::write(
        home.path().join("preview.html"),
        format!("{HTML_FIXTURE}<!--{}-->", "x".repeat(2 * 1024 * 1024)),
    )?;
    Ok(home)
}

async fn open_direct_directory(page: &Page, path: &std::path::Path) -> Result<()> {
    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    search.fill(&path.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    Ok(())
}

async fn toggle_hidden_files(page: &Page, currently_shown: bool) -> Result<()> {
    get_button(page, "Files options")
        .click(None)
        .await
        .with_context(|| {
            format!("opening Files options with hidden files shown: {currently_shown}")
        })?;
    let toggle = get_button(page, "Show hidden files");
    expect(toggle.clone())
        .to_have_attribute(
            "aria-pressed",
            if currently_shown { "true" } else { "false" },
        )
        .await?;
    toggle.focus().await?;
    toggle.press("Space", None).await?;
    expect(page.locator(handles::FILES_OPTIONS_MENU))
        .to_be_hidden()
        .await?;
    expect(page.locator("button[aria-label='Files options']"))
        .to_be_focused()
        .await?;
    Ok(())
}

async fn dismiss_file_shelf_with_drag(page: &Page) -> Result<()> {
    let drag_surface = page.locator(handles::BOTTOM_SHELF_DRAG_SURFACE);
    // Pointer dispatch has no actionability wait; hover waits for the animated header to settle.
    drag_surface.hover(None).await?;
    let layout = drag_surface
        .bounding_box()
        .await?
        .context("bottom shelf drag surface has no layout box")?;
    let client_x = layout.x + layout.width / 2.0;
    let client_y_start = layout.y + layout.height * 0.2;
    let client_y_end = f64::from(PHONE_VIEWPORT.height) * 0.9;
    let event = |client_y| {
        json!({
            "bubbles": true,
            "cancelable": true,
            "pointerId": 1,
            "isPrimary": true,
            "button": 0,
            "buttons": 1,
            "pointerType": "touch",
            "clientX": client_x,
            "clientY": client_y,
        })
    };

    drag_surface
        .dispatch_event("pointerdown", Some(event(client_y_start)))
        .await?;
    drag_surface
        .dispatch_event("pointermove", Some(event(client_y_end)))
        .await?;
    drag_surface
        .dispatch_event("pointerup", Some(event(client_y_end)))
        .await?;
    expect(dialog(page)).to_be_hidden().await?;
    Ok(())
}

async fn select_all_files_filter(page: &Page, profile_name: &str) -> Result<()> {
    let all_files_label = format!("Enable viewing files outside {profile_name}'s project folders");
    let options = get_button(page, "Files options");
    options.click(None).await?;
    expect(options.clone())
        .to_have_attribute("aria-expanded", "true")
        .await?;
    let menu = page.locator(handles::FILES_OPTIONS_MENU);
    expect(menu.clone()).to_be_visible().await?;
    let all_files = get_button(page, &all_files_label);
    expect(all_files.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    all_files.click(None).await?;
    expect(options.clone())
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect(page.locator(handles::toast("success")))
        .to_be_visible()
        .await?;
    options.click(None).await?;
    expect(get_button(page, &all_files_label))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    options.click(None).await?;
    Ok(())
}

async fn verify_project_file_shelf(
    page: &Page,
    breadcrumbs: &Locator,
    project_file: &Locator,
) -> Result<()> {
    project_file.press("Enter", None).await?;

    let file_dialog = dialog(page);
    expect(file_dialog.clone()).to_be_visible().await?;
    expect(page.locator(handles::FILES_SOURCE_PREVIEW))
        .to_contain_text("project file body")
        .await?;
    expect(breadcrumbs.clone()).to_have_count(2).await?;
    assert_eq!(breadcrumbs.all_text_contents().await?, ["files", "docs"]);
    expect(page.locator(handles::FILES_TITLE))
        .to_have_text("docs")
        .await?;
    get_button_within(&file_dialog, "Close: project.txt")
        .click(None)
        .await?;
    expect(file_dialog).to_be_hidden().await?;
    expect(project_file.clone()).to_be_focused().await?;
    Ok(())
}

async fn verify_project_root_navigation(page: &Page) -> Result<()> {
    let project = page.locator(handles::file_row("docs"));
    let search = get_button(page, "Search files");
    let options = get_button(page, "Files options");
    expect(search.clone()).to_be_visible().await?;
    expect(options.clone()).to_be_visible().await?;
    expect(get_button(page, "Upload file"))
        .to_have_count(0)
        .await?;
    expect(page.locator(handles::APP_BAR_NAVIGATION))
        .to_have_count(0)
        .await?;
    expect(project.clone()).to_be_visible().await?;

    project.click(None).await?;
    let breadcrumbs = page.locator(handles::FILES_BREADCRUMB);
    expect(breadcrumbs.clone()).to_have_count(2).await?;
    assert_eq!(breadcrumbs.all_text_contents().await?, ["files", "docs"]);
    let file_names = attribute_values(&page.locator(handles::FILES_ROW), "data-file-name").await?;
    assert_eq!(file_names.first().map(String::as_str), Some(".."));
    let parent_directory = page.locator(handles::file_row(".."));
    expect(parent_directory.clone()).to_be_visible().await?;
    expect(page.locator(handles::APP_BAR_NAVIGATION))
        .to_have_count(0)
        .await?;
    let project_file = page.locator(handles::file_row("project.txt"));
    expect(page.locator(handles::file_row(".git")))
        .to_have_count(0)
        .await?;
    expect(page.locator(handles::file_row("target")))
        .to_have_count(0)
        .await?;
    expect(page.locator(handles::file_row("ignored.txt")))
        .to_have_count(0)
        .await?;
    verify_project_file_shelf(page, &breadcrumbs, &project_file).await?;
    page.locator(handles::current_file_breadcrumb())
        .click(None)
        .await?;
    expect(project_file).to_be_visible().await?;
    parent_directory.click(None).await?;
    expect(project).to_be_visible().await?;
    Ok(())
}

async fn verify_file_shelf_interactions(
    page: &Page,
    notes: &Locator,
    preview: &Locator,
) -> Result<()> {
    preview.press("Enter", None).await?;
    let rendered = page.locator(handles::FILES_HTML_FRAME);
    expect(rendered).to_be_visible().await?;
    expect(
        page.frame_locator(handles::FILES_HTML_FRAME.selector())
            .locator("h1"),
    )
    .to_have_text("Rendered fixture")
    .await?;
    expect(
        page.frame_locator(handles::FILES_HTML_FRAME.selector())
            .locator("#script-status"),
    )
    .to_have_text("embedded script ran")
    .await?;
    assert_eq!(
        page.locator("html")
            .get_attribute("data-html-escape")
            .await?,
        None,
        "HTML preview scripts must not reach the application document"
    );
    let frame = page.frame_locator(handles::FILES_HTML_FRAME.selector());
    expect(frame.locator("#isolation-status"))
        .to_have_text("sandbox isolated")
        .await?;
    frame
        .get_by_role(
            AriaRole::Link,
            Some(
                GetByRoleOptions::default()
                    .name("Read review section")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(frame.locator("#review-section:target"))
        .to_be_visible()
        .await?;
    verify_local_html_links(page).await?;
    let preview_mode = page.locator(handles::FILES_PREVIEW_MODE);
    expect(preview_mode.clone())
        .to_have_value("rendered")
        .await?;
    preview_mode
        .select_option(SelectOption::Label("Source".to_owned()), None)
        .await?;
    expect(preview_mode).to_have_value("source").await?;
    let source = page.locator(handles::FILES_SOURCE_PREVIEW);
    expect(source.clone())
        .to_contain_text("<h1>Rendered fixture</h1>")
        .await?;
    expect(source.clone())
        .to_contain_text("literal source marker")
        .await?;
    dismiss_file_shelf_with_drag(page).await?;
    expect(preview.clone()).to_be_focused().await?;

    page.emulate_media(Some(
        EmulateMediaOptions::builder()
            .reduced_motion(ReducedMotion::Reduce)
            .build(),
    ))
    .await?;
    notes.press("Enter", None).await?;
    expect(dialog(page)).to_be_visible().await?;
    expect(page.locator(handles::FILES_PREVIEW_MODE))
        .to_have_value("rendered")
        .await?;
    expect(page.locator(handles::FILES_MARKDOWN_PREVIEW).locator("h1"))
        .to_have_text("searchable notes")
        .await?;
    expect(page.locator("button[aria-label=\"Close: notes.md\"]"))
        .to_be_focused()
        .await?;
    page.keyboard().press("End", None).await?;
    expect(dialog(page)).to_be_hidden().await?;
    expect(notes.clone()).to_be_focused().await?;
    notes.press("Enter", None).await?;
    page.get_by_role(
        AriaRole::Link,
        Some(
            GetByRoleOptions::default()
                .name("Read project notes")
                .exact(true),
        ),
    )
    .click(None)
    .await?;
    expect(page.locator(handles::FILES_SOURCE_PREVIEW))
        .to_contain_text("project file body")
        .await?;
    get_button(page, "Close: project.txt").click(None).await?;
    expect(dialog(page)).to_be_hidden().await?;
    Ok(())
}

async fn verify_local_html_links(page: &Page) -> Result<()> {
    let frame = page.frame_locator(handles::FILES_HTML_FRAME.selector());
    frame
        .get_by_role(
            AriaRole::Link,
            Some(
                GetByRoleOptions::default()
                    .name("Read local chapter")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(frame.locator("h1"))
        .to_have_text("Local chapter")
        .await?;
    frame
        .get_by_role(
            AriaRole::Link,
            Some(
                GetByRoleOptions::default()
                    .name("Return to review")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(frame.locator("h1"))
        .to_have_text("Rendered fixture")
        .await?;
    Ok(())
}

/// A saved profile filter never blocks direct browsing, search, or file preview.
#[tokio::test]
async fn saved_filter_keeps_direct_browsing_and_preview_available() -> Result<()> {
    let home = home_fixture()?;
    let mut options = ServerOptions::tracked_profile(
        "fun",
        vec![TrackedProjectSeed::new(
            home.path().join("docs"),
            "DOC",
            "docs",
            "docs",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.cwd = Some(home.path().to_path_buf());
    let spec = Spec::start("files_journey", options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        let directory = page.locator(handles::file_row("browse"));
        let notes = page.locator(handles::file_row("notes.md"));
        let preview = page.locator(handles::file_row("preview.html"));
        verify_project_root_navigation(page).await?;

        open_direct_directory(page, home.path()).await?;

        expect(directory.clone()).to_be_visible().await?;
        expect(notes.clone()).to_be_visible().await?;
        expect(preview.clone()).to_be_visible().await?;
        expect(page.locator(handles::file_row("..")))
            .to_be_visible()
            .await?;

        page.locator(handles::file_row("docs")).click(None).await?;
        expect(page.locator(handles::file_row(".git")))
            .to_have_count(0)
            .await?;
        toggle_hidden_files(page, false).await?;
        expect(page.locator(handles::file_row(".git")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("target")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("ignored.txt")))
            .to_be_visible()
            .await?;
        open_direct_directory(page, home.path()).await?;

        directory.click(None).await?;
        let inner = page.locator(handles::file_row("inner.txt"));
        expect(inner.clone()).to_be_visible().await?;
        inner.press("Enter", None).await?;
        expect(page.locator(handles::FILES_TITLE))
            .to_have_text("browse")
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text("inner file body")
            .await?;
        expect(page.locator(handles::APP_BAR_NAVIGATION))
            .to_have_count(0)
            .await?;

        expect(page.locator("button[aria-label=\"Close: inner.txt\"]"))
            .to_be_focused()
            .await?;
        page.keyboard().press("Escape", None).await?;
        expect(dialog(page)).to_be_hidden().await?;
        expect(inner).to_be_focused().await?;

        open_direct_directory(page, home.path()).await?;
        expect(notes.clone()).to_be_visible().await?;

        get_button(page, "Search files").click(None).await?;
        let search = page.locator(handles::FILES_SEARCH_INPUT);
        search.fill("nmd", None).await?;
        expect(notes.clone()).to_be_visible().await?;
        expect(page.locator(handles::file_row("cache")))
            .to_have_count(0)
            .await?;
        page.locator(handles::FILES_SEARCH_CLOSE)
            .click(None)
            .await?;

        select_all_files_filter(page, "fun").await?;

        verify_file_shelf_interactions(page, &notes, &preview).await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// A browser-selected file is sent only after its absolute destination folder is confirmed.
#[tokio::test]
async fn uploads_a_browser_file_after_destination_confirmation() -> Result<()> {
    let home = home_fixture()?;
    let destination = home.path().join("browser-note.md");
    let server_options = ServerOptions {
        cwd: Some(home.path().to_path_buf()),
        home: Some(home.path().to_path_buf()),
        profile: Some(ProfileSeed {
            profile_name: "files".into(),
            project_ids: Vec::new(),
            file_filter: ProfileFileFilterSeed::AllFiles,
        }),
        ..ServerOptions::default()
    };
    let spec = Spec::start("file_upload_journey", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        let search = get_button(page, "Search files");
        let upload = get_button(page, "Upload file");
        let options = get_button(page, "Files options");
        expect(upload.clone()).to_be_enabled().await?;
        search.click(None).await?;
        expect(page.locator(handles::FILES_SEARCH_INPUT))
            .to_be_focused()
            .await?;
        expect(upload.clone()).to_be_hidden().await?;
        expect(options.clone()).to_be_hidden().await?;
        page.locator(handles::FILES_SEARCH_CLOSE)
            .click(None)
            .await?;
        expect(upload.clone()).to_be_visible().await?;
        expect(options).to_be_visible().await?;
        expect(page.locator(handles::FILES_SEARCH_BUTTON))
            .to_be_focused()
            .await?;

        upload.click(None).await?;
        expect(get_button(page, "Upload to uploads folder"))
            .to_be_disabled()
            .await?;
        expect(get_button(page, "Open uploads folder"))
            .to_be_disabled()
            .await?;
        get_button(page, "Upload to current folder")
            .click(None)
            .await?;
        let upload_input = page.locator(handles::FILES_UPLOAD_INPUT);
        ensure!(
            upload_input
                .get_attribute("accept")
                .await?
                .is_none_or(|accept| accept.is_empty()),
            "the native file picker must allow every file type"
        );
        upload_input
            .set_input_files_payload(
                FilePayload::new(
                    "browser-note.md",
                    "text/markdown",
                    b"# uploaded through the browser\n".to_vec(),
                ),
                None,
            )
            .await?;

        expect(dialog(page)).to_be_visible().await?;
        expect(page.locator(handles::FILES_UPLOAD_FOLDER))
            .to_have_text(&home.path().to_string_lossy())
            .await?;
        assert!(
            !destination.exists(),
            "the file must not be written before confirmation"
        );

        page.locator(handles::FILES_UPLOAD_CONFIRM)
            .click(None)
            .await?;

        let uploaded = page.locator(handles::file_row("browser-note.md"));
        expect(uploaded.clone()).to_be_visible().await?;
        uploaded.click(None).await?;
        expect(page.locator(handles::FILES_MARKDOWN_PREVIEW))
            .to_contain_text("uploaded through the browser")
            .await?;
        errors.assert_silent()?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
