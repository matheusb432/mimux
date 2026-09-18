//! A user composes a layout from reusable setups and makes it the default.
use anyhow::Result;
use mimux_e2e::{app::ServerOptions, handles, spec::Spec};
use playwright_rs::{
    expect,
    protocol::{Page, SelectOption},
};

use crate::support::{get_button, open_layout_management, open_layout_workspace};

async fn select(page: &Page, id: &str, value: &str) -> Result<()> {
    page.get_by_test_id(id)
        .select_option(SelectOption::Value(value.into()), None)
        .await?;
    Ok(())
}

#[tokio::test]
async fn layouts_compose_independent_setups_and_edit_appearance() -> Result<()> {
    let spec = Spec::start("terminal_layout_journey", ServerOptions::default()).await?;
    let outcome = async {
        let page = &spec.session.page;
        open_layout_workspace(page, &spec.server).await?;
        open_layout_management(page, "terminal-keybars-row").await?;
        page.get_by_test_id("terminal-setup-create")
            .click(None)
            .await?;
        page.get_by_test_id("terminal-setup-title")
            .fill("Writing", None)
            .await?;
        page.get_by_test_id("terminal-setup-save")
            .click(None)
            .await?;
        expect(page.get_by_label("Title", true))
            .to_have_value("Writing")
            .await?;
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        open_layout_management(page, "terminal-layouts-row").await?;
        page.get_by_test_id("terminal-setup-create")
            .click(None)
            .await?;
        page.get_by_test_id("terminal-layout-title")
            .fill("writing", None)
            .await?;
        select(page, "terminal-layout-menu", "1").await?;
        select(page, "terminal-layout-keybar", "2").await?;
        page.get_by_test_id("terminal-layout-save")
            .click(None)
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("writing")
            .await?;
        get_button(page, "Appearance").click(None).await?;
        page.get_by_test_id("terminal-layout-icon-search")
            .fill("book", None)
            .await?;
        page.get_by_test_id("terminal-layout-icon-book-open")
            .click(None)
            .await?;
        get_button(page, "Teal").click(None).await?;
        crate::support::save_setup(page, "terminal-layout-save").await?;
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        get_button(page, "Edit writing layout").click(None).await?;
        get_button(page, "Use as default layout")
            .click(None)
            .await?;
        expect(get_button(page, "Use as default layout"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(get_button(page, "Use as default layout"))
            .to_be_disabled()
            .await?;
        page.reload(None).await?;
        expect(get_button(page, "Edit writing layout"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(get_button(page, "Change keybar"))
            .to_contain_text("Writing")
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
