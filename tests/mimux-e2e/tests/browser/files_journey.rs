//! Files browsing, search, and preview through the served application.

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ProfileSeed, ServerOptions, TrackedProjectSeed},
    browser::PHONE_VIEWPORT,
    console, handles,
};
use playwright_rs::{
    expect,
    protocol::{
        ClickOptions, EmulateMediaOptions, FilePayload, Locator, Page, Position, ReducedMotion,
        SelectOption, Viewport,
    },
};
use serde_json::json;

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_within,
};

const HTML_FIXTURE: &str = r#"<!doctype html>
<html>
  <body>
    <h1>Rendered fixture</h1>
    <p>literal source marker</p>
    <button type="button" id="activate-preview">Activate preview</button>
    <p id="interaction-status">preview not activated</p>
    <p id="script-status">embedded script did not run</p>
    <script>
      document.getElementById("script-status").textContent = "embedded script ran";
      document.getElementById("activate-preview").addEventListener("click", () => {
        document.getElementById("interaction-status").textContent = "preview activated";
      });
    </script>
  </body>
</html>
"#;

// playwright-rs 0.15 has no browser-selection inspection binding. This probe only reads the
// selection created by real pointer input over the source preview.
const SELECTED_TEXT_SCRIPT: &str =
    "(element) => element.ownerDocument.getSelection()?.toString() ?? ''";
const DESKTOP_VIEWPORT: Viewport = Viewport {
    width: 1280,
    height: 800,
};

fn home_fixture() -> Result<tempfile::TempDir> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("cache"))?;
    std::fs::create_dir(home.path().join("browse"))?;
    std::fs::create_dir(home.path().join("docs"))?;
    std::fs::create_dir(home.path().join("docs/.git"))?;
    std::fs::create_dir(home.path().join("docs/target"))?;
    std::fs::write(home.path().join("browse/inner.txt"), "inner file body\n")?;
    std::fs::write(home.path().join("docs/project.txt"), "project file body\n")?;
    std::fs::write(home.path().join("docs/ignored.txt"), "ignored file body\n")?;
    std::fs::write(
        home.path().join("docs/.gitignore"),
        "target/\nignored.txt\n",
    )?;
    std::fs::write(home.path().join("notes.md"), "# searchable notes\n")?;
    std::fs::write(home.path().join("preview.html"), HTML_FIXTURE)?;
    Ok(home)
}

async fn open_direct_directory(page: &Page, path: &std::path::Path) -> Result<()> {
    get_button(page, "Search files").click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    search.fill(&path.to_string_lossy(), None).await?;
    search.press("Enter", None).await?;
    Ok(())
}

