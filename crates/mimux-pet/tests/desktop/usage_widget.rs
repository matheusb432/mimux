//! The usage widget: its own position and size, saved placements, styles, account choices,
//! and attachment to Clawd's feet.

use std::{fs, time::SystemTime};

use anyhow::Context;
use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use mimux_models::claude_usage::ClaudeAccountName;
use mimux_wire::usage_display::AccountVisibility;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::{
    ATTACH_USAGE, Desktop, RESET_PET_POSITION, RESET_USAGE_POSITION, ROW_PET, ROW_USAGE_LINE,
    wait_for,
};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn usage_widget_keeps_its_own_position_across_moves_resets_and_restarts() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    let pet_original = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_original = desktop.settled_line(widget)?;
    let widget_default = (
        960 - i16::try_from(widget_original.width)?,
        768 - 96 - i16::try_from(widget_original.height)?,
    );
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-350, -270)?;
    wait_for("widget moves on its own", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(
            (geometry.x == widget_original.x - 350 && geometry.y == widget_original.y - 270)
                .then_some(()),
        )
    })?;
    let pet_after = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((pet_after.x, pet_after.y), (pet_original.x, pet_original.y));

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-80, -60)?;
    let pet_expected = (pet_original.x, pet_original.y);
    wait_for("pet moves independently", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_original.x - 80, pet_original.y - 60)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    desktop.settled_pet(pet)?;
    let expected = (widget_original.x - 350, widget_original.y - 270);
    let geometry = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((geometry.x, geometry.y), expected);

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    wait_for("usage can be hidden alone", || {
        Ok((!desktop.is_visible(widget)?).then_some(()))
    })?;
    assert!(desktop.is_visible(pet)?);
    desktop.open_menu(pet)?;
    desktop.menu_key("Escape")?;
    desktop.restart()?;
    let pet = wait_for("pet returns after restart", || desktop.window(b"Clawd"))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    let widget = wait_for("hidden widget can be shown again", || {
        desktop.window(b"Clawd usage")
    })?;
    let restored = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((restored.x, restored.y), expected);
    desktop.open_menu(pet)?;
    desktop.focus_menu_row(ROW_PET)?;
    desktop.menu_key("Return")?;
    wait_for("hiding Clawd leaves the widget visible", || {
        Ok((!desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show restores both windows", || {
        Ok((desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    let restored = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((restored.x, restored.y), expected);

    desktop.request(RESET_USAGE_POSITION)?;
    wait_for("widget resets to its own default position", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == widget_default).then_some(()))
    })?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.x, geometry.y), pet_expected);

    desktop.request(RESET_PET_POSITION)?;
    wait_for("pet resets without moving the widget", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_original.x, pet_original.y)).then_some(()))
    })?;
    let geometry = desktop.conn.get_geometry(widget)?.reply()?;
    assert_eq!((geometry.x, geometry.y), widget_default);

    desktop.drag_line_off_screen_and_show(widget)?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.x, geometry.y), (pet_original.x, pet_original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn clawd_and_the_widget_resize_apart_and_keep_their_sizes_across_restarts() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_screen(
        "3840x2160x24",
        None,
        Some(r#"{"position":{"x":800,"y":600},"is_visible":true,"scale":3}"#),
    )?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    for percentage in [200, 300, 100, 150] {
        desktop.set_scale(percentage)?;
        desktop.scaled_frame(pet, 480, 120, percentage)?;
        desktop.line_at(widget, 100)?;
    }
    for percentage in [300, 200] {
        desktop.set_widget_scale(percentage)?;
        desktop.line_at(widget, percentage)?;
    }
    desktop.published("usageScale", &serde_json::json!(200))?;
    desktop.published("scale", &serde_json::json!(1.5))?;
    let pet_scaled = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_scaled = desktop.settled_line(widget)?;
    assert_eq!(i32::from(pet_scaled.y) + i32::from(pet_scaled.height), 2160);
    desktop.point_at_widget(widget)?;
    desktop.drag_by(100, 60)?;
    wait_for("200% widget remains draggable", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(
            ((geometry.x, geometry.y) == (widget_scaled.x + 100, widget_scaled.y + 60))
                .then_some(()),
        )
    })?;
    desktop.assert_bounds(pet, &pet_scaled)?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-180, -120)?;
    wait_for("150% pet retains its input shape", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (pet_scaled.x - 180, pet_scaled.y - 120)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    let widget_moved = desktop.settled_line(widget)?;
    desktop.restart()?;
    let pet = wait_for("scaled pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("scaled widget returns", || desktop.window(b"Clawd usage"))?;
    desktop.scaled_frame(pet, 480, 120, 150)?;
    desktop.line_at(widget, 200)?;
    desktop.assert_bounds(pet, &pet_scaled)?;
    let widget_restored = desktop.settled_line(widget)?;
    assert_eq!(
        (widget_restored.x, widget_restored.y),
        (widget_moved.x, widget_moved.y)
    );

    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    desktop.set_widget_scale(300)?;
    assert!(!desktop.is_visible(widget)?);
    desktop.restart()?;
    let pet = wait_for("pet returns with hidden widget", || {
        desktop.window(b"Clawd")
    })?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    let widget = wait_for("hidden widget returns at its own size", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.scaled_frame(pet, 480, 120, 150)?;
    desktop.line_at(widget, 300)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_widget_saved_before_its_own_size_starts_at_clawds() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    desktop.set_scale(200)?;
    desktop.scaled_frame(pet, 480, 120, 200)?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-usage.json");
    wait_for("the widget saves its placement", || {
        Ok(fs::read_to_string(&saved_path)
            .is_ok_and(|text| text.contains("scale_percent"))
            .then_some(()))
    })?;
    let mut saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&saved_path)?)?;
    saved
        .as_object_mut()
        .context("the widget saves an object")?
        .remove("scale_percent");
    fs::write(&saved_path, serde_json::to_vec(&saved)?)?;
    desktop.restart()?;
    let widget = wait_for("widget returns", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 200)?;
    desktop.published("usageScale", &serde_json::json!(200))?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn sizes_below_100_shrink_clawd_but_not_the_menu_or_the_usage_line() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let menu = desktop.open_menu(pet)?;
    let menu_at_one = desktop.conn.get_geometry(menu)?.reply()?;
    desktop.menu_key("Escape")?;
    for (percentage, width, height) in [(50, 240, 60), (67, 320, 80)] {
        desktop.set_scale(percentage)?;
        wait_for("Clawd paints a smaller frame on the floor", || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.width, geometry.height) == (width, height)
                && i32::from(geometry.y) + i32::from(height) == 768
                && desktop.body_center(pet)?.is_some())
            .then_some(()))
        })?;
        desktop.line_at(widget, 100)?;
        let menu = desktop.open_menu(pet)?;
        let menu_geometry = desktop.conn.get_geometry(menu)?.reply()?;
        // The status strip's usage message can change between opens, which moves only the
        // menu's width; every line and row keeps its 100 height.
        assert_eq!(menu_geometry.height, menu_at_one.height);
        desktop.menu_key("Escape")?;
    }
    desktop.restart()?;
    let pet = wait_for("small pet returns", || desktop.window(b"Clawd"))?;
    let geometry = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((geometry.width, geometry.height), (320, 80));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn initial_and_legacy_widget_positions_are_saved_before_the_pet_moves() -> anyhow::Result<()> {
    for (placement, legacy_expected, is_visible) in [
        (None, None, true),
        (
            Some(r#"{"offset_x_px":-70,"offset_y_px":170,"is_visible":false}"#),
            Some((30, 270)),
            false,
        ),
    ] {
        let mut desktop = Desktop::with_placement(Some("100 100\n"), placement)?;
        let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
        let mut expected = legacy_expected.unwrap_or_default();
        if is_visible {
            let widget = wait_for("initial widget appears", || desktop.window(b"Clawd usage"))?;
            let geometry = desktop.settled_line(widget)?;
            assert!(
                (100..580).contains(&geometry.x),
                "the line starts above Clawd"
            );
            assert_eq!(
                i32::from(geometry.y) + i32::from(geometry.height),
                648,
                "the line sits on Clawd's head when there is no room below him"
            );
            expected = (geometry.x, geometry.y);
        }
        desktop.choose_floor(400)?;
        desktop.choose_walk_range(300, 780)?;
        wait_for("pet moves before the widget is touched", || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y) == (300, 280)).then_some(()))
        })?;
        wait_for("pet position is saved before restarting", || {
            let position =
                fs::read_to_string(desktop.directory.path().join("mimux-pet/desk-position"))?;
            Ok((position == "300 280\n").then_some(()))
        })?;
        desktop.restart()?;
        let pet = wait_for("pet returns", || desktop.window(b"Clawd"))?;
        desktop.open_menu(pet)?;
        assert_eq!(desktop.window(b"Clawd usage")?.is_some(), is_visible);
        if is_visible {
            desktop.menu_key("Escape")?;
        } else {
            desktop.focus_menu_row(ROW_USAGE_LINE)?;
            desktop.menu_key("Return")?;
        }
        let widget = wait_for("widget is visible", || desktop.window(b"Clawd usage"))?;
        let geometry = desktop.settled_line(widget)?;
        assert_eq!((geometry.x, geometry.y), expected);
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        assert_eq!((geometry.x, geometry.y), (300, 280));
    }
    Ok(())
}

