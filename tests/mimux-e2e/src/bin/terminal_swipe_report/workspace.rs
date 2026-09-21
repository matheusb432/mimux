use std::path::PathBuf;

use playwright_rs::{expect_page, protocol::AriaRole};

use super::*;

pub(super) struct Baselines {
    root: PathBuf,
    sections: Vec<(&'static str, ReportCompatibility<String>, Option<Report>)>,
}

impl Baselines {
    pub(super) fn read(root: &Path, update: bool) -> Result<Self> {
        let mut sections = Vec::new();
        for section in ["files", "settings"] {
            let compatibility = ReportCompatibility::release(format!(
                "workspace-swipe-v1:{section}:chromium-phone:3,12-projects:24-gestures:1000ms:warm:40-files"
            ))?;
            let path = root
                .join(ARTIFACTS)
                .join(format!("{section}-baseline.json"));
            sections.push((
                section,
                compatibility.clone(),
                read_baseline(&path, &compatibility, update)?,
            ));
        }
        Ok(Self {
            root: root.to_owned(),
            sections,
        })
    }

    pub(super) async fn measure(self, update: bool) -> Result<()> {
        let mut failures = Vec::new();
        for (section, compatibility, baseline) in self.sections {
            if let Err(error) = measure_section(
                &self.root,
                section,
                compatibility,
                baseline.as_ref(),
                update,
            )
            .await
            {
                failures.push(format!("{section}: {error:#}"));
            }
        }
        ensure!(failures.is_empty(), "{}", failures.join("\n"));
        Ok(())
    }
}

async fn measure_section(
    root: &Path,
    section: &str,
    compatibility: ReportCompatibility<String>,
    baseline: Option<&Report>,
    update: bool,
) -> Result<()> {
    let mut samples = Vec::new();
    for launch in 1..=3 {
        for projects in [3, 12] {
            let sample = tokio::time::timeout(Duration::from_secs(120), measure(projects, section))
                .await??;
            println!(
                "launch {launch}, {projects} projects, {section}: {} swipes",
                sample.swipes.len()
            );
            samples.push(sample);
        }
    }
    let report = Report {
        schema_version: 2,
        compatibility,
        source: custom_report::source_identity(root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    let directory = root.join(ARTIFACTS);
    custom_report::write_json_atomic(
        &directory.join(format!("{section}-current.json")),
        &report,
        "workspace swipe report",
    )?;
    let mut within_budget = true;
    for projects in [3, 12] {
        println!("{section}, {projects} projects (warm)");
        let current = metrics(&report, projects, false)?;
        print_metrics("current", &current);
        if let Some(baseline) = baseline {
            let before = metrics(baseline, projects, false)?;
            print_metrics("baseline", &before);
            within_budget &= check_budget(&current, &before).is_ok();
        }
    }
    ensure!(
        within_budget,
        "{section} swipes exceeded a performance budget"
    );
    if update {
        custom_report::write_json_atomic(
            &directory.join(format!("{section}-baseline.json")),
            &report,
            "workspace swipe baseline",
        )?;
    }
    Ok(())
}

async fn measure(projects: usize, section: &str) -> Result<Sample> {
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
    for project in [1, 0] {
        page.goto(
            &server.url(&format!(
                "/workspaces/projects/{}/1/{section}",
                PROJECT_IDS[project].to_ascii_lowercase()
            )),
            None,
        )
        .await?;
        if section == "files" {
            expect(page.locator(format!("{}:visible", handles::FILES_TITLE.selector())))
                .to_have_text(&format!("swipe-{project:02}"))
                .await?;
        } else {
            expect(page.get_by_test_id("project-terminal-layout"))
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
    for index in 0..SWIPES {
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
                "/workspaces/projects/{}/1/{section}",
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
