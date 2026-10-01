use playwright_rs::{expect_page, protocol::AriaRole};

use super::*;

pub(super) const WORKLOADS: [(usize, bool); 2] = [(3, false), (12, false)];

/// A workspace section whose project contexts swipe side by side.
#[derive(Clone, Copy)]
pub(super) enum WorkspaceSection {
    Files,
    Settings,
}

impl WorkspaceSection {
    /// The section's route segment and report name.
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Settings => "settings",
        }
    }

    pub(super) const fn file_prefix(self) -> &'static str {
        match self {
            Self::Files => "files-",
            Self::Settings => "settings-",
        }
    }
}

pub(super) async fn measure(
    step: &mut Step<'_>,
    projects: usize,
    section: WorkspaceSection,
) -> Result<Sample> {
    let section_name = section.name();
    step.phase("starting server");
    let workspace = tempfile::tempdir()?;
    let options = swipe_server_options(workspace.path(), projects, false)?;
    for project in 0..projects {
        for file in 0..40 {
            fs::write(
                workspace
                    .path()
                    .join(format!("swipe-{project:02}/note-{file:02}.txt")),
                "workspace fixture",
            )?;
        }
    }
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let page = &session.page;
    server.authorize(page).await?;
    step.phase("opening workspaces");
    for project in [1, 0] {
        page.goto(
            &server.url(&format!(
                "/workspaces/projects/{}/1/{section_name}",
                PROJECT_IDS[project].to_ascii_lowercase()
            )),
            None,
        )
        .await?;
        if matches!(section, WorkspaceSection::Files) {
            expect(page.locator(format!("{}:visible", handles::FILES_TITLE.selector())))
                .to_have_text(&format!("swipe-{project:02}"))
                .await?;
        } else {
            expect(page.get_by_label("Display name", true))
                .to_be_visible()
                .await?;
        }
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let tree = ProcessTree::new(std::process::id())?;
    let mut rss = tree.rss_bytes()?;
    let mut cpu_ns = 0;
    let mut swipes = Vec::new();
    let mut first_active = true;
    let host = page.locator(".workspace-swipe-content:visible");
    let bounds = host
        .bounding_box()
        .await?
        .context("workspace has no layout")?;
    step.phase("swiping");
    for index in 0..SWIPES {
        step.count(index, SWIPES);
        let name = if first_active { "swipe-00" } else { "swipe-01" };
        let host = page.locator(format!(
            "[data-context-name='{name}'] .workspace-swipe-content"
        ));
        host.evaluate::<(), ()>(OBSERVE_SWIPE, None).await?;
        let cpu_start = tree.cpu_time_ns()?;
        swipe(
            &host,
            bounds.x + bounds.width * if first_active { 0.8 } else { 0.2 },
            bounds.x + bounds.width * if first_active { 0.2 } else { 0.8 },
            bounds.y + bounds.height / 2.0,
            index % 4,
        )
        .await?;
        rss = rss.max(tree.rss_bytes()?);
        let measurement: Swipe = host.evaluate("async host => { const result = await host.__swipeMeasurement; delete host.__swipeMeasurement; return result; }", None::<()>).await?;
        cpu_ns += tree.cpu_time_ns()?.saturating_sub(cpu_start);
        swipes.push(measurement);
        rss = rss.max(tree.rss_bytes()?);
        if index % 4 < 2 {
            first_active = !first_active;
        }
        let name = if first_active { "swipe-00" } else { "swipe-01" };
        expect(
            page.locator(handles::terminal_tab(name))
                .get_by_role(AriaRole::Button, None),
        )
        .to_have_attribute("aria-pressed", "true")
        .await?;
        expect_page(page)
            .to_have_url(&server.url(&format!(
                "/workspaces/projects/{}/1/{section_name}",
                PROJECT_IDS[usize::from(!first_active)].to_ascii_lowercase()
            )))
            .await?;
    }
    session.close().await?;
    Ok(Sample {
        projects,
        output: false,
        swipes,
        process_cpu_ns: cpu_ns,
        process_rss_bytes_max: rss,
    })
}
