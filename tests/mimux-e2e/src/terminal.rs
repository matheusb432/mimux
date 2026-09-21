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

/// Opens the terminal workspace's project controls.
pub async fn open_controls(page: &Page) -> Result<()> {
    let trigger = page.get_by_role(
        playwright_rs::protocol::AriaRole::Button,
        Some(
            playwright_rs::protocol::GetByRoleOptions::default()
                .name("Project controls")
                .exact(true),
        ),
    );
    if trigger.get_attribute("aria-expanded").await?.as_deref() != Some("true") {
        trigger.click(None).await?;
    }
    Ok(())
}
