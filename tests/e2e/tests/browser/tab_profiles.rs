//! Profile tabs closing on tap and holding profile order as pinned tabs.

use anyhow::Result;
use playwright_rs::expect;
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    handles,
};

use crate::support::{Spec, attribute_values, filter_has_text, get_button, get_button_within};

/// The tab strip's names, in document order.
async fn visible_tab_names(page: &playwright_rs::protocol::Page) -> Result<Vec<String>> {
    attribute_values(&page.locator(handles::TERMINAL_TAB_ITEM), "data-tab-name").await
}

#[tokio::test]
async fn profile_tabs_close_on_tap_and_stay_in_profile_order() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: ["before", "middle", "after"]
                    .iter()
                    .map(|&tab| tab.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        page.goto(&server.url("/?term=middle"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(3)
            .await?;
        assert_eq!(
            visible_tab_names(page).await?,
            ["before", "middle", "after"]
        );

        page.locator(handles::terminal_tab("after"))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        // Closing a pinned tab drops its session but leaves the profile order
        // intact, because the tab itself belongs to the profile.
        let middle = page.locator(handles::terminal_tab("middle"));
        let close = get_button_within(&middle, "Close terminal tab");
        expect(close.clone()).to_be_visible().await?;
        close.clone().click(None).await?;
        expect(close).to_have_count(0).await?;
        assert_eq!(
            visible_tab_names(page).await?,
            ["before", "middle", "after"]
        );

        // The picker mirrors the strip: the active profile's tabs, no separate
        // live-session section, and "+ new shell" opens a fresh shell directly.
        get_button(page, "Open another terminal")
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "tabs",
        ))
        .to_be_visible()
        .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::SESSION_BUTTON), "data-tab-name").await?,
            ["before", "middle", "after"]
        );
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "live",
        ))
        .to_have_count(0)
        .await?;

        get_button(page, "+ new shell").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
