//! Clawd's right-click menu: its rows, keyboard, closing, and the settings it opens.

use std::{thread, time::Duration};

use x11rb::{
    connection::Connection,
    protocol::xproto::{ConnectionExt as _, CreateWindowAux, InputFocus, WindowClass},
};

use super::{
    Desktop, MENU_ROW_HEIGHT_PX, MENU_RULE_PX, MENU_TOP_PX, RESET_PET_POSITION, ROW_PET,
    ROW_SETTINGS, ROW_USAGE_LINE, gui_launches::assert_announced, wait_for,
};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn pet_menu_controls_animation_position_visibility_and_exit() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    wait_for("first frame", || {
        Ok(desktop
            .pixels(pet)?
            .iter()
            .any(|&byte| byte != 0)
            .then_some(()))
    })?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;

    desktop.open_menu(pet)?;
    assert!(
        desktop.is_visible(pet)?,
        "right click must keep the pet visible"
    );
    desktop.menu_key("Escape")?;
    desktop.open_menu(pet)?;
    desktop.input(&["mousemove", "0", "0", "click", "1"])?;
    wait_for("outside click dismisses menu", || {
        Ok(desktop.window(b"Clawd actions")?.is_none().then_some(()))
    })?;

    let before = desktop.pixels(pet)?;
    wait_for("pet animates", || {
        Ok((desktop.pixels(pet)? != before).then_some(()))
    })?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -80)?;
    wait_for("drag moves pet", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == original.x - 100 && geometry.y == original.y - 80).then_some(()))
    })?;
    desktop.release_held_drag()?;
    desktop.settled_pet(pet)?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    let menu = desktop.open_menu(pet)?;
    let geometry = desktop.conn.get_geometry(menu)?.reply()?;
    let usage_row = u16::try_from(ROW_USAGE_LINE)?;
    desktop.input(&[
        "mousemove",
        &(geometry.x + 30).to_string(),
        &(i32::from(geometry.y)
            + i32::from(MENU_TOP_PX + usage_row * MENU_ROW_HEIGHT_PX + MENU_RULE_PX)
            + i32::from(MENU_ROW_HEIGHT_PX / 2))
        .to_string(),
        "click",
        "1",
    ])?;
    wait_for("a clicked switch acts and closes the menu", || {
        Ok(
            (desktop.window(b"Clawd actions")?.is_none() && !desktop.is_visible(widget)?)
                .then_some(()),
        )
    })?;
    desktop.choose_floor(500)?;
    desktop.request(RESET_PET_POSITION)?;
    wait_for("reset returns Clawd to where he started", || {
        let reset = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((reset.x, reset.y) == (original.x, original.y)).then_some(()))
    })?;

    desktop.open_menu(pet)?;
    desktop.focus_menu_row(ROW_PET)?;
    desktop.menu_key("Return")?;
    wait_for("hide unmaps pet", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show restores same pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    assert!(desktop.pet.0.try_wait()?.is_none());

    desktop.open_menu(pet)?;
    desktop.input(&["key", "End"])?;
    desktop.menu_key("Return")?;
    let exit = wait_for("quit exits pet", || Ok(desktop.pet.0.try_wait()?))?;
    assert!(exit.success());
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn outside_clicks_and_focus_loss_close_the_menu_without_acting_on_clawd() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let typing = desktop.conn.generate_id()?;
    desktop
        .conn
        .create_window(
            0,
            typing,
            desktop.root,
            0,
            0,
            64,
            64,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(1),
        )?
        .check()?;
    desktop.conn.map_window(typing)?.check()?;
    desktop
        .conn
        .set_input_focus(InputFocus::PARENT, typing, x11rb::CURRENT_TIME)?
        .check()?;
    let menu = desktop.open_menu(pet)?;
    assert_eq!(
        desktop.conn.get_input_focus()?.reply()?.focus,
        menu,
        "the open menu holds the focus"
    );
    desktop.point_at_pet_beside(pet, menu)?;
    desktop.input(&["click", "3"])?;
    wait_for("a right click outside unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    assert_eq!(
        desktop.conn.get_input_focus()?.reply()?.focus,
        typing,
        "closing the menu returns the focus to the window that held it"
    );
    thread::sleep(Duration::from_millis(300));
    assert!(
        desktop.window(b"Clawd actions")?.is_none(),
        "the right click that closed the menu must not reach Clawd and reopen it"
    );

    let menu = desktop.open_menu(pet)?;
    desktop.point_at_pet_beside(pet, menu)?;
    let before = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&[
        "mousedown",
        "1",
        "mousemove_relative",
        "--",
        "-90",
        "-60",
        "mouseup",
        "1",
    ])?;
    wait_for("a left drag outside unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(300));
    desktop.assert_bounds(pet, &before)?;

    // Under XWayland, clicking a Wayland window moves the X focus away instead of reaching the
    // grab.
    let menu = desktop.open_menu(pet)?;
    desktop
        .conn
        .set_input_focus(InputFocus::PARENT, typing, x11rb::CURRENT_TIME)?
        .check()?;
    wait_for("losing the focus unmaps the menu", || {
        Ok((!desktop.is_visible(menu)?).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn settings_commands_and_menus_open_the_gui_settings() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.watch_startup_messages()?;
    desktop.menu_row(pet, ROW_SETTINGS)?;
    let launch = desktop.gui_launch(1)?;
    assert_eq!(
        launch.arguments,
        format!("--port {} settings", desktop.mimux.port())
    );
    assert_announced(&launch, &desktop.startup_messages()?);
    assert!(desktop.command().arg("settings").status()?.success());
    assert_eq!(desktop.gui_launch(2)?.arguments, "settings");
    assert!(desktop.command().arg("sessions").status()?.success());
    assert_eq!(desktop.gui_launch(3)?.arguments, "");
    assert!(desktop.window(b"Clawd settings")?.is_none());
    assert!(desktop.window(b"Sessions")?.is_none());
    Ok(())
}
