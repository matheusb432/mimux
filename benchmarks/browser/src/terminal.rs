//! Visible terminal output.

use anyhow::Result;
use playwright_rs::protocol::Page;

use crate::handles;

/// The active terminal's visible DOM rows, including soft wraps.
#[must_use]
pub fn rows(page: &Page) -> playwright_rs::Locator {
    page.locator(handles::TERM_HOST).locator(".xterm-rows")
}

/// Waits for text in the visible terminal output.
pub async fn expect_output_contains(page: &Page, expected: &str) -> Result<()> {
    // Native text filtering reads textContent, so a soft wrap does not insert innerText's newline.
    let output =
        rows(page).filter(playwright_rs::protocol::FilterOptions::default().has_text(expected));
    playwright_rs::expect(output).to_be_visible().await?;
    Ok(())
}

/// Opens system settings from the terminal without reloading its runtime.
pub async fn open_system_settings(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    page.get_by_role(
        playwright_rs::protocol::AriaRole::Button,
        Some(
            playwright_rs::protocol::GetByRoleOptions::default()
                .name("Settings")
                .exact(true),
        ),
    )
    .click(None)
    .await?;
    page.get_by_test_id(mimux_ui_contracts::test_ids::SYSTEM_SETTINGS_ROW.value())
        .click(None)
        .await?;
    Ok(())
}

/// Returns to the terminal after opening system settings through Home.
pub async fn close_system_settings(page: &Page) -> Result<()> {
    for _ in 0..3 {
        page.go_back(None).await?;
    }
    playwright_rs::expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    Ok(())
}

#[must_use]
pub fn low_bandwidth_toggle(page: &Page) -> playwright_rs::Locator {
    page.get_by_role(
        playwright_rs::protocol::AriaRole::Switch,
        Some(
            playwright_rs::protocol::GetByRoleOptions::default()
                .name("Low bandwidth")
                .exact(true),
        ),
    )
}
