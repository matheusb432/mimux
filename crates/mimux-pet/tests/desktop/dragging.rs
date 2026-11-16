//! Dragging, dropping, and throwing Clawd, and how he falls and lands.

use std::{
    fs, thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask},
    },
};

use super::{Desktop, WALK_SCREEN, wait_for};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn dragging_reacts_and_keeps_the_pointer_grab_until_release() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.point_at_pet(pet)?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&["mousedown", "1"])?;
    let has_heart = |pixels: &[u8]| pixels.as_chunks::<4>().0.contains(&[0x8f, 0x7b, 0xf2, 255]);
    wait_for("picking up Clawd shows his heart", || {
        Ok(has_heart(&desktop.pixels(pet)?).then_some(()))
    })?;
    for distance in [-120, 60] {
        desktop.input(&["mousemove_relative", "--", &distance.to_string(), "-40"])?;
        let expected_x = if distance == -120 {
            original.x - 120
        } else {
            original.x - 60
        };
        wait_for(
            "Clawd follows the held pointer outside his original shape",
            || {
                let position = desktop.conn.get_geometry(pet)?.reply()?;
                Ok((position.x == expected_x).then_some(()))
            },
        )?;
        assert!(has_heart(&desktop.pixels(pet)?));
    }
    desktop.input(&["mouseup", "1"])?;
    let saved_path = desktop.directory.path().join("mimux-pet/desk-position");
    let expected = format!("{} {}\n", original.x, original.y);
    wait_for("release preserves the configured area", || {
        Ok(fs::read_to_string(&saved_path)
            .ok()
            .filter(|saved| *saved == expected))
    })?;
    desktop.input(&["mousemove", "0", "0"])?;
    wait_for("release ends the held reaction", || {
        Ok((!has_heart(&desktop.pixels(pet)?)).then_some(()))
    })?;
    wait_for("Clawd falls back to his floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((geometry.x, geometry.y) == (original.x, original.y)).then_some(()))
    })?;
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((released.x, released.y), (original.x, original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_queued_drag_ends_at_the_release_coordinates() -> anyhow::Result<()> {
    use x11rb::protocol::xproto::{
        BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent, EventMask, MOTION_NOTIFY_EVENT,
        MotionNotifyEvent,
    };

    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let original = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.point_at_pet(pet)?;
    let center_original = desktop.body_center_x(pet)?;
    let press = ButtonPressEvent {
        response_type: BUTTON_PRESS_EVENT,
        detail: 1,
        event: pet,
        root: desktop.root,
        root_x: 700,
        root_y: 600,
        same_screen: true,
        ..ButtonPressEvent::default()
    };
    desktop
        .conn
        .send_event(false, pet, EventMask::BUTTON_PRESS, press)?;
    for step in 0..600_i16 {
        desktop.conn.send_event(
            false,
            pet,
            EventMask::BUTTON1_MOTION,
            MotionNotifyEvent {
                response_type: MOTION_NOTIFY_EVENT,
                event: pet,
                root: desktop.root,
                root_x: 700 - step / 10,
                root_y: 600 - step / 20,
                same_screen: true,
                ..MotionNotifyEvent::default()
            },
        )?;
    }
    desktop.conn.send_event(
        false,
        pet,
        EventMask::BUTTON_RELEASE,
        ButtonPressEvent {
            response_type: BUTTON_RELEASE_EVENT,
            root_x: 580,
            root_y: 520,
            ..press
        },
    )?;
    desktop.conn.flush()?;
    wait_for("release catches up with a burst of queued motion", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        let center = desktop.body_center_x(pet)?;
        Ok(((geometry.x, geometry.y) == (original.x, original.y)
            && (center - (center_original - 120)).abs() < 20)
            .then_some(()))
    })?;
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((released.x, released.y), (original.x, original.y));
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_drop_animates_to_a_custom_floor_and_can_be_caught_midair() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.scaled_frame(pet, 480, 120, 200)?;
    desktop
        .choose_floor(1600)
        .context("choosing the falling floor")?;
    desktop
        .choose_walk_range(800, 2800)
        .context("choosing the falling range")?;
    let home = wait_for("custom floor and range are applied", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (800, 1360, 2000, 240))
                .then_some(geometry),
        )
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-100, -600)?;
    wait_for("Clawd is held above his floor", || {
        Ok((desktop.conn.get_geometry(pet)?.reply()?.y == home.y - 600).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(120));
    desktop.input(&["mouseup", "1"])?;
    let mut heights = Vec::new();
    wait_for("falling frames end at the configured floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        heights.push(geometry.y);
        assert!(geometry.y >= home.y - 600 && geometry.y <= home.y);
        assert!(
            desktop.body_center(pet)?.is_some(),
            "Clawd stays visible while falling"
        );
        Ok(((geometry.x, geometry.y) == (home.x, home.y)).then_some(()))
    })?;
    heights.dedup();
    assert!(
        heights.len() >= 6,
        "fall must show intermediate frames: {heights:?}"
    );
    assert!(
        heights[0] < home.y - 400,
        "release must not teleport toward the floor"
    );
    assert!(heights.windows(2).all(|pair| pair[1] >= pair[0]));
    desktop.assert_line_bounds(widget, &widget_original)?;

    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(0, -800)?;
    thread::sleep(Duration::from_millis(120));
    desktop.input(&["mouseup", "1"])?;
    wait_for("second fall starts", || {
        let y = desktop.conn.get_geometry(pet)?.reply()?.y;
        Ok((y > home.y - 750 && y < home.y - 400).then_some(()))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["mousedown", "1"])?;
    wait_for("catching him restores the held heart", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&[0x8f, 0x7b, 0xf2, 255])
            .then_some(()))
    })?;
    let caught = desktop.conn.get_geometry(pet)?.reply()?;
    assert!(caught.y < home.y - 300);
    thread::sleep(Duration::from_millis(120));
    desktop.assert_bounds(pet, &caught)?;
    desktop.input(&["mouseup", "1"])?;
    desktop.command().arg("hide").status()?;
    wait_for("hiding cancels the active fall", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    desktop.show()?;
    wait_for("show returns him to the saved floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            (desktop.is_visible(pet)? && (geometry.x, geometry.y) == (home.x, home.y))
                .then_some(()),
        )
    })?;
    desktop.assert_line_bounds(widget, &widget_original)?;

    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn clicking_a_falling_pet_opens_the_gui_and_leaves_him_falling_to_his_floor() -> anyhow::Result<()>
{
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.set_scale(200)?;
    let home = desktop.settled_pet(pet)?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(0, -800)?;
    thread::sleep(Duration::from_millis(120));
    desktop.input(&["mouseup", "1"])?;
    wait_for("the fall before a short click starts", || {
        let y = desktop.conn.get_geometry(pet)?.reply()?.y;
        Ok((y > home.y - 750 && y < home.y - 400).then_some(()))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    desktop.gui_launch(1)?;
    wait_for("a short click leaves him falling to his floor", || {
        let position = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(((position.x, position.y) == (home.x, home.y)).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn landing_presents_the_new_position_and_pixels_together() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.set_scale(200)?;
    desktop.request(WALK_SCREEN)?;
    let home = wait_for("walking range spans the 4K display", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == 0 && geometry.width == 3840).then_some(geometry))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.hold_drag_by(-600, -1000)?;
    wait_for("Clawd is held above and left of his floor", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((geometry.x == -600 && geometry.y == home.y - 1000).then_some(()))
    })?;
    thread::sleep(Duration::from_millis(120));
    let expected_x = desktop.body_center_x(pet)?;
    desktop
        .conn
        .change_window_attributes(
            pet,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;
    desktop.input(&["mouseup", "1"])?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        anyhow::ensure!(Instant::now() < deadline, "Clawd did not land");
        if let Some(Event::ConfigureNotify(event)) = desktop.conn.poll_for_event()?
            && event.window == pet
            && event.x == home.x
            && event.y == home.y
        {
            // Keep the observation from mixing geometry and pixels from different frames.
            desktop.conn.grab_server()?;
            let landed_x = desktop.body_center_x(pet);
            desktop.conn.ungrab_server()?;
            desktop.conn.flush()?;
            let landed_x = landed_x?;
            assert!(
                (landed_x - expected_x).abs() <= 48,
                "landing flashed at x={landed_x}, expected near {expected_x}"
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_flick_throws_clawd_in_an_arc_within_his_configured_bounds() -> anyhow::Result<()> {
    let desktop = Desktop::with_screen("3840x2160x24", None, None)?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("widget appears", || desktop.window(b"Clawd usage"))?;
    desktop.set_scale(200)?;
    desktop.set_widget_scale(200)?;
    desktop.line_at(widget, 200)?;
    let widget_original = desktop.settled_line(widget)?;
    desktop.choose_floor(1600)?;
    desktop.choose_walk_range(800, 2800)?;
    let home = wait_for("throwing bounds are applied", || {
        let geometry = desktop.conn.get_geometry(pet)?.reply()?;
        Ok(
            ((geometry.x, geometry.y, geometry.width, geometry.height) == (800, 1360, 2000, 240))
                .then_some(geometry),
        )
    })?;
    desktop.point_at_pet(pet)?;
    let held_x = desktop.body_center_x(pet)?;
    desktop.hold_drag_by(1900 - held_x, -400)?;
    thread::sleep(Duration::from_millis(120));
    let released = desktop.conn.get_geometry(pet)?.reply()?;
    desktop.input(&[
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "sleep",
        "0.02",
        "mousemove_relative",
        "--",
        "-30",
        "-30",
        "mouseup",
        "1",
    ])?;
    let released = (released.x - 120, released.y - 120);
    wait_for("release continues upward and sideways", || {
        let position = desktop.conn.get_geometry(pet)?.reply()?;
        Ok((position.y < released.1 - 40 && position.x < released.0 - 40).then_some(()))
    })?;
    let mut heights = Vec::new();
    wait_for(
        "the arc bounces and settles on the configured floor",
        || {
            let position = desktop.conn.get_geometry(pet)?.reply()?;
            heights.push(position.y);
            let (x, _) = desktop
                .body_center(pet)?
                .context("Clawd disappeared during the throw")?;
            assert!(
                (800..=2800).contains(&x),
                "throw escaped its range at x={x}"
            );
            assert!((0..=home.y).contains(&position.y));
            Ok(((position.x, position.y) == (home.x, home.y)).then_some(()))
        },
    )?;
    assert!(heights.iter().min().copied().unwrap() < released.1 - 80);
    assert!(heights.windows(2).any(|pair| pair[1] > pair[0]));
    desktop.assert_line_bounds(widget, &widget_original)?;
    assert_eq!(
        fs::read_to_string(desktop.directory.path().join("mimux-pet/desk-position"))?,
        format!("{} {}\n", home.x, home.y),
    );
    Ok(())
}
