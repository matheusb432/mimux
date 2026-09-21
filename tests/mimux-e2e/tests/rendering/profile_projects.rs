use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{handles, pointer::PointerPath, profile_projects, spec::Spec};
use playwright_rs::{
    expect,
    protocol::{EmulateMediaOptions, Locator, Page, ReducedMotion},
};

async fn begin_drag(page: &Page, row: &Locator) -> Result<(f64, f64)> {
    let grip = row.locator(".profile-project-drag-handle");
    grip.scroll_into_view_if_needed().await?;
    grip.focus().await?;
    let bounds = grip.bounding_box().await?.context("missing grip")?;
    let (x, y) = (
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    );
    page.mouse().move_to(x, y, None).await?;
    page.mouse().down(None).await?;
    ensure!(
        row.locator(".profile-project-row")
            .get_attribute("data-dragging")
            .await?
            .as_deref()
            == Some("true"),
        "grip must activate without waiting"
    );
    Ok((x, y))
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one browser contract follows preview, cancellation, and drop of the same rows"
)]
async fn grip_drag_previews_insertion_and_cancellation_restores_order() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let spec = Spec::start(
        "profile_project_rendering",
        profile_projects::server_options(workspace.path(), 6, 5)?,
    )
    .await?;
    let outcome = async {
        let page = &spec.session.page;
        profile_projects::open(page, &spec.server, 6).await?;
        let first = page.get_by_test_id(&handles::profile_project_option("PAA"));
        let second = page.get_by_test_id(&handles::profile_project_option("PAB"));
        let before = second.bounding_box().await?.context("missing second row")?;
        let (x, y) = begin_drag(page, &first).await?;
        page.mouse()
            .move_to(x, y + before.height * 2.0, None)
            .await?;
        expect(first.locator(".profile-project-position"))
            .to_have_text("3")
            .await?;
        expect(second.locator(".profile-project-position"))
            .to_have_text("1")
            .await?;
        profile_projects::settle(page).await?;
        let preview = second
            .bounding_box()
            .await?
            .context("missing preview row")?;
        // The wrapper stays fixed; the visible row must actually move into the gap.
        let visible = second
            .locator(".profile-project-row")
            .bounding_box()
            .await?
            .context("missing visible row")?;
        ensure!(
            visible.y < preview.y - before.height / 2.0,
            "neighbor did not make room during drag"
        );
        page.keyboard().press("Escape", None).await?;
        page.mouse().up(None).await?;
        expect(first.locator(".profile-project-position"))
            .to_have_text("1")
            .await?;
        expect(second.locator(".profile-project-position"))
            .to_have_text("2")
            .await?;

        let (x, y) = begin_drag(page, &first).await?;
        page.mouse()
            .move_to(x, y + before.height * 2.0, None)
            .await?;
        profile_projects::settle(page).await?;
        let neighbor = second.locator(".profile-project-row");
        let preview_y = neighbor
            .bounding_box()
            .await?
            .context("missing preview neighbor")?
            .y;
        page.mouse().up(None).await?;
        assert_drop_preserves_preview(&neighbor, preview_y).await?;
        expect(first.locator(".profile-project-position"))
            .to_have_text("3")
            .await?;
        profile_projects::settle(page).await?;
        ensure!(
            second
                .bounding_box()
                .await?
                .context("missing reordered row")?
                .y
                < first
                    .bounding_box()
                    .await?
                    .context("missing dropped row")?
                    .y,
            "drop did not preserve preview order"
        );

        // Row content retains vertical scrolling instead of activating reordering.
        let bounds = first.bounding_box().await?.context("missing row")?;
        page.mouse()
            .move_to(
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height / 2.0,
                None,
            )
            .await?;
        page.mouse().down(None).await?;
        page.mouse()
            .move_to(
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height * 1.5,
                None,
            )
            .await?;
        ensure!(
            first
                .locator(".profile-project-row")
                .get_attribute("data-dragging")
                .await?
                .is_none(),
            "row body activated drag"
        );
        page.mouse().up(None).await?;
        assert_swipe_completion(page, &first).await?;
        expect(first.locator(".profile-project-row"))
            .to_have_attribute("data-membership", "available")
            .await?;
        PointerPath::project(&first, false, false)
            .await?
            .run()
            .await?;
        expect(first.locator(".profile-project-row"))
            .to_have_attribute("data-membership", "selected")
            .await?;
        page.emulate_media(Some(
            EmulateMediaOptions::builder()
                .reduced_motion(ReducedMotion::Reduce)
                .build(),
        ))
        .await?;
        PointerPath::project(&first, false, false)
            .await?
            .run()
            .await?;
        expect(first.locator(".profile-project-row"))
            .to_have_attribute("data-membership", "available")
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn assert_drop_preserves_preview(neighbor: &Locator, preview_y: f64) -> Result<()> {
    // playwright-rs has no animation-frame binding to inspect motion between paints.
    let positions: Vec<f64> = neighbor
        .evaluate(
            r"async element => {
        const positions = [];
        for (let frame = 0; frame < 5; frame++) {
            await new Promise(requestAnimationFrame);
            positions.push(element.getBoundingClientRect().y);
        }
        return positions;
    }",
            None::<()>,
        )
        .await?;
    ensure!(
        positions.iter().all(|y| (y - preview_y).abs() < 1.0),
        "drop replayed an already previewed movement: {preview_y} -> {positions:?}"
    );
    Ok(())
}

