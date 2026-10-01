use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console,
    evidence::Recording,
    handles, poll,
    spec::Spec,
    terminal,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions},
};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one rendering scenario covers drawer geometry and vertical disclosure gestures"
)]
async fn centered_drawer_and_vertical_gestures_preserve_terminal_space() -> Result<()> {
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
            TrackedProjectSeed::new(&three, "TRI", "three", "three"),
        ],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("terminal_drawer", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        spec.server.authorize(page).await?;
        for session in ["three", "two"] {
            page.goto(&spec.server.url(&format!("/terminal?term={session}")), None)
                .await?;
            expect(page.locator(handles::TERM_HOST))
                .to_be_visible()
                .await?;
        }
        let rail = page.locator(handles::TERMINAL_TABS);
        let scrolling = rail.locator(":scope > .ui-tab-rail-scrolling");
        let tab = page.locator(handles::terminal_tab("two"));
        poll::until(
            "active project is centered",
            Duration::from_secs(5),
            || async {
                let rail = scrolling.bounding_box().await?.context("scrolling rail bounds")?;
                let tab = tab.bounding_box().await?.context("tab bounds")?;
                Ok((rail.x + rail.width / 2.0 - tab.x - tab.width / 2.0).abs() < 1.0)
            },
        )
        .await?;
        let rail_bounds = rail.bounding_box().await?.context("rail bounds")?;
        let scrolling_bounds = scrolling.bounding_box().await?.context("scrolling rail bounds")?;
        let tab_bounds = tab.bounding_box().await?.context("tab bounds")?;
        ensure!((tab_bounds.width - scrolling_bounds.width / 3.0).abs() < 1.0);
        let grip = page
            .locator(".ui-tab-rail-drawer-trigger")
            .bounding_box()
            .await?
            .context("grip bounds")?;
        ensure!(grip.height >= 32.0 && grip.width >= 64.0, "the compact drawer handle must remain easy to reach");
        let home = rail.locator(".ui-tab-rail-leading button");
        let home_bounds = home.bounding_box().await?.context("Home bounds")?;
        ensure!(home_bounds.x >= rail_bounds.x && home_bounds.x + home_bounds.width <= rail_bounds.x + rail_bounds.width, "Home must remain reachable outside the scrolling rail");
        ensure!(home_bounds.width >= 44.0 && home_bounds.height >= 44.0);
        let viewport = page
            .locator(handles::TERM_HOST)
            .bounding_box()
            .await?
            .context("terminal bounds")?;
        ensure!((viewport.y - rail_bounds.y - rail_bounds.height).abs() < 1.0,
            "the drawer must overlay the terminal without reserving a second header row");
        Recording::new(spec.session.engine, "terminal-drawer-collapsed")?
            .finish(page, true)
            .await?;
        let drawer = page.locator(".ui-tab-rail-drawer");
        // playwright-rs has no animation-frame observer; sample the rendered handle trajectory.
        drawer.evaluate::<(), ()>(r"drawer => {
            drawer.__motion = new Promise(resolve => {
                drawer.addEventListener('click', () => {
                    const grip = drawer.querySelector('.ui-tab-rail-drawer-grip');
                    const panel = drawer.querySelector('.ui-tab-rail-drawer-panel');
                    const positions = [[grip.getBoundingClientRect().y, panel.getBoundingClientRect().bottom]];
                    const started = performance.now();
                    function frame() {
                        positions.push([grip.getBoundingClientRect().y, panel.getBoundingClientRect().bottom]);
                        if (performance.now() - started < 300) requestAnimationFrame(frame);
                        else resolve(positions);
                    }
                    requestAnimationFrame(frame);
                }, { once: true, capture: true });
            });
        }", None).await?;
        terminal::open_controls(page).await?;
        let positions: Vec<[f64; 2]> = drawer.evaluate("async drawer => await drawer.__motion", None::<()>).await?;
        let start = positions.first().context("drawer start")?[0];
        let end = positions.last().context("drawer end")?[0];
        ensure!(end - start > 20.0, "drawer handle must travel with the panel");
        ensure!(positions.iter().any(|position| position[0] > start + 2.0 && position[0] < end - 2.0), "drawer must animate through intermediate positions");
        ensure!(positions.iter().all(|position| (position[0] - position[1]).abs() < 2.0), "handle must stay attached to the panel");
        let panel = page.get_by_role(
            AriaRole::Region,
            Some(
                GetByRoleOptions::default()
                    .name("Project controls")
                    .exact(true),
            ),
        );
        expect(panel.clone()).to_be_visible().await?;
        let expanded = page
            .locator(handles::TERM_HOST)
            .bounding_box()
            .await?
            .context("terminal bounds")?;
        ensure!(
            (viewport.y - expanded.y).abs() < 0.5
                && (viewport.height - expanded.height).abs() < 0.5
        );
        Recording::new(spec.session.engine, "terminal-drawer-expanded")?
            .finish(page, true)
            .await?;
        page.keyboard().press("Tab", None).await?;
        page.keyboard().press("Escape", None).await?;
        expect(panel).to_be_hidden().await?;

        page.emulate_media(playwright_rs::protocol::EmulateMediaOptions::builder()
            .reduced_motion(playwright_rs::protocol::ReducedMotion::Reduce).build()).await?;
        terminal::open_controls(page).await?;
        let animations: usize = drawer.evaluate("drawer => drawer.getAnimations({ subtree: true }).length", None::<()>).await?;
        ensure!(animations == 0, "reduced motion must disable drawer animation");
        page.keyboard().press("Escape", None).await?;
        page.emulate_media(playwright_rs::protocol::EmulateMediaOptions::builder()
            .reduced_motion(playwright_rs::protocol::ReducedMotion::NoPreference).build()).await?;

        let grip = drawer.locator(".ui-tab-rail-drawer-trigger").bounding_box().await?.context("drawer grip")?;
        page.mouse().move_to(grip.x + grip.width / 2.0, grip.y + 3.0, None).await?;
        page.mouse().down(None).await?;
        page.mouse().move_to(grip.x + grip.width / 2.0, grip.y + 30.0, None).await?;
        page.mouse().up(None).await?;
        expect(drawer.locator(".ui-tab-rail-drawer-motion")).to_have_attribute("data-open", "true").await?;
        poll::until("drawer has finished opening before the next gesture", Duration::from_secs(3), || async {
            let panel = drawer.locator(".ui-tab-rail-drawer-panel").bounding_box().await?.context("drawer panel")?;
            Ok((panel.y - rail_bounds.y - rail_bounds.height).abs() < 2.0)
        }).await?;
        let panel_bounds = drawer.locator(".ui-tab-rail-drawer-panel").bounding_box().await?.context("drawer panel")?;
        page.mouse().move_to(panel_bounds.x + 5.0, panel_bounds.y + 40.0, None).await?;
        page.mouse().down(None).await?;
        page.mouse().move_to(panel_bounds.x + 5.0, panel_bounds.y + 10.0, None).await?;
        page.mouse().up(None).await?;
        expect(drawer.locator(".ui-tab-rail-drawer-motion")).to_have_attribute("data-open", "false").await?;
        let inactive_trigger_width = page
            .locator(handles::terminal_tab("three"))
            .locator(".ui-tab-rail-item-trigger")
            .bounding_box()
            .await?
            .context("inactive project tab trigger bounds")?
            .width;
        // Mobile WebKit has no mouse-wheel protocol command. Dispatch through the rail's
        // production wheel handler, which scrolls and selects the adjacent project.
        rail.locator(":scope > .ui-tab-rail-scrolling")
            .dispatch_event(
                "wheel",
                Some(serde_json::json!({
                    "bubbles": true,
                    "cancelable": true,
                    "deltaX": scrolling_bounds.width / 3.0,
                    "deltaY": 0.0,
                    "deltaMode": 0,
                })),
            )
            .await?;
        expect(
            page.locator(handles::terminal_tab("three"))
                .locator(".ui-tab-rail-item-trigger"),
        )
        .to_have_attribute("aria-pressed", "true")
        .await?;
        expect(
            page.locator(handles::terminal_tab("three"))
                .locator(".ui-tab-rail-dismiss"),
        )
        .to_be_visible()
        .await?;
        let active_trigger_width = page
            .locator(handles::terminal_tab("three"))
            .locator(".ui-tab-rail-item-trigger")
            .bounding_box()
            .await?
            .context("active project tab trigger bounds")?
            .width;
        ensure!(
            (active_trigger_width - inactive_trigger_width).abs() < 0.5,
            "showing the project-tab close action must not change the trigger width"
        );
        page.locator(handles::terminal_tab("two"))
            .locator(".ui-tab-rail-item-trigger")
            .click(None)
            .await?;
        expect(
            page.locator(handles::terminal_tab("two"))
                .locator(".ui-tab-rail-item-trigger"),
        )
        .to_have_attribute("aria-pressed", "true")
        .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}
