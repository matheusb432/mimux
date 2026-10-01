use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{ServerOptions, TrackedProjectSeed},
    handles, poll,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{
        AddStyleTagOptions, AriaRole, BoundingBox, DragToOptions, GetByRoleOptions, Locator, Page,
        Position, Viewport,
    },
};

fn control_surface(page: &Page, test_id: mimux_ui_contracts::TestId) -> Locator {
    page.locator(format!(
        ".terminal-floating-control-surface:has({})",
        test_id.selector()
    ))
}

async fn expect_opacity(surface: &Locator, expected: f64, label: &str) -> Result<()> {
    poll::until(label, Duration::from_secs(5), || async {
        let opacity: String = surface
            .evaluate("element => getComputedStyle(element).opacity", None::<()>)
            .await?;
        let opacity = opacity.parse::<f64>().context("computed opacity")?;
        Ok((opacity - expected).abs() < 0.02)
    })
    .await
}

fn button(page: &Page, name: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

async fn open_command_opacity_editor(page: &Page, settings_url: &str) -> Result<()> {
    page.goto(settings_url, None).await?;
    page.get_by_role(
        AriaRole::Tab,
        Some(GetByRoleOptions::default().name("Controls").exact(true)),
    )
    .click(None)
    .await?;
    button(page, "Arrange controls").click(None).await?;
    button(page, "Move Command menu").click(None).await?;
    page.locator(".controls-inspector")
        .get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Settings").exact(true)),
        )
        .click(None)
        .await?;
    button(page, "Edit control opacity").click(None).await?;
    Ok(())
}

async fn set_command_opacity_to_interactive(page: &Page, settings_url: &str) -> Result<()> {
    open_command_opacity_editor(page, settings_url).await?;
    page.get_by_text("Translucent, opaque on touch", true)
        .click(None)
        .await?;
    button(page, "Save control opacity").click(None).await?;
    expect(
        page.get_by_role(
            AriaRole::Dialog,
            Some(
                GetByRoleOptions::default()
                    .name("Command menu opacity")
                    .exact(true),
            ),
        ),
    )
    .to_be_hidden()
    .await?;
    Ok(())
}

async fn reset_command_opacity(page: &Page, settings_url: &str) -> Result<()> {
    open_command_opacity_editor(page, settings_url).await?;
    button(page, "Restore default opacity").click(None).await?;
    button(page, "Save control opacity").click(None).await?;
    Ok(())
}

async fn phone_insets(page: &Page) -> Result<()> {
    // Exercise our safe-area tokens; desktop WebKit does not have a phone's status bar.
    page.add_style_tag(
        AddStyleTagOptions::builder()
            .content(":root { --spacing-safe-area-top: 48px; --spacing-safe-area-bottom: 34px; }")
            .build(),
    )
    .await?;
    Ok(())
}

async fn ensure_editor_header_layout(header: &Locator, keyboard_mode: &Locator) -> Result<()> {
    let header_bounds = header.bounding_box().await?.context("editor header")?;
    let mode_bounds = keyboard_mode
        .bounding_box()
        .await?
        .context("keyboard mode")?;
    ensure!(
        header_bounds.y >= 48.0,
        "editor header must clear the status bar: {header_bounds:?}"
    );
    ensure!(
        mode_bounds.y + 1.0 >= header_bounds.y + header_bounds.height,
        "keyboard modes must remain below the editor header: {header_bounds:?}, {mode_bounds:?}"
    );
    Ok(())
}

