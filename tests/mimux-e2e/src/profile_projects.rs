//! Shared fixtures for profile editor browser contracts and rendering measurements.

use std::path::Path;

use anyhow::{Result, ensure};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page},
};

use crate::{
    app::{ProfileFileFilterSeed, ServerOptions, ServerProcess, TrackedProjectSeed},
    handles,
};

/// Seeds a catalog and puts its first `selected` projects in `work`.
///
/// # Errors
/// Returns an error for invalid sizes or fixture creation failures.
pub fn server_options(root: &Path, projects: usize, selected: usize) -> Result<ServerOptions> {
    ensure!(
        (1..=676).contains(&projects),
        "fixture IDs support 1-676 projects"
    );
    ensure!(
        selected <= projects && selected <= 30,
        "invalid selected project count"
    );
    let seeds = (0..projects)
        .map(|index| {
            let name = format!("project-{index:02}");
            let path = root.join(&name);
            std::fs::create_dir(&path)?;
            Ok(TrackedProjectSeed::new(
                path,
                format!(
                    "P{}{}",
                    char::from(b'A' + u8::try_from(index / 26)?),
                    char::from(b'A' + u8::try_from(index % 26)?)
                ),
                &name,
                &name,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut options =
        ServerOptions::tracked_profile("work", seeds, ProfileFileFilterSeed::ProfileProjects)?;
    if let Some(profile) = &mut options.profile {
        profile.project_ids.truncate(selected);
    }
    Ok(options)
}

/// Opens the seeded profile's project editor after its catalog has rendered.
///
/// # Errors
/// Returns an error when navigation or rendering fails.
pub async fn open(page: &Page, server: &ServerProcess, projects: usize) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.url("/settings/profiles"), None).await?;
    page.get_by_test_id(&handles::profile_row("work"))
        .click(None)
        .await?;
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Projects").exact(true)),
    )
    .click(None)
    .await?;
    expect(page.locator(".profile-project-row"))
        .to_have_count(projects)
        .await?;
    settle(page).await
}

/// Waits for finite UI transitions and two paint opportunities, outside assertions.
///
/// # Errors
/// Returns an error when the page closes or the animation wait fails.
pub async fn settle(page: &Page) -> Result<()> {
    // playwright-rs has no animation-frame or Web Animations binding. A swipe completion
    // can start list-placement transitions, so wait until those subsequent paints settle too.
    page.evaluate::<(), ()>(
        r"async () => {
        for (let round = 0; round < 8; round++) {
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
            const animations = document.getAnimations().filter(animation =>
                (animation.playState === 'running' || animation.pending) &&
                animation.effect.getComputedTiming().iterations !== Infinity
            );
            if (animations.length === 0) return;
            await Promise.all(animations.map(animation => animation.finished.catch(() => {})));
        }
        throw new Error('profile editor animations did not settle');
    }",
        None,
    )
    .await?;
    Ok(())
}
