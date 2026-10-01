use anyhow::{Context as _, Result, ensure};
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
        open_project_terminal(&spec, "thr").await?;
        page.goto(&spec.server.url("/workspaces/projects/two/1/files"), None)
            .await?;
        expect(content.locator(handles::FILES_TITLE))
            .to_have_text("two")
            .await?;
        page.goto(&spec.server.url("/workspaces/projects/one/1/files"), None)
            .await?;
        expect(content.locator(handles::FILES_TITLE))
            .to_have_text("one")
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
            Some(GetByRoleOptions::default().name("Project").exact(true)),
        )
        .click(None)
        .await?;
        expect(page.get_by_label("Display name", true))
            .to_be_visible()
            .await?;
        drag(&spec, (0.2, 0.5), (0.8, 0.5)).await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/one/1/files"))
            .await?;
        scrub_rail_on_release(&spec).await?;
        scrub_past_closed_tab(&spec).await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn disabled_preview_separates_rail_and_body_swipes() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let one = workspace.path().join("one");
    let two = workspace.path().join("two");
    let three = workspace.path().join("three");
    for directory in [&one, &two, &three] {
        std::fs::create_dir(directory)?;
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
    let spec = Spec::start("workspace_rail_preference", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.url("/settings/system"), None)
            .await?;
        let preference = page.get_by_test_id("workspace-rail-preview-toggle");
        expect(preference.clone())
            .to_have_attribute("aria-checked", "true")
            .await?;
        preference.click(None).await?;
        expect(preference)
            .to_have_attribute("aria-checked", "false")
            .await?;

        for project in ["thr", "two"] {
            open_project_terminal(&spec, project).await?;
        }
        page.goto(&spec.server.url("/workspaces/projects/one/1/files"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_TABS))
            .to_be_visible()
            .await?;
        assert_tab_centered(&spec, "one").await?;
        swipe_rail_without_preview(&spec).await?;
        drag(&spec, (0.8, 0.5), (0.2, 0.5)).await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/two/1/terminal"))
            .await?;
        assert_tab_centered(&spec, "two").await?;
        assert_manual_rail_scroll_persists(&spec).await?;
        page.goto(&spec.server.url("/workspaces/projects/two/1/files"), None)
            .await?;
        expect(
            page.locator(".terminal-session-panel[aria-hidden=false]")
                .locator(handles::FILES_TITLE),
        )
        .to_have_text("two")
        .await?;
        drag(&spec, (0.8, 0.5), (0.2, 0.5)).await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/thr/1/terminal"))
            .await?;
        assert_tab_centered(&spec, "three").await?;
        page.locator(handles::terminal_tab("two"))
            .locator(".ui-tab-rail-item-trigger")
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&spec.server.url("/workspaces/projects/two/1/files"))
            .await?;
        assert_tab_centered(&spec, "two").await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