#[tokio::test]
async fn directory_routes_restore_project_breadcrumbs_and_browser_history() -> Result<()> {
    let Some(spec) = Spec::start("directory_routes_restore_history").await? else {
        return Ok(());
    };
    let outcome = async {
        let home = home_fixture()?;
        let project_name = "docs %20";
        std::fs::rename(home.path().join("docs"), home.path().join(project_name))?;
        let folder_name = "design #1 + 100%20";
        let folder = home.path().join(project_name).join(folder_name);
        std::fs::create_dir(&folder)?;
        std::fs::write(folder.join("route.txt"), "routed directory")?;
        let server = app::start(ServerOptions::tracked_profile(
            "routes",
            vec![TrackedProjectSeed::new(
                home.path().join(project_name),
                "DOC",
                project_name,
                "file_routes",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?)
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&format!("{}/files", server.origin()), None)
            .await?;
        let title = page.locator(handles::FILES_TITLE);
        expect(title.clone()).to_have_text("Files").await?;
        page.locator(handles::file_row(project_name))
            .click(None)
            .await?;
        expect(title.clone()).to_have_text(project_name).await?;
        let project_url = page.url();
        page.locator(handles::file_row(folder_name))
            .click(None)
            .await?;
        let file = page.locator(handles::file_row("route.txt"));
        expect(file.clone()).to_be_visible().await?;
        let directory_url = page.url();
        ensure!(
            directory_url != project_url,
            "opening a directory must change the route"
        );
        let breadcrumbs = page.locator(handles::FILES_BREADCRUMB);
        expect(breadcrumbs.clone()).to_have_count(3).await?;
        assert_eq!(
            breadcrumbs.all_text_contents().await?,
            ["files", project_name, folder_name]
        );

        page.go_back(None).await?;
        expect(page.locator(handles::file_row(folder_name)))
            .to_be_visible()
            .await?;
        expect(breadcrumbs.clone()).to_have_count(2).await?;
        assert_eq!(page.url(), project_url);
        page.go_forward(None).await?;
        expect(file.clone()).to_be_visible().await?;
        assert_eq!(page.url(), directory_url);
        page.reload(None).await?;
        expect(title.clone()).to_have_text(project_name).await?;
        expect(file.clone()).to_be_visible().await?;
        expect(breadcrumbs.clone()).to_have_count(3).await?;
        assert_eq!(
            breadcrumbs.all_text_contents().await?,
            ["files", project_name, folder_name]
        );

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(file).to_be_visible().await?;
        assert_eq!(page.url(), directory_url);
        page.locator(handles::FILES_BREADCRUMB)
            .first()
            .click(None)
            .await?;
        expect(title).to_have_text("Files").await?;
        expect(page.locator(handles::file_row(project_name)))
            .to_be_visible()
            .await?;
        ensure!(
            page.url().ends_with("/files"),
            "the collection breadcrumb must navigate to Files"
        );
        errors.assert_silent()
    }
    .await
    .with_context(|| format!("directory route URL: {}", spec.session.page.url()));
    spec.finish(outcome).await
}

async fn oversized_folder_workflow(name: &str, viewport: Viewport, mobile: bool) -> Result<()> {
    let Some(spec) = Spec::start_with(name, move |options| {
        options
            .viewport(viewport)
            .is_mobile(mobile)
            .has_touch(mobile)
    })
    .await?
    else {
        return Ok(());
    };
    let outcome = async {
        let home = tempfile::tempdir()?;
        for index in 0..450 {
            std::fs::write(
                home.path().join(format!("entry-{index:03}.txt")),
                "entry body",
            )?;
        }
        std::fs::write(home.path().join("zzneedle.txt"), "needle body")?;
        let server = app::start(ServerOptions {
            home: Some(home.path().to_owned()),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("entry-000.txt")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("zzneedle.txt")))
            .to_have_count(0)
            .await?;

        get_button(page, "Search files").click(None).await?;
        let search = page.locator(handles::FILES_SEARCH_INPUT);
        search.fill("zzneedle", None).await?;
        let needle = page.locator(handles::file_row("zzneedle.txt"));
        expect(needle.clone()).to_be_visible().await?;
        expect(needle.locator(handles::FILES_SEARCH_MATCH))
            .not()
            .to_have_count(0)
            .await?;
        expect(search.clone()).to_have_value("zzneedle").await?;
        search.fill("entry", None).await?;
        expect(page.locator(handles::FILES_SEARCH_NOTICE))
            .to_contain_text("Only the first 200 matches are shown.")
            .await?;
        search.fill("", None).await?;
        get_button(page, "Close file search").click(None).await?;
        expect(page.locator(handles::FILES_SEARCH_NOTICE))
            .to_have_count(0)
            .await?;
        for (last_loaded, next) in [
            ("entry-199.txt", "entry-200.txt"),
            ("entry-399.txt", "entry-400.txt"),
        ] {
            page.locator(handles::file_row(last_loaded))
                .scroll_into_view_if_needed()
                .await?;
            expect(page.locator(handles::file_row(next)))
                .to_have_count(1)
                .await?;
        }
        let needle = page.locator(handles::file_row("zzneedle.txt"));
        needle.scroll_into_view_if_needed().await?;
        expect(needle.clone()).to_be_visible().await?;
        needle.click(None).await?;
        expect(dialog(page)).to_be_visible().await?;
        page.keyboard().press("Escape", None).await?;
        expect(dialog(page)).to_be_hidden().await?;
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("zzneedle.txt")))
            .to_have_count(1)
            .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn oversized_folder_search_and_infinite_scroll_on_phone() -> Result<()> {
    oversized_folder_workflow("oversized_folder_phone", PHONE_VIEWPORT, true).await
}

#[tokio::test]
async fn oversized_folder_search_and_infinite_scroll_on_desktop() -> Result<()> {
    oversized_folder_workflow("oversized_folder_desktop", DESKTOP_VIEWPORT, false).await
}

async fn file_icons_render_at_viewport(
    spec_name: &str,
    viewport: Viewport,
    is_mobile: bool,
) -> Result<()> {
    let Some(spec) = Spec::start_with(spec_name, move |options| {
        options
            .viewport(viewport)
            .is_mobile(is_mobile)
            .has_touch(is_mobile)
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        std::fs::write(home.path().join("unknown.mux"), "unknown file type\n")?;
        let mut options = ServerOptions::tracked_profile(
            "icons",
            vec![TrackedProjectSeed::new(
                home.path().join("docs"),
                "ICO",
                "docs",
                "file_icons",
            )],
            ProfileFileFilterSeed::AllFiles,
        )?;
        options.cwd = Some(home.path().to_path_buf());
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        errors.assert_silent()?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        open_direct_directory(page, home.path()).await?;

        for (entry, icon) in [
            ("notes.md", "markdown"),
            ("docs", "folder_docs"),
            ("browse", "_folder"),
            ("unknown.mux", "_file"),
        ] {
            expect(
                page.locator(handles::file_row(entry))
                    .locator(format!("[data-file-icon=\"{icon}\"]")),
            )
            .to_be_visible()
            .await?;
        }
        expect(
            page.locator(handles::file_row(".."))
                .locator("[data-file-icon]"),
        )
        .to_have_count(0)
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn file_icons_render_on_phone() -> Result<()> {
    file_icons_render_at_viewport("file_icons_phone", PHONE_VIEWPORT, true).await
}

#[tokio::test]
async fn file_icons_render_on_desktop() -> Result<()> {
    file_icons_render_at_viewport("file_icons_desktop", DESKTOP_VIEWPORT, false).await
}

async fn layout_x(locator: &Locator, label: &str) -> Result<f64> {
    Ok(locator
        .bounding_box()
        .await?
        .with_context(|| format!("{label} has no layout box"))?
        .x)
}

async fn assert_bottom_shelf_viewport_geometry(shelf: &Locator) -> Result<()> {
    let layout = shelf
        .bounding_box()
        .await?
        .context("bottom shelf has no layout box")?;
    let viewport_width = f64::from(PHONE_VIEWPORT.width);
    let viewport_height = f64::from(PHONE_VIEWPORT.height);
    let edge_pixels = 4.0;
    let tolerance_pixels = 1.0;

    ensure!(
        (layout.x - edge_pixels).abs() <= tolerance_pixels,
        "bottom shelf left edge is {}px, expected {edge_pixels}px",
        layout.x,
    );
    ensure!(
        (layout.y - edge_pixels).abs() <= tolerance_pixels,
        "bottom shelf top edge is {}px, expected {edge_pixels}px",
        layout.y,
    );
    ensure!(
        (layout.x + layout.width - (viewport_width - edge_pixels)).abs() <= tolerance_pixels,
        "bottom shelf right edge is {}px, expected {}px",
        layout.x + layout.width,
        viewport_width - edge_pixels,
    );
    ensure!(
        (layout.y + layout.height - viewport_height).abs() <= tolerance_pixels,
        "bottom shelf bottom edge is {}px, expected {viewport_height}px",
        layout.y + layout.height,
    );
    Ok(())
}

async fn dismiss_file_shelf_with_drag(page: &Page) -> Result<()> {
    expect(page.locator(handles::BOTTOM_SHELF))
        .to_have_attribute("data-state", "open")
        .await?;
    let drag_surface = page.locator(handles::BOTTOM_SHELF_DRAG_SURFACE);
    let layout = drag_surface
        .bounding_box()
        .await?
        .context("bottom shelf drag surface has no layout box")?;
    let client_x = layout.x + layout.width / 2.0;
    let client_y_start = layout.y + layout.height * 0.2;
    let client_y_end = layout.y + layout.height * 0.9;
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
    expect(filter_has_text(
        &page.locator(handles::TOAST_BUTTON),
        &format!("Updated the Files filter for \"{profile_name}\""),
    ))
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
    project_file.click(None).await?;
    let file_shelf = page.locator(handles::BOTTOM_SHELF);
    expect(file_shelf.clone())
        .to_have_attribute("data-state", "open")
        .await?;
    assert_bottom_shelf_viewport_geometry(&file_shelf).await?;
    let application = page.locator(handles::APPLICATION_ROOT);
    expect(application.clone())
        .to_have_attribute("inert", "")
        .await?;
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
    expect(page.locator(handles::APPLICATION_TAB_BAR))
        .to_be_visible()
        .await?;
    get_button_within(&file_dialog, "Close: project.txt")
        .click(None)
        .await?;
    expect(file_dialog).to_be_hidden().await?;
    expect(file_shelf)
        .to_have_attribute("data-state", "closed")
        .await?;
    expect(application)
        .not()
        .to_have_attribute("inert", "")
        .await?;
    expect(project_file.clone()).to_be_focused().await?;
    Ok(())
}

async fn verify_project_root_navigation(page: &Page) -> Result<()> {
    let file_shelf = page.locator(handles::BOTTOM_SHELF);
    expect(file_shelf.clone()).to_have_count(1).await?;
    expect(file_shelf.clone())
        .to_have_attribute("data-state", "closed")
        .await?;
    let project = page.locator(handles::file_row("docs"));
    let search = get_button(page, "Search files");
    let options = get_button(page, "Files options");
    expect(search.clone()).to_be_visible().await?;
    expect(options.clone()).to_be_visible().await?;
    expect(get_button(page, "Upload file"))
        .to_have_count(0)
        .await?;
    let search_x = layout_x(&search, "file search button").await?;
    let options_x = layout_x(&options, "Files options button").await?;
    assert!(
        options_x < search_x && search_x - options_x < 60.0,
        "search and options should stay adjacent when upload is unavailable",
    );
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
    preview.click(None).await?;
    let rendered = page.locator(handles::FILES_HTML_FRAME);
    assert_eq!(
        rendered.get_attribute("sandbox").await?,
        None,
        "active HTML preview must not be sandboxed"
    );
    expect(rendered)
        .to_have_attribute("referrerpolicy", "no-referrer")
        .await?;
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
    let rendered_document = page.frame_locator(handles::FILES_HTML_FRAME.selector());
    let activate_preview = rendered_document.locator("#activate-preview");
    expect(activate_preview.clone())
        .to_have_text("Activate preview")
        .await?;
    activate_preview.press("Enter", None).await?;
    expect(rendered_document.locator("#interaction-status"))
        .to_have_text("preview activated")
        .await?;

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
    source
        .dblclick(Some(
            ClickOptions::builder()
                .position(Position { x: 48.0, y: 14.0 })
                .build(),
        ))
        .await?;
    let selected_text: String = source.evaluate(SELECTED_TEXT_SCRIPT, None::<()>).await?;
    ensure!(
        matches!(selected_text.trim(), "doctype" | "html"),
        "double-clicking the HTML source selected {selected_text:?} instead of a source token"
    );
    dismiss_file_shelf_with_drag(page).await?;
    expect(preview.clone()).to_be_focused().await?;

    page.emulate_media(Some(
        EmulateMediaOptions::builder()
            .reduced_motion(ReducedMotion::Reduce)
            .build(),
    ))
    .await?;
    notes.click(None).await?;
    expect(dialog(page)).to_be_visible().await?;
    expect(page.locator(handles::FILES_PREVIEW_MODE))
        .to_have_count(0)
        .await?;
    page.keyboard().press("End", None).await?;
    expect(dialog(page)).to_be_hidden().await?;
    expect(notes.clone()).to_be_focused().await?;
    Ok(())
}

/// A saved profile filter never blocks direct browsing, search, or file preview.
#[tokio::test]
async fn saved_filter_keeps_direct_browsing_and_preview_available() -> Result<()> {
    let Some(spec) = Spec::start("files_journey").await? else {
        return Ok(());
    };

    let outcome = async {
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
        let server = app::start(options).await?;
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
        inner.click(None).await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Files")
            .await?;
        expect(page.locator(handles::FILES_TITLE))
            .to_have_text("browse")
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text("inner file body")
            .await?;
        expect(page.locator(handles::APP_BAR_NAVIGATION))
            .to_have_count(0)
            .await?;
        expect(page.locator(handles::BOTTOM_SHELF))
            .to_have_attribute("data-state", "open")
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

async fn verify_file_search_header(page: &Page) -> Result<(Locator, Locator)> {
    let search_button = page.locator(handles::FILES_SEARCH_BUTTON);
    search_button.click(None).await?;
    let search = page.locator(handles::FILES_SEARCH_INPUT);
    expect(search.clone()).to_be_focused().await?;
    expect(search.clone())
        .to_have_attribute("maxlength", "256")
        .await?;
    expect(get_button(page, "Upload file"))
        .to_be_hidden()
        .await?;
    expect(get_button(page, "Files options"))
        .to_be_hidden()
        .await?;
    search.fill("draft query", None).await?;
    filter_has_text(&page.locator("p"), "No matches.")
        .click(None)
        .await?;
    expect(search.clone()).to_be_hidden().await?;
    expect(search.clone()).to_have_value("draft query").await?;
    search_button.click(None).await?;
    expect(search.clone()).to_be_focused().await?;
    expect(search.clone()).to_have_value("draft query").await?;
    Ok((search_button, search))
}

async fn verify_file_search_modes(page: &Page, origin: &str) -> Result<()> {
    page.goto(origin, None).await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    let (search_button, search) = verify_file_search_header(page).await?;

    let mode = page.locator(handles::FILES_SEARCH_MODE);
    expect(mode.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    search.fill("  my    query a  ", None).await?;
    expect(page.locator(handles::file_row("My Query A.rs")))
        .to_have_count(0)
        .await?;
    expect(filter_has_text(&page.locator("p"), "No matches."))
        .to_be_visible()
        .await?;

    mode.click(None).await?;
    expect(mode.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let recursive_result = page.locator(handles::file_row("My Query A.rs"));
    expect(recursive_result.clone()).to_be_visible().await?;
    expect(recursive_result.clone())
        .to_contain_text("crates/tool/src")
        .await?;
    expect(
        recursive_result
            .clone()
            .locator(handles::FILES_SEARCH_MATCH),
    )
    .not()
    .to_have_count(0)
    .await?;

    recursive_result.click(None).await?;
    expect(dialog(page)).to_be_visible().await?;
    expect(search.clone()).to_be_hidden().await?;
    expect(search_button.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    expect(search_button.clone())
        .to_have_attribute("aria-label", "Edit active file search")
        .await?;
    page.keyboard().press("Escape", None).await?;
    expect(dialog(page)).to_be_hidden().await?;

    search_button.click(None).await?;
    expect(search.clone()).to_have_value("my query a").await?;
    search.fill("crates", None).await?;
    mode.click(None).await?;
    expect(mode.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    let crates = page.locator(handles::file_row("crates"));
    expect(crates.clone()).to_be_visible().await?;
    crates.click(None).await?;
    expect(search.clone()).to_be_hidden().await?;
    expect(search.clone()).to_have_value("").await?;
    expect(search_button.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect(page.locator(handles::file_row("tool")))
        .to_be_visible()
        .await?;

    search_button.click(None).await?;
    mode.click(None).await?;
    expect(mode.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.reload(None).await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect(page.locator(handles::FILES_TITLE))
        .to_be_visible()
        .await?;
    page.locator(handles::FILES_SEARCH_BUTTON)
        .click(None)
        .await?;
    expect(page.locator(handles::FILES_SEARCH_MODE))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    Ok(())
}

#[tokio::test]
async fn file_search_switches_between_folder_and_recursive_without_losing_context() -> Result<()> {
    let Some(spec) = Spec::start("file_search_modes").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        let source = home.path().join("crates/tool/src");
        std::fs::create_dir_all(&source)?;
        std::fs::write(source.join("My Query A.rs"), "recursive result\n")?;
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            profile: Some(ProfileSeed {
                profile_name: "files".into(),
                project_ids: Vec::new(),
                file_filter: ProfileFileFilterSeed::AllFiles,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;
        verify_file_search_modes(page, &server.origin()).await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

/// A browser-selected file is sent only after its absolute destination folder is confirmed.
#[tokio::test]
async fn uploads_a_browser_file_after_destination_confirmation() -> Result<()> {
    let Some(spec) = Spec::start("file_upload_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = home_fixture()?;
        let destination = home.path().join("browser-note.md");
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            profile: Some(ProfileSeed {
                profile_name: "files".into(),
                project_ids: Vec::new(),
                file_filter: ProfileFileFilterSeed::AllFiles,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        let search = get_button(page, "Search files");
        let upload = get_button(page, "Upload file");
        let options = get_button(page, "Files options");
        expect(upload.clone()).to_be_enabled().await?;
        let search_x = layout_x(&search, "file search button").await?;
        let upload_x = layout_x(&upload, "file upload button").await?;
        let options_x = layout_x(&options, "Files options button").await?;
        assert!(upload_x < options_x && options_x < search_x);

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
        page.locator(handles::FILES_UPLOAD_INPUT)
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
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Uploaded \"browser-note.md\"",
        ))
        .to_be_visible()
        .await?;

        let uploaded = page.locator(handles::file_row("browser-note.md"));
        expect(uploaded.clone()).to_be_visible().await?;
        uploaded.click(None).await?;
        expect(page.locator(handles::BOTTOM_SHELF))
            .to_have_attribute("data-state", "open")
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text("uploaded through the browser")
            .await?;
        errors.assert_silent()?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