impl Desktop {
    /// Saves an account's choice as the settings picker does, beside whatever the pet saved.
    fn save_account_choice(&self, name: &str, visibility: AccountVisibility) -> anyhow::Result<()> {
        usage_display::save_account_visibility_in(
            &PetStateDirectory::in_state_home(self.directory.path().to_owned()),
            ClaudeAccountName::try_new(name.to_owned())?,
            visibility,
        )?;
        Ok(())
    }
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn widget_styles_apply_and_survive_restarting_while_hidden() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.restart()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    // A lone message draws alike in both looks, whose layouts the unit tests tell apart.
    for (requested, style) in [
        ("block", "block"),
        ("ribbon", "card"),
        ("line", "block"),
        ("card", "card"),
    ] {
        desktop.request(&format!(
            r#"{{"request":"set-usage-style","style":"{requested}"}}"#
        ))?;
        desktop.published("usageStyle", &serde_json::json!(style))?;
        desktop.line_at(widget, 100)?;
    }
    desktop.menu_row(pet, ROW_USAGE_LINE)?;
    desktop.restart()?;
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.request(r#"{"request":"set-usage-visible","isVisible":true}"#)?;
    let widget = wait_for("saved style returns", || desktop.window(b"Clawd usage"))?;
    desktop.line_at(widget, 100)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn account_choices_hide_every_row_persist_and_return_when_usage_is_current() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.mimux.report_usage(SystemTime::UNIX_EPOCH)?;
    desktop.save_account_choice("main", AccountVisibility::Hide)?;
    wait_for("the hidden account removes the widget", || {
        Ok(desktop.window(b"Clawd usage")?.is_none().then_some(()))
    })?;
    desktop.published("isUsageVisible", &serde_json::json!(true))?;
    desktop.restart()?;
    wait_for("pet returns", || desktop.window(b"Clawd"))?;
    assert!(desktop.window(b"Clawd usage")?.is_none());
    desktop.save_account_choice("main", AccountVisibility::Show)?;
    wait_for("show restores an expired account", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.save_account_choice("main", AccountVisibility::OnlyWhenCurrent)?;
    wait_for("expired account hides", || {
        Ok(desktop.window(b"Clawd usage")?.is_none().then_some(()))
    })?;
    desktop.mimux.report_usage(SystemTime::now())?;
    wait_for("a current sample restores usage", || {
        desktop.window(b"Clawd usage")
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn account_choices_saved_by_another_surface_reach_the_running_and_the_stopped_pet()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.mimux.report_usage(SystemTime::now())?;

    desktop.save_account_choice("main", AccountVisibility::Hide)?;
    wait_for("the running pet hides the account", || {
        Ok(desktop.window(b"Clawd usage")?.is_none().then_some(()))
    })?;
    desktop.request(r#"{"request":"set-usage-style","style":"card"}"#)?;
    desktop.save_account_choice("alt", AccountVisibility::OnlyWhenCurrent)?;
    let both = serde_json::json!({
        "mode_default": "show",
        "accounts": {"alt": "only-when-current", "main": "hide"},
    });
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-usage.json");
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&saved_path)?)?;
    assert_eq!(
        saved["accounts_shown"], both,
        "the pet's saves keep both choices"
    );
    assert_eq!(saved["style"], "card");

    desktop.stop()?;
    desktop.save_account_choice("main", AccountVisibility::OnlyWhenCurrent)?;
    desktop.start()?;
    desktop.published("usageStyle", &serde_json::json!("card"))?;
    wait_for("the current account returns after the restart", || {
        desktop.window(b"Clawd usage")
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn attached_usage_follows_the_pet_restores_free_placement_when_hidden_and_detaches_on_drag()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.restart()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-200, -250)?;
    let free = desktop.settled_line(widget)?;
    desktop.choose_floor(500)?;
    desktop.request(ATTACH_USAGE)?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    let attached = wait_for("tag sits under the feet", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((490..510).contains(&geometry.y)).then_some(geometry))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -80)?;
    wait_for("tag follows while Clawd is held", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok((geometry.x < attached.x - 50 && geometry.y < attached.y - 30).then_some(()))
    })?;
    desktop.input(&["mouseup", "1"])?;
    desktop.command().arg("hide").status()?;
    wait_for("usage-only mode restores the free position", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == (free.x, free.y)).then_some(()))
    })?;
    assert!(desktop.is_visible(widget)?);
    desktop.menu_row(widget, ROW_PET)?;
    desktop.restart()?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    wait_for("pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("attached tag returns", || desktop.window(b"Clawd usage"))?;
    desktop.drag_attached_tag(widget, -180, -100)?;
    let detached = desktop.settled_line(widget)?;
    desktop.choose_floor(650)?;
    desktop.assert_line_bounds(widget, &detached)?;
    desktop.request(ATTACH_USAGE)?;
    desktop.published("usageAttachment", &serde_json::json!("pet-feet"))?;
    desktop.request(RESET_USAGE_POSITION)?;
    desktop.published("usageAttachment", &serde_json::json!("free"))?;
    Ok(())
}
