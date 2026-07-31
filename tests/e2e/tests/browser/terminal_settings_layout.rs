//! Terminal settings cards keeping their full height inside the scroll body.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::expect;
use serde::Deserialize;

use crate::support::{Spec, filter_has_text, get_button};

/// A settings card whose content is taller than the box drawn for it. Every
/// field exists to name the offending card in the failure message.
#[allow(dead_code, reason = "read through Debug in the assertion message")]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClippedCard {
    index: usize,
    text: String,
    client_height: f64,
    scroll_height: f64,
}

#[tokio::test]
async fn terminal_settings_cards_keep_their_full_height() -> Result<()> {
    let Some(spec) = Spec::start("terminal_settings_layout").await? else {
        return Ok(());
    };

    let outcome =
        async {
            let server = app::start(ServerOptions::default()).await?;
            let page = &spec.session.page;

            page.goto(&server.origin(), None).await?;
            get_button(page, "Settings").click(None).await?;
            page.locator(handles::TERMINAL_SETTINGS_ROW)
                .click(None)
                .await?;
            expect(filter_has_text(
                &page.locator(handles::APP_TITLE),
                "Terminal",
            ))
            .to_be_visible()
            .await?;

            let clipped: Vec<ClippedCard> = page
                .evaluate(
                    r"() => Array.from(document.querySelectorAll('.settings-tgroup'))
                    .map((card, index) => ({
                        index,
                        text: card.textContent?.replace(/\s+/g, ' ').trim() ?? '',
                        clientHeight: card.clientHeight,
                        scrollHeight: card.scrollHeight,
                    }))
                    .filter((card) => card.scrollHeight > card.clientHeight + 1)",
                    None::<&()>,
                )
                .await?;
            assert!(
                clipped.is_empty(),
                "settings cards are clipped: {clipped:?}"
            );

            get_button(page, "Edit").click(None).await?;
            expect(get_button(page, "Done")).to_be_visible().await?;
            expect(page.locator(
                "button[aria-label^=\"Toggle \"]:not([aria-label=\"Toggle scroll roller\"])",
            ))
            .to_have_count(12)
            .await?;
            expect(get_button(page, "Move Tab up"))
                .to_be_visible()
                .await?;
            Ok(())
        }
        .await;

    spec.finish(outcome).await
}
