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
