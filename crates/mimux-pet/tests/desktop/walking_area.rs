//! Clawd's floor and walking range, and how they and his windows follow monitors.

use x11rb::protocol::xproto::{ConnectionExt as _, GetGeometryReply};

use super::{
    CHOOSE_WALK_RANGE, Desktop, FLOOR_BOTTOM, LEFT_MONITOR, RIGHT_MONITOR, TestMonitor,
    WALK_SCREEN, wait_for,
};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn floor_and_walk_range_survive_resizing_dragging_and_restart() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let widget_original = desktop.settled_line(widget)?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!(original.y + i16::try_from(original.height)?, 768);

    desktop.choose_floor(500)?;
    desktop.choose_walk_range(900, 100)?;
    wait_for("chosen floor and horizontal boundaries apply", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (100, 380, 800, 120))
                .then_some(()),
        )
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.scaled_frame(pet, 400, 120, 200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    let scaled = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!(
        (scaled.x, scaled.y, scaled.width, scaled.height),
        (100, 260, 800, 240)
    );
    desktop.assert_line_bounds(widget, &widget_original)?;
    desktop.restart()?;
    let pet = wait_for("bounded pet returns", || desktop.window(b"Clawd"))?;
    let widget = wait_for("independent widget returns", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.scaled_frame(pet, 400, 120, 200)?;
    desktop.assert_bounds(pet, &scaled)?;
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.request(CHOOSE_WALK_RANGE)?;
    wait_for("range picker opens", || {
        desktop.window(b"Clawd walking bounds")
    })?;
    desktop.input(&[
        "mousemove",
        "200",
        "300",
        "mousedown",
        "1",
        "mousemove",
        "210",
        "300",
        "mouseup",
        "1",
    ])?;
    desktop.input(&["key", "Escape"])?;
    wait_for("cancel closes the picker", || {
        Ok(desktop
            .window(b"Clawd walking bounds")?
            .is_none()
            .then_some(()))
    })?;
    desktop.assert_bounds(pet, &scaled)?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-300, -100)?;
    wait_for("Clawd can be picked up outside the range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (-200, 160)).then_some(()))
    })?;
    desktop.release_held_drag()?;
    wait_for("Clawd lands back inside his saved bounds", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (100, 260)).then_some(()))
    })?;

    desktop.request(FLOOR_BOTTOM)?;
    wait_for("bottom preset retains the horizontal range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y, geometry.width) == (100, 528, 800)).then_some(()))
    })?;
    desktop.request(WALK_SCREEN)?;
    wait_for("full-screen preset expands the walking range", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y, geometry.width) == (0, 528, 1024)).then_some(()))
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn dropping_on_another_monitor_keeps_the_default_walking_width() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.drop_at(pet, 1600, 400)?;
    let landed = wait_for(
        "default walking area lands on the destination monitor",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok((geometry.x >= 1024
                && geometry.x + 480 <= 2304
                && (geometry.y, geometry.width, geometry.height) == (904, 480, 120))
                .then_some(geometry))
        },
    )?;
    assert!((desktop.body_center_x(pet)? - 1600).abs() < 80);
    desktop.restart()?;
    let pet = wait_for(
        "default walking area restarts on the destination monitor",
        || desktop.window(b"Clawd"),
    )?;
    desktop.assert_bounds(pet, &landed)?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn dropping_on_another_monitor_moves_custom_bounds_and_survives_restart() -> anyhow::Result<()> {
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.choose_floor(696)?;
    desktop.choose_walk_range(128, 896)?;
    desktop.drop_at(pet, 1500, 400)?;
    let landed = wait_for(
        "drop uses the other monitor's floor and walking range",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y, geometry.width) == (1152, 704, 768)).then_some(geometry))
        },
    )?;
    assert!((1152..1920).contains(&desktop.body_center_x(pet)?));
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.restart()?;
    let pet = wait_for("pet restarts on the destination monitor", || {
        desktop.window(b"Clawd")
    })?;
    desktop.assert_bounds(pet, &landed)?;
    desktop.drop_at(pet, 500, 400)?;
    wait_for(
        "returning restores the equivalent original floor and range",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok(((geometry.x, geometry.y, geometry.width) == (128, 576, 768)).then_some(()))
        },
    )?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn clawd_and_the_usage_line_follow_their_monitor_when_another_joins_or_leaves() -> anyhow::Result<()>
{
    let joined = TestMonitor {
        name: b"joined",
        is_primary: false,
        x: 0,
        y: 0,
        width: 1280,
        height: 1024,
    };
    let left_pushed_right = TestMonitor {
        x: 1280,
        ..LEFT_MONITOR
    };
    let mut desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    let pet_alone = desktop.conn.get_geometry(pet)?.reply()?;
    let widget_alone = desktop.settled_line(widget)?;
    assert!(pet_alone.x < 1024 && widget_alone.x < 1024);
    let shifted = |geometry: &GetGeometryReply| (geometry.x + 1280, geometry.y);

    desktop.set_monitors(&[joined, left_pushed_right])?;
    desktop.announce_monitors()?;
    wait_for("Clawd moves with his monitor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == shifted(&pet_alone)).then_some(()))
    })?;
    wait_for("the usage line moves with its monitor", || {
        let geometry = desktop.conn.get_geometry(widget)?.reply()?;
        Ok(((geometry.x, geometry.y) == shifted(&widget_alone)).then_some(()))
    })?;
    assert!((1280..2304).contains(&desktop.body_center_x(pet)?));

    desktop.set_monitors(&[LEFT_MONITOR, RIGHT_MONITOR])?;
    desktop.restart()?;
    let pet = wait_for("pet restarts on his moved monitor", || {
        desktop.window(b"Clawd")
    })?;
    let widget = wait_for("widget restarts on its moved monitor", || {
        desktop.window(b"Clawd usage")
    })?;
    desktop.assert_bounds(pet, &pet_alone)?;
    desktop.assert_line_bounds(widget, &widget_alone)?;

    desktop.drop_at(pet, 1600, 400)?;
    wait_for("Clawd lands on the right monitor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x >= 1024).then_some(()))
    })?;
    desktop.set_monitors(&[LEFT_MONITOR])?;
    desktop.announce_monitors()?;
    wait_for(
        "Clawd returns to the primary monitor once his is gone",
        || {
            let geometry = desktop.conn.get_geometry(pet)?.reply()?;
            Ok((geometry.x >= 0
                && geometry.x + i16::try_from(geometry.width)? <= 1024
                && geometry.y + i16::try_from(geometry.height)? == 896)
                .then_some(()))
        },
    )?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn dropping_across_a_monitor_edge_refits_the_full_screen_walking_area() -> anyhow::Result<()> {
    let desktop = Desktop::with_monitors()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.set_scale(200)?;
    desktop.request(WALK_SCREEN)?;
    for (x, home_x, home_y, width) in [(1040, 1024, 784, 1280), (980, 0, 656, 1024)] {
        desktop.drop_at(pet, x, 400)?;
        wait_for(
            "release pointer selects the monitor and refits its walking area",
            || {
                let geometry = desktop.conn.get_geometry(pet)?.reply()?;
                Ok(((geometry.x, geometry.y, geometry.width, geometry.height)
                    == (home_x, home_y, width, 240))
                    .then_some(()))
            },
        )?;
        assert!(
            (i32::from(home_x)..i32::from(home_x) + i32::from(width))
                .contains(&desktop.body_center_x(pet)?)
        );
    }
    Ok(())
}