async fn open_actual_size_canvas(page: &Page, terminal: &BoundingBox) -> Result<Locator> {
    button(page, "Arrange controls").click(None).await?;
    expect(button(page, "Fit"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    button(page, "100%").click(None).await?;
    let canvas = page
        .get_by_role(
            AriaRole::Region,
            Some(
                GetByRoleOptions::default()
                    .name("Terminal controls canvas")
                    .exact(true),
            ),
        )
        .locator(".controls-canvas");
    poll::until(
        "editor uses terminal dimensions",
        Duration::from_secs(5),
        || async {
            let bounds = canvas.bounding_box().await?.context("editor canvas")?;
            Ok((bounds.width - terminal.width).abs() < 1.0
                && (bounds.height - terminal.height).abs() < 1.0)
        },
    )
    .await?;
    Ok(canvas)
}

#[tokio::test]
async fn controls_editor_matches_the_terminal_and_respects_phone_insets() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
        workspace.path(),
        "CTL",
        "controls",
        "controls",
    )])?;
    let spec = Spec::start("controls_viewport", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.set_viewport_size(Viewport {
            width: 414,
            height: 896,
        })
        .await?;
        page.goto(&spec.server.url("/terminal?term=controls"), None)
            .await?;
        phone_insets(page).await?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;
        let terminal = page
            .locator(".terminal-session-viewport")
            .bounding_box()
            .await?
            .context("terminal viewport")?;
        page.goto(&spec.server.url("/settings/terminal/layout"), None)
            .await?;
        phone_insets(page).await?;
        page.get_by_role(
            AriaRole::Tab,
            Some(GetByRoleOptions::default().name("Controls").exact(true)),
        )
        .click(None)
        .await?;
        let button = |name: &str| {
            page.get_by_role(
                AriaRole::Button,
                Some(GetByRoleOptions::default().name(name).exact(true)),
            )
        };
        let canvas = open_actual_size_canvas(page, &terminal).await?;
        let header = page
            .get_by_role(
                AriaRole::Dialog,
                Some(
                    GetByRoleOptions::default()
                        .name("Default controls")
                        .exact(true),
                ),
            )
            .locator(".ui-app-bar");
        ensure_editor_header_layout(&header, &button("Keyboard hidden")).await?;
        button("Fit").click(None).await?;
        poll::until(
            "fit preserves terminal proportions",
            Duration::from_secs(5),
            || async {
                let bounds = canvas.bounding_box().await?.context("fitted canvas")?;
                Ok(bounds.height < terminal.height
                    && (bounds.width / bounds.height - terminal.width / terminal.height).abs()
                        < 0.01)
            },
        )
        .await?;
        drag_in_fitted_canvas(&button("Move Keyboard joystick"), &canvas).await?;
        button("Keyboard shown").click(None).await?;
        page.locator(".controls-keyboard-settings > summary")
            .click(None)
            .await?;
        let maximum = page
            .get_by_label("Keyboard height", true)
            .get_attribute("max")
            .await?
            .context("keyboard height limit")?
            .parse::<f64>()?;
        ensure!(
            (maximum - (terminal.height - 1.0)).abs() < 1.0,
            "keyboard adjustment must use the device viewport: {maximum}"
        );
        ensure_editor_header_layout(&header, &button("Keyboard hidden")).await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn control_opacity_is_global_editable_and_interaction_aware() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
        workspace.path(),
        "OPA",
        "opacity",
        "opacity",
    )])?;
    let spec = Spec::start("control_opacity", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.set_viewport_size(Viewport {
            width: 414,
            height: 896,
        })
        .await?;
        page.goto(&spec.server.url("/terminal?term=opacity"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;

        let command = page.locator(handles::TERMINAL_COMMAND_PALETTE);
        let command_surface = control_surface(page, handles::TERMINAL_COMMAND_PALETTE);
        expect(command.clone()).to_be_enabled().await?;
        expect(command_surface.clone())
            .to_have_attribute("data-opacity", "opaque")
            .await?;
        expect_opacity(&command_surface, 1.0, "the opaque command menu").await?;

        let joystick = page.locator(handles::TERMINAL_KEYBOARD_JOYSTICK);
        let joystick_surface = control_surface(page, handles::TERMINAL_KEYBOARD_JOYSTICK);
        expect(joystick.clone()).to_be_enabled().await?;
        expect(joystick_surface.clone())
            .to_have_attribute("data-opacity", "translucent")
            .await?;
        joystick.hover(None).await?;
        expect_opacity(
            &joystick_surface,
            0.45,
            "the always-translucent joystick while hovered",
        )
        .await?;

        let settings_url = spec.server.url("/settings/terminal/layout");
        set_command_opacity_to_interactive(page, &settings_url).await?;

        // The appearance save is global and independent of the arrangement Save action.
        page.goto(&spec.server.url("/terminal?term=opacity"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;
        let command = page.locator(handles::TERMINAL_COMMAND_PALETTE);
        let command_surface = control_surface(page, handles::TERMINAL_COMMAND_PALETTE);
        expect(command_surface.clone())
            .to_have_attribute("data-opacity", "translucent")
            .await?;
        page.mouse().move_to(0.0, 0.0, None).await?;
        expect_opacity(&command_surface, 0.45, "the idle command menu").await?;
        command.hover(None).await?;
        expect_opacity(&command_surface, 1.0, "the hovered command menu").await?;
        page.mouse().move_to(0.0, 0.0, None).await?;
        page.locator(handles::XTERM_HELPER_TEXTAREA).focus().await?;
        expect_opacity(&command_surface, 0.45, "the command menu after hover").await?;
        command.focus().await?;
        expect_opacity(&command_surface, 1.0, "the focused command menu").await?;
        command.click(None).await?;
        expect(command_surface.clone())
            .to_have_attribute("data-opacity", "opaque")
            .await?;
        page.keyboard().press("Escape", None).await?;
        page.mouse().move_to(0.0, 0.0, None).await?;
        page.locator(handles::XTERM_HELPER_TEXTAREA).focus().await?;
        expect(command_surface.clone())
            .to_have_attribute("data-opacity", "translucent")
            .await?;

        reset_command_opacity(page, &settings_url).await?;
        page.goto(&spec.server.url("/terminal?term=opacity"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;
        expect(control_surface(page, handles::TERMINAL_COMMAND_PALETTE))
            .to_have_attribute("data-opacity", "opaque")
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

async fn drag_in_fitted_canvas(joystick: &Locator, canvas: &Locator) -> Result<()> {
    let before = joystick
        .bounding_box()
        .await?
        .context("joystick before drag")?;
    let fitted = canvas.bounding_box().await?.context("canvas before drag")?;
    joystick
        .drag_to(
            canvas,
            DragToOptions::builder()
                .target_position(Position {
                    x: before.x + before.width / 2.0 - fitted.x + 32.0,
                    y: before.y + before.height / 2.0 - fitted.y,
                })
                .build(),
        )
        .await?;
    let after = joystick
        .bounding_box()
        .await?
        .context("joystick after drag")?;
    ensure!(
        (after.x - before.x - 32.0).abs() < 3.0 && (after.y - before.y).abs() < 3.0,
        "fitted controls must follow the pointer without the canvas jumping: {before:?}, {after:?}"
    );
    Ok(())
}
