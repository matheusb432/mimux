//! Profile projects rendered as terminal tabs and held in profile order.

use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    fixtures, handles,
};
use playwright_rs::{
    expect,
    protocol::{ElementHandle, Locator},
};

use crate::support::{Spec, attribute_values, filter_has_text, get_button, get_button_within};

const PROJECT_BEFORE: &str = "before-project";
const PROJECT_MIDDLE: &str = "middle-project";
const PROJECT_AFTER: &str = "after-project";

#[derive(Debug)]
struct TerminalTabLayout {
    tab_width: f64,
    following_offset: f64,
    close_width: f64,
    gap: f64,
    tabs_below_appbar: bool,
    tabs_above_host: bool,
}

/// The terminal tab strip's names, in document order.
async fn visible_tab_names(page: &playwright_rs::protocol::Page) -> Result<Vec<String>> {
    attribute_values(&page.locator(handles::TERMINAL_TAB_ITEM), "data-tab-name").await
}

#[tokio::test]
async fn profile_projects_close_on_tap_and_stay_in_profile_order() -> Result<()> {
    let Some(spec) = Spec::start("profiles").await? else {
        return Ok(());
    };

    let outcome = async {
        let multiplexer = fixtures::tmux(&[PROJECT_MIDDLE, PROJECT_AFTER])?;
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: [PROJECT_BEFORE, PROJECT_MIDDLE, PROJECT_AFTER]
                    .iter()
                    .map(|&project_session_name| project_session_name.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            multiplexer: Some(multiplexer),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.url(&format!("/?term={PROJECT_MIDDLE}")), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(3)
            .await?;
        assert_eq!(
            visible_tab_names(page).await?,
            [PROJECT_BEFORE, PROJECT_MIDDLE, PROJECT_AFTER]
        );

        assert_terminal_tab_interactions(page).await?;

        // The picker mirrors the strip and keeps ad-hoc sessions after profile projects.
        get_button(page, "Open another terminal")
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::SESSION_BUTTON), "data-tab-name").await?,
            [PROJECT_BEFORE, PROJECT_MIDDLE, PROJECT_AFTER]
        );
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "live",
        ))
        .to_have_count(0)
        .await?;

        get_button(page, "New shell").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn assert_terminal_tab_interactions(page: &playwright_rs::protocol::Page) -> Result<()> {
    page.locator(handles::terminal_tab(PROJECT_AFTER))
        .click(None)
        .await?;
    expect(page.locator(handles::APP_TITLE))
        .to_contain_text(PROJECT_AFTER)
        .await?;

    let middle = page.locator(handles::terminal_tab(PROJECT_MIDDLE));
    let close = middle.locator("button[aria-label=\"Close terminal tab\"]");
    expect(close.clone())
        .to_be_visible()
        .await
        .context("middle project starts open")?;
    let open_layout = terminal_tab_layout(page, PROJECT_MIDDLE, PROJECT_AFTER).await?;
    assert_css_pixels(open_layout.close_width, 24.0, "close hitbox width");
    assert_css_pixels(open_layout.gap, 6.0, "terminal tab gap");
    assert!(open_layout.tabs_below_appbar, "{open_layout:?}");
    assert!(open_layout.tabs_above_host, "{open_layout:?}");
    let strip_handle = page
        .query_selector(handles::TERMINAL_TABS.selector())
        .await?
        .context("terminal tab strip must exist")?;
    let middle_handle = page
        .query_selector(&handles::terminal_tab(PROJECT_MIDDLE))
        .await?
        .context("middle terminal tab must exist")?;
    // Closing a pinned tab keeps the row, dimensions, and order intact.
    click_center(page, &close)
        .await
        .context("closing the inactive middle project")?;
    expect(close.clone())
        .to_be_hidden()
        .await
        .context("inactive middle project closes")?;
    expect(close.clone())
        .to_be_disabled()
        .await
        .context("closed middle project reserves a disabled close control")?;
    let closed_layout = terminal_tab_layout(page, PROJECT_MIDDLE, PROJECT_AFTER).await?;
    assert_tab_layout_stable(&open_layout, &closed_layout);
    assert_terminal_tab_persistence(&strip_handle, &middle_handle).await?;
    assert_eq!(
        visible_tab_names(page).await?,
        [PROJECT_BEFORE, PROJECT_MIDDLE, PROJECT_AFTER]
    );

    // The project icon shares the tab trigger with its label.
    get_button_within(&middle, &format!("Open terminal tab {PROJECT_MIDDLE}"))
        .locator("svg")
        .first()
        .click(None)
        .await?;
    expect(page.locator(handles::APP_TITLE))
        .to_contain_text(PROJECT_MIDDLE)
        .await?;
    expect(close.clone())
        .to_be_visible()
        .await
        .context("middle project reopens from its icon")?;
    let reopened_layout = terminal_tab_layout(page, PROJECT_MIDDLE, PROJECT_AFTER).await?;
    assert_tab_layout_stable(&open_layout, &reopened_layout);
    assert_terminal_tab_persistence(&strip_handle, &middle_handle).await?;

    // Closing the active tab remounts only the PTY-backed session, not the tab strip.
    click_center(page, &close)
        .await
        .context("closing the active middle project")?;
    expect(page.locator(handles::APP_TITLE))
        .to_contain_text(PROJECT_AFTER)
        .await?;
    expect(close.clone()).to_be_hidden().await?;
    expect(close).to_be_disabled().await?;
    assert_terminal_tab_persistence(&strip_handle, &middle_handle).await
}

