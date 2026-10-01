//! A saved control arrangement sends text and Enter to a live terminal.
use anyhow::Result;
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles,
    spec::Spec,
    terminal,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page},
};

use crate::support::{get_button, get_button_within, get_dialog, get_tab, open_layout_workspace};

async fn create_arrangement(page: &Page) -> Result<()> {
    get_tab(page, "Controls").click(None).await?;
    get_button(page, "Change controls").click(None).await?;
    get_button(page, "Manage arrangements").click(None).await?;
    get_dialog(page, "Manage arrangements")
        .get_by_label("Arrangement name", true)
        .fill("Phone", None)
        .await?;
    get_button(page, "New arrangement").click(None).await?;
    expect(get_dialog(page, "Manage arrangements").get_by_label("Arrangement name", true))
        .to_have_value("")
        .await?;
    get_button_within(&get_dialog(page, "Manage arrangements"), "Close")
        .click(None)
        .await?;
    get_button(page, "Phone").click(None).await?;
    expect(get_button(page, "Change controls"))
        .to_contain_text("Phone")
        .await?;
    get_button(page, "Arrange controls").click(None).await?;
    get_button(page, "Add control").click(None).await?;
    crate::support::create_text_action(page, "Say hello", "hello from controls").await?;
    get_button(page, "Move Say hello")
        .press("ArrowUp", None)
        .await?;
    get_button(page, "Restore positions").click(None).await?;
    // The two variants keep independent membership while sharing the save boundary.
    get_button(page, "Keyboard shown").click(None).await?;
    get_button(page, "Move Keyboard joystick")
        .click(None)
        .await?;
    get_button(page, "Settings").click(None).await?;
    get_button(page, "Remove Keyboard joystick")
        .click(None)
        .await?;
    get_button(page, "Add control").click(None).await?;
    get_button(page, "Keyboard D-pad").click(None).await?;
    get_button(page, "Keyboard hidden").click(None).await?;
    get_button(page, "Add control").click(None).await?;
    get_button(page, "Arrow keys").click(None).await?;
    expect(get_button(page, "Move Say hello"))
        .to_be_visible()
        .await?;
    let editor = get_dialog(page, "Phone controls");
    get_button_within(&editor, "Back").click(None).await?;
    let warning = page.get_by_role(
        AriaRole::Alertdialog,
        Some(
            GetByRoleOptions::default()
                .name("Discard unsaved changes?")
                .exact(true),
        ),
    );
    expect(warning.clone()).to_be_visible().await?;
    get_button_within(&warning, "Keep editing")
        .click(None)
        .await?;
    expect(editor.clone()).to_be_visible().await?;
    let save = get_button_within(&editor, "Save both keyboard variants");
    save.click(None).await?;
    expect(save).to_be_disabled().await?;
    get_button_within(&editor, "Back").click(None).await?;
    Ok(())
}

#[tokio::test]
async fn user_saves_and_uses_a_custom_floating_terminal_control() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(
            workspace.path(),
            "CTL",
            "controls",
            "controls_work",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("terminal_controls_journey", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        open_layout_workspace(page, &spec.server).await?;
        create_arrangement(page).await?;
        page.reload(None).await?;
        get_tab(page, "Controls").click(None).await?;
        expect(get_button(page, "Change controls"))
            .to_contain_text("Phone")
            .await?;
        page.goto(&spec.server.url("/terminal?term=controls_work"), None)
            .await?;
        expect(get_button(page, "Say hello"))
            .to_be_enabled()
            .await?;
        get_button(page, "Say hello").tap(None).await?;
        // The PTY echoes typing; the fixture's cat echoes a second copy only after Enter.
        expect(terminal::rows(page).get_by_text("hello from controls", true))
            .to_have_count(2)
            .await?;
        expect(page.locator(handles::TERMINAL_KEYBOARD_JOYSTICK))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_ARROW_KEYS))
            .to_be_visible()
            .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}
