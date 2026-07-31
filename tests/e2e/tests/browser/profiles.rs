//! Profile projects rendered as terminal tabs and held in profile order.

use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    fixtures, handles,
};
use playwright_rs::{expect, protocol::Locator};
use serde::{Deserialize, Serialize};

use crate::support::{Spec, attribute_values, filter_has_text, get_button, get_button_within};

const PROJECT_BEFORE: &str = "before-project";
const PROJECT_MIDDLE: &str = "middle-project";
const PROJECT_AFTER: &str = "after-project";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TerminalTabLayout {
    tab_width: f64,
    following_offset: f64,
    close_width: f64,
    gap: f64,
    tabs_below_appbar: bool,
    tabs_above_host: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalTabLayoutNames<'a> {
    tab_name: &'a str,
    following_name: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TerminalTabPersistence {
    strip_retained: bool,
    tab_retained: bool,
    scroll_left: f64,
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
        let multiplexer = fixtures::zellij(&[PROJECT_MIDDLE, PROJECT_AFTER])?;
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
    assert_css_pixels(open_layout.gap, 5.0, "terminal tab gap");
    assert!(open_layout.tabs_below_appbar, "{open_layout:?}");
    assert!(open_layout.tabs_above_host, "{open_layout:?}");
    let scroll_left = mark_terminal_tab_identity(page, PROJECT_MIDDLE).await?;

    // Closing a pinned tab keeps the row, dimensions, order, and horizontal viewport intact.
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
    assert_terminal_tab_persistence(page, PROJECT_MIDDLE, scroll_left).await?;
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
    assert_terminal_tab_persistence(page, PROJECT_MIDDLE, scroll_left).await?;

    // Closing the active tab remounts only the PTY-backed session, not the tab strip.
    click_center(page, &close)
        .await
        .context("closing the active middle project")?;
    expect(page.locator(handles::APP_TITLE))
        .to_contain_text(PROJECT_AFTER)
        .await?;
    expect(close.clone()).to_be_hidden().await?;
    expect(close).to_be_disabled().await?;
    assert_terminal_tab_persistence(page, PROJECT_MIDDLE, scroll_left).await
}

async fn terminal_tab_layout(
    page: &playwright_rs::protocol::Page,
    tab_name: &str,
    following_name: &str,
) -> Result<TerminalTabLayout> {
    let names = TerminalTabLayoutNames {
        tab_name,
        following_name,
    };
    Ok(page
        .evaluate(
            r#"({ tabName, followingName }) => {
                const tabs = [...document.querySelectorAll('[data-terminal-tab]')];
                const tab = tabs.find(item => item.dataset.tabName === tabName);
                const following = tabs.find(item => item.dataset.tabName === followingName);
                const strip = document.querySelector('.termtabs');
                const appbar = document.querySelector('.shell-bar');
                const host = document.querySelector('.termhost');
                const close = tab?.querySelector('button[aria-label="Close terminal tab"]');
                if (!tab || !following || !strip || !appbar || !host || !close) return null;
                const tabBox = tab.getBoundingClientRect();
                const followingBox = following.getBoundingClientRect();
                const stripBox = strip.getBoundingClientRect();
                return {
                    tabWidth: tabBox.width,
                    followingOffset: following.offsetLeft,
                    closeWidth: close.getBoundingClientRect().width,
                    gap: followingBox.left - tabBox.right,
                    tabsBelowAppbar:
                        stripBox.top >= appbar.getBoundingClientRect().bottom - 0.5,
                    tabsAboveHost: stripBox.bottom <= host.getBoundingClientRect().top + 0.5,
                };
            }"#,
            Some(&names),
        )
        .await?)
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

async fn mark_terminal_tab_identity(
    page: &playwright_rs::protocol::Page,
    tab_name: &str,
) -> Result<f64> {
    let scroll_left = page
        .evaluate(
            r"(tabName) => {
                const strip = document.querySelector('.termtabs');
                const tab = [...document.querySelectorAll('[data-terminal-tab]')]
                    .find(item => item.dataset.tabName === tabName);
                if (!strip || !tab) return 0;
                strip.dataset.persistenceProbe = 'retained';
                tab.dataset.persistenceProbe = 'retained';
                strip.scrollLeft = Math.min(48, strip.scrollWidth - strip.clientWidth);
                return strip.scrollLeft;
            }",
            Some(&tab_name),
        )
        .await?;
    assert!(scroll_left > 0.0, "terminal tab fixture must overflow");
    Ok(scroll_left)
}

async fn assert_terminal_tab_persistence(
    page: &playwright_rs::protocol::Page,
    tab_name: &str,
    scroll_left: f64,
) -> Result<()> {
    let persistence: TerminalTabPersistence = page
        .evaluate(
            r"(tabName) => {
                const strip = document.querySelector('.termtabs');
                const tab = [...document.querySelectorAll('[data-terminal-tab]')]
                    .find(item => item.dataset.tabName === tabName);
                return {
                    stripRetained: strip?.dataset.persistenceProbe === 'retained',
                    tabRetained: tab?.dataset.persistenceProbe === 'retained',
                    scrollLeft: strip?.scrollLeft ?? 0,
                };
            }",
            Some(&tab_name),
        )
        .await?;
    assert!(persistence.strip_retained, "{persistence:?}");
    assert!(persistence.tab_retained, "{persistence:?}");
    assert_css_pixels(
        persistence.scroll_left,
        scroll_left,
        "terminal tab scroll position",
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