async fn open_project_terminal(spec: &Spec, project: &str) -> Result<()> {
    let page = &spec.session.page;
    page.goto(
        &spec
            .server
            .url(&format!("/workspaces/projects/{project}/1/terminal")),
        None,
    )
    .await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn swipe_rail_without_preview(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    let rail = page.locator("[data-testid=terminal-tabs] > .ui-tab-rail-scrolling");
    let first = page.locator(handles::terminal_tab("one"));
    let before = first.bounding_box().await?.context("first tab bounds")?;
    let rail_bounds = rail.bounding_box().await?.context("rail bounds")?;
    let y = rail_bounds.y + rail_bounds.height / 2.0;
    let x = |fraction: f64| rail_bounds.x + rail_bounds.width * fraction;
    if spec.session.engine == Engine::Chromium {
        let cdp = spec.session.context.new_cdp_session(page).await?;
        for (kind, fraction) in [
            ("touchStart", Some(0.9)),
            ("touchMove", Some(0.7)),
            ("touchMove", Some(0.4)),
            ("touchMove", Some(0.1)),
            ("touchEnd", None),
        ] {
            let points: Vec<_> = fraction
                .into_iter()
                .map(|fraction| serde_json::json!({ "x": x(fraction), "y": y, "id": 1 }))
                .collect();
            cdp.send(
                "Input.dispatchTouchEvent",
                Some(serde_json::json!({ "type": kind, "touchPoints": points })),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;
        }
        cdp.detach().await?;
        mimux_e2e::poll::until(
            "rail swipe scrolls without changing selection",
            std::time::Duration::from_secs(3),
            || async {
                let current = first.bounding_box().await?.context("first tab bounds")?;
                Ok(before.x - current.x > 20.0)
            },
        )
        .await?;
    } else {
        let mouse = page.mouse();
        mouse.move_to(x(0.9), y, None).await?;
        mouse.down(None).await?;
        mouse.move_to(x(0.1), y, None).await?;
        mouse.up(None).await?;
    }
    expect(rail.locator("[data-pending=true]"))
        .to_have_count(0)
        .await?;
    expect_page(page)
        .to_have_url(&spec.server.url("/workspaces/projects/one/1/files"))
        .await?;
    if spec.session.engine == Engine::Chromium {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        let after = first
            .bounding_box()
            .await?
            .context("scrolled first tab bounds")?;
        ensure!(
            before.x - after.x > 20.0,
            "rail swipe must leave manual scrolling under user control"
        );
    }
    Ok(())
}

async fn assert_manual_rail_scroll_persists(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    let rail = page.locator("[data-testid=terminal-tabs] > .ui-tab-rail-scrolling");
    let second = page.locator(handles::terminal_tab("two"));
    let rail_bounds = rail.bounding_box().await?.context("rail bounds")?;
    let mouse = page.mouse();
    mouse
        .move_to(
            rail_bounds.x + rail_bounds.width / 2.0,
            rail_bounds.y + rail_bounds.height / 2.0,
            None,
        )
        .await?;
    mouse.wheel(80.0, 0.0).await?;
    mimux_e2e::poll::until(
        "manual rail scrolling moves the selected tab",
        std::time::Duration::from_secs(3),
        || async {
            let rail = rail.bounding_box().await?.context("rail bounds")?;
            let tab = second.bounding_box().await?.context("tab bounds")?;
            Ok((tab.x + tab.width / 2.0 - rail.x - rail.width / 2.0).abs() > 20.0)
        },
    )
    .await?;
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let rail_bounds = rail.bounding_box().await?.context("rail bounds")?;
    let second_bounds = second.bounding_box().await?.context("second tab bounds")?;
    ensure!(
        (second_bounds.x + second_bounds.width / 2.0 - rail_bounds.x - rail_bounds.width / 2.0)
            .abs()
            > 20.0,
        "manual rail scrolling must remain under user control until another tab activates"
    );
    Ok(())
}

async fn assert_tab_centered(spec: &Spec, name: &str) -> Result<()> {
    let rail = spec
        .session
        .page
        .locator("[data-testid=terminal-tabs] > .ui-tab-rail-scrolling");
    let tab = spec.session.page.locator(handles::terminal_tab(name));
    mimux_e2e::poll::until(
        "selected tab is centered",
        std::time::Duration::from_secs(3),
        || async {
            let rail = rail.bounding_box().await?.context("rail bounds")?;
            let tab = tab.bounding_box().await?.context("tab bounds")?;
            Ok((tab.x + tab.width / 2.0 - rail.x - rail.width / 2.0).abs() < 1.0)
        },
    )
    .await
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
                    "content must stay stationary during a horizontal swipe"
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

async fn scrub_past_closed_tab(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    let closed = page.locator(handles::terminal_tab("two"));
    closed
        .locator(".ui-tab-rail-item-trigger")
        .click(None)
        .await?;
    closed
        .get_by_role(
            AriaRole::Button,
            Some(
                GetByRoleOptions::default()
                    .name("Close terminal tab")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(closed.clone())
        .to_have_attribute("data-available", "false")
        .await?;
    page.locator(handles::terminal_tab("three"))
        .locator(".ui-tab-rail-item-trigger")
        .click(None)
        .await?;
    let rail = page.locator("[data-testid=terminal-tabs] > .ui-tab-rail-scrolling");
    for (from, to, direction, path) in [
        ("three", "one", 1.0, "/workspaces/projects/one/1/files"),
        ("one", "three", -1.0, "/workspaces/projects/thr/1/terminal"),
    ] {
        assert_tab_centered(spec, from).await?;
        let bounds = rail.bounding_box().await?.context("rail bounds")?;
        let x = bounds.x + bounds.width / 2.0;
        let y = bounds.y + bounds.height / 2.0;
        let mouse = page.mouse();
        mouse.move_to(x, y, None).await?;
        mouse.down(None).await?;
        mouse
            .move_to(x + direction * bounds.width / 3.0, y, None)
            .await?;
        expect(page.locator(handles::terminal_tab(to)))
            .to_have_attribute("data-pending", "true")
            .await?;
        expect(page.locator(handles::terminal_tab(from)))
            .to_have_attribute("data-active", "true")
            .await?;
        expect(closed.clone())
            .not()
            .to_have_attribute("data-pending", "true")
            .await?;
        mouse.up(None).await?;
        expect_page(page)
            .to_have_url(&spec.server.url(path))
            .await?;
    }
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
