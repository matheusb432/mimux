use anyhow::{Context as _, Result};
use mimux_client::request;
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser::Engine,
    console, handles,
    spec::Spec,
    terminal,
};
use mimux_wire::pb;
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, GetByRoleOptions},
};

#[tokio::test]
async fn project_switching_restores_section_and_updates_files_appearance() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let one = workspace.path().join("one");
    let two = workspace.path().join("two");
    let three = workspace.path().join("three");
    for directory in [&one, &two, &three] {
        std::fs::create_dir(directory)?;
        for index in 0..40 {
            std::fs::write(directory.join(format!("entry-{index:02}.txt")), "workspace")?;
        }
    }
    let options = ServerOptions::tracked_profile(
        "work",
        vec![
            TrackedProjectSeed::new(&one, "ONE", "one", "one"),
            TrackedProjectSeed::new(&two, "TWO", "two", "two"),
            TrackedProjectSeed::new(&three, "THR", "three", "three"),
        ],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("workspace_swipes", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let content = page.locator(".terminal-session-panel[aria-hidden=false]");
        let errors = console::capture_errors(page).await?;
        let client = spec.server.client().await?;
        for (project_id, icon) in [("ONE", "terminal"), ("TWO", "folder")] {
            client
                .projects()
                .set_project_appearance(request(pb::SetProjectAppearanceRequest {
                    project_id: project_id.into(),
                    icon: icon.into(),
                    color_override: Some("#f47700".into()),
                    terminal_tab_title: pb::ProjectTerminalTabTitle::IconSessionName.into(),
                }))
                .await?;
        }
        spec.server.authorize(page).await?;
        page.goto(&spec.server.url("/workspaces/projects/two/1/files"), None)
            .await?;
        expect(content.locator(handles::FILES_TITLE))
            .to_have_text("two")
            .await?;
        page.goto(&spec.server.url("/workspaces/projects/one/1/files"), None)
            .await?;
        expect(page.get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("entry-00.txt").exact(true)),
        ))
        .to_be_visible()
        .await?;
        let icon = content.locator(".ui-page-title-icon [data-testid]");
        let first_icon = icon.get_attribute("data-testid").await?;
        // playwright-rs has no scroll offset accessor.
        let scrolled = || async {
            content
                .locator(".ui-screen-body")
                .evaluate("node => node.scrollTop > 0", None::<()>)
                .await
                .map_err(Into::into)
        };
        if spec.session.engine == Engine::Chromium {
            drag(&spec, (0.5, 0.8), (0.5, 0.2)).await?;
            mimux_e2e::poll::until(
                "vertical file scrolling remains native",
                std::time::Duration::from_secs(3),
                scrolled,
            )
            .await?;
        }
        drag(&spec, (0.8, 0.5), (0.2, 0.5)).await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/two/1/files"))
            .await?;
        expect(content.locator(handles::FILES_TITLE))
            .to_have_text("two")
            .await?;
        expect(icon)
            .not()
            .to_have_attribute("data-testid", &first_icon.context("first project icon")?)
            .await?;

        terminal::open_controls(page).await?;
        page.get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Settings").exact(true)),
        )
        .click(None)
        .await?;
        expect(page.get_by_test_id("project-terminal-layout"))
            .to_be_visible()
            .await?;
        drag(&spec, (0.2, 0.5), (0.8, 0.5)).await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/one/1/files"))
            .await?;
        scrub_rail_on_release(&spec).await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