async fn assert_swipe_completion(page: &Page, project: &Locator) -> Result<()> {
    let row = project.locator(".profile-project-row");
    row.scroll_into_view_if_needed().await?;
    let bounds = row.bounding_box().await?.context("missing swipe row")?;
    let x = bounds.x + bounds.width * 0.95;
    let y = bounds.y + bounds.height / 2.0;
    page.mouse().move_to(x, y, None).await?;
    page.mouse().down(None).await?;
    page.mouse()
        .move_to(x - bounds.width * 0.49, y, None)
        .await?;
    profile_projects::settle(page).await?;
    let surface = row.locator(".profile-project-row-surface");
    let icon = row.locator(".profile-project-action-icon");
    let surface_before = surface
        .bounding_box()
        .await?
        .context("missing swipe surface")?
        .x;
    let icon_before = icon.bounding_box().await?.context("missing swipe icon")?.x;
    // playwright-rs has no frame sampling binding. Keep the original DOM nodes to observe
    // motion until membership changes replace the row, including an immediate release.
    let frames = row.evaluate::<Vec<(f64, f64, bool)>, _>(
        r"async row => {
            const surface = row.querySelector('.profile-project-row-surface');
            const icon = row.querySelector('.profile-project-action-icon');
            const frames = [];
            for (let frame = 0; frame < 30; frame++) {
                frames.push([surface.getBoundingClientRect().x,
                    icon.getBoundingClientRect().x, row.isConnected]);
                if (!row.isConnected) break;
                await new Promise(requestAnimationFrame);
            }
            return frames;
        }",
        None::<()>,
    );
    let release = async {
        page.mouse()
            .move_to(x - bounds.width * 0.51, y, None)
            .await?;
        page.mouse().up(None).await
    };
    let (frames, released) = tokio::join!(frames, release);
    released?;
    let frames = frames?;
    let surface_end = bounds.x - bounds.width;
    let icon_end = bounds.x + 4.0;
    ensure!(
        frames.iter().any(|(x, _, connected)| *connected
            && *x < surface_before - 2.0
            && *x > surface_end + 2.0),
        "swipe surface skipped its completion animation: {frames:?}"
    );
    ensure!(
        frames
            .iter()
            .any(|(_, x, connected)| *connected && *x < icon_before - 2.0 && *x > icon_end + 2.0),
        "swipe icon teleported: {frames:?}"
    );
    ensure!(
        frames.iter().filter(|(_, _, connected)| *connected).count() > 2,
        "release replaced the row before animating: {frames:?}"
    );
    expect(row)
        .to_have_attribute("data-membership", "available")
        .await?;
    Ok(())
}