async fn terminal_tab_layout(
    page: &playwright_rs::protocol::Page,
    tab_name: &str,
    following_name: &str,
) -> Result<TerminalTabLayout> {
    let tab = page.locator(handles::terminal_tab(tab_name));
    let following = page.locator(handles::terminal_tab(following_name));
    let strip = page.locator(handles::TERMINAL_TABS);
    let appbar = page.locator(handles::APPBAR);
    let host = page.locator(handles::TERM_HOST);
    let close = tab.locator("button[aria-label=\"Close terminal tab\"]");
    let tab_box = tab
        .bounding_box()
        .await?
        .context("terminal tab must have a layout box")?;
    let following_box = following
        .bounding_box()
        .await?
        .context("following terminal tab must have a layout box")?;
    let strip_box = strip
        .bounding_box()
        .await?
        .context("terminal tab strip must have a layout box")?;
    let appbar_box = appbar
        .bounding_box()
        .await?
        .context("application bar must have a layout box")?;
    let host_box = host
        .bounding_box()
        .await?
        .context("terminal host must have a layout box")?;
    let close_box = close
        .bounding_box()
        .await?
        .context("terminal close control must have a layout box")?;
    Ok(TerminalTabLayout {
        tab_width: tab_box.width,
        following_offset: following_box.x - strip_box.x,
        close_width: close_box.width,
        gap: following_box.x - (tab_box.x + tab_box.width),
        tabs_below_appbar: strip_box.y >= appbar_box.y + appbar_box.height - 0.5,
        tabs_above_host: strip_box.y + strip_box.height <= host_box.y + 0.5,
    })
}

fn assert_tab_layout_stable(before: &TerminalTabLayout, after: &TerminalTabLayout) {
    assert_css_pixels(after.tab_width, before.tab_width, "terminal tab width");
    assert_css_pixels(
        after.following_offset,
        before.following_offset,
        "following terminal tab position",
    );
}

fn assert_css_pixels(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= 0.01,
        "{label}: expected {expected}px, got {actual}px"
    );
}

async fn assert_terminal_tab_persistence(strip: &ElementHandle, tab: &ElementHandle) -> Result<()> {
    anyhow::ensure!(
        strip.bounding_box().await?.is_some(),
        "terminal tab strip was detached"
    );
    anyhow::ensure!(
        tab.bounding_box().await?.is_some(),
        "middle terminal tab was detached"
    );
    Ok(())
}

async fn click_center(page: &playwright_rs::protocol::Page, target: &Locator) -> Result<()> {
    let box_ = target
        .bounding_box()
        .await
        .context("measuring the terminal tab control")?
        .context("terminal tab control must have a layout box")?;
    page.mouse()
        .click(box_.x + box_.width / 2.0, box_.y + box_.height / 2.0, None)
        .await?;
    Ok(())
}