async fn drag(spec: &Spec, start: (f64, f64), end: (f64, f64)) -> Result<()> {
    let surface = spec
        .session
        .page
        .locator(".terminal-session-panel[aria-hidden=false] .ui-screen-body:visible");
    let bounds = surface
        .bounding_box()
        .await?
        .context("workspace scroll surface bounds")?;
    let position = |(x, y): (f64, f64)| (bounds.x + bounds.width * x, bounds.y + bounds.height * y);
    let (start, end) = (position(start), position(end));
    if spec.session.engine == Engine::Chromium {
        // Native touch exercises scroll arbitration and implicit capture; DOM dispatch cannot.
        let cdp = spec
            .session
            .context
            .new_cdp_session(&spec.session.page)
            .await?;
        for (kind, progress) in [
            ("touchStart", Some(0.0)),
            ("touchMove", Some(0.25)),
            ("touchMove", Some(0.5)),
            ("touchMove", Some(0.75)),
            ("touchMove", Some(1.0)),
            ("touchEnd", None),
        ] {
            let points: Vec<_> = progress
                .into_iter()
                .map(|progress| {
                    serde_json::json!({
                        "x": start.0 + (end.0 - start.0) * progress,
                        "y": start.1 + (end.1 - start.1) * progress, "id": 1,
                    })
                })
                .collect();
            cdp.send(
                "Input.dispatchTouchEvent",
                Some(serde_json::json!({ "type": kind, "touchPoints": points })),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;
            if kind == "touchMove" && progress == Some(0.75) && (start.1 - end.1).abs() < 0.5 {
                let held = surface
                    .bounding_box()
                    .await?
                    .context("held content bounds")?;
                anyhow::ensure!(
                    (held.x - bounds.x).abs() < 0.5,
                    "content must stay stationary while the rail moves"
                );
            }
        }
        cdp.detach().await?;
    } else {
        // WebKit has no native touch-drag binding. Include child capture loss during transfer.
        for (event, (x, y)) in [
            ("pointerdown", start),
            ("pointermove", end),
            ("lostpointercapture", end),
            ("pointerup", end),
        ] {
            surface
                .dispatch_event(
                    event,
                    Some(serde_json::json!({
                        "pointerId": 1, "pointerType": "touch", "isPrimary": true,
                        "clientX": x, "clientY": y,
                        "button": 0, "buttons": i32::from(event != "pointerup"),
                        "bubbles": true, "cancelable": true,
                    })),
                )
                .await?;
        }
    }
    Ok(())
}

async fn scrub_rail_on_release(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    let rail = page.locator("[data-testid=terminal-tabs] > .ui-tab-rail-scrolling");
    mimux_e2e::poll::until(
        "previous navigation has centered its tab",
        std::time::Duration::from_secs(3),
        || async {
            let rail = rail.bounding_box().await?.context("rail bounds")?;
            let active = page
                .locator(handles::terminal_tab("one"))
                .bounding_box()
                .await?
                .context("active tab bounds")?;
            Ok((active.x + active.width / 2.0 - rail.x - rail.width / 2.0).abs() < 1.0)
        },
    )
    .await?;
    let bounds = rail.bounding_box().await?.context("rail bounds")?;
    let mouse = page.mouse();
    let y = bounds.y + bounds.height / 2.0;
    let x = |fraction: f64| bounds.x + bounds.width * fraction;
    for (step, fraction) in [(0, 0.9), (1, 0.7), (2, 0.23), (3, 0.23)] {
        mouse.move_to(x(fraction), y, None).await?;
        match step {
            0 => mouse.down(None).await?,
            3 => mouse.up(None).await?,
            _ => {}
        }
        if step == 1 {
            // A pause beyond the former debounce must not navigate or recenter the held rail.
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        }
        if step == 1 || step == 2 {
            let name = if step == 1 { "two" } else { "three" };
            expect(page.locator(handles::terminal_tab(name)))
                .to_have_attribute("data-pending", "true")
                .await?;
            expect_page(page)
                .to_have_url(&spec.server.url("/workspaces/projects/one/1/files"))
                .await?;
        }
        if step == 1 {
            assert_pending_rail_feedback(spec).await?;
        }
    }
    expect_page(page)
        .to_have_url(&spec.server.url("/workspaces/projects/thr/1/terminal"))
        .await?;
    Ok(())
}

async fn assert_pending_rail_feedback(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    let active_segments = page
        .locator(handles::terminal_tab("one"))
        .locator(".terminal-session-segments");
    let active_segments_opacity: f64 = active_segments
        .evaluate(
            "node => Number.parseFloat(getComputedStyle(node).opacity)",
            None::<()>,
        )
        .await?;
    anyhow::ensure!(
        active_segments_opacity == 0.0,
        "the current underline must yield while another destination is pending"
    );
    expect(page.locator(".terminal-session-segment[data-pending=true]"))
        .to_have_count(1)
        .await?;
    let indicator = page
        .locator(handles::terminal_tab("two"))
        .locator(".terminal-session-segment[data-pending=true]");
    let indicator_bounds = indicator
        .bounding_box()
        .await?
        .context("pending underline")?;
    anyhow::ensure!(
        indicator_bounds.width > 1.0,
        "pending underline must visibly fill"
    );
    let indicator_opacity: f64 = indicator
        .evaluate(
            "node => Number.parseFloat(getComputedStyle(node).opacity)",
            None::<()>,
        )
        .await?;
    anyhow::ensure!(
        indicator_opacity > 0.0 && indicator_opacity < 0.55,
        "pending underline opacity must represent partial swipe progress"
    );
    let indicator_transform: String = indicator
        .evaluate("node => getComputedStyle(node).transform", None::<()>)
        .await?;
    anyhow::ensure!(
        indicator_transform == "none",
        "pending underline feedback must not scale behind the gesture"
    );
    expect(
        page.locator(handles::terminal_tab("two"))
            .locator(".ui-tab-rail-pending-indicator"),
    )
    .to_have_count(0)
    .await?;
    mimux_e2e::evidence::Recording::new(spec.session.engine, "workspace-rail-pending")?
        .finish(page, true)
        .await?;
    Ok(())
}
