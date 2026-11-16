//! Launching the pet and the `show` command: display failures, runtime directories, saved and
//! legacy positions, and hidden windows.

use std::{fs, process::Command};

use anyhow::Context;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::{BODY_PIXELS, Desktop, ROW_BOTH, ROW_PET, wait_for};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn show_recovers_an_unmapped_pet_without_stealing_focus() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let focus = desktop.conn.get_input_focus()?.reply()?.focus;
    desktop.conn.unmap_window(pet)?.check()?;
    assert!(!desktop.is_visible(pet)?);
    desktop.show()?;
    wait_for("show remaps the existing pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    wait_for("recovered pet has painted pixels", || {
        Ok(desktop
            .pixels(pet)?
            .iter()
            .any(|&byte| byte != 0)
            .then_some(()))
    })?;
    assert_eq!(desktop.conn.get_input_focus()?.reply()?.focus, focus);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn visibility_switches_keep_usage_live_and_the_gui_controls_restore_hidden_windows()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.menu_row(pet, ROW_PET)?;
    wait_for("only the pet hides", || {
        Ok((!desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    desktop.set_scale(150)?;
    desktop.set_widget_scale(150)?;
    desktop.line_at(widget, 150)?;
    desktop.menu_row(widget, ROW_PET)?;
    wait_for("widget menu restores pet", || {
        Ok(desktop.is_visible(pet)?.then_some(()))
    })?;
    desktop.menu_row(pet, ROW_BOTH)?;
    wait_for("both windows hide", || {
        Ok((!desktop.is_visible(pet)? && !desktop.is_visible(widget)?).then_some(()))
    })?;
    desktop.request(r#"{"request":"set-pet-visible","isVisible":true}"#)?;
    desktop.request(r#"{"request":"set-usage-visible","isVisible":true}"#)?;
    wait_for("GUI controls restore both", || {
        Ok((desktop.is_visible(pet)? && desktop.is_visible(widget)?).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn launch_reports_display_failure_and_preview_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    for arguments in [vec![], vec!["show"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
            .args(arguments)
            .env("DISPLAY", "invalid-display")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", directory.path())
            .env("XDG_STATE_HOME", directory.path())
            .env("XDG_CONFIG_HOME", directory.path())
            .output()?;
        assert!(!output.status.success());
        assert_eq!(output.stdout, b"");
        let error = String::from_utf8(output.stderr)?;
        assert!(
            error.contains("Clawd did not start")
                && error.contains("could not connect to the X server"),
            "{error}"
        );
    }
    let previous_log = fs::read_to_string(directory.path().join("clawd-stage/desk.log.1"))?;
    assert!(
        previous_log.contains("could not connect to the X server"),
        "{previous_log}"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("preview")
        .env("XDG_RUNTIME_DIR", directory.path().join("unused"))
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(!directory.path().join("unused").exists());
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn commands_refuse_to_run_without_a_runtime_directory() -> anyhow::Result<()> {
    let temporary = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("hide")
        .env_remove("XDG_RUNTIME_DIR")
        .env("TMPDIR", temporary.path())
        .output()?;
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr)?;
    assert!(error.contains("XDG_RUNTIME_DIR"), "{error}");
    assert_eq!(fs::read_dir(temporary.path())?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn bare_launch_paints_before_returning_and_fits_a_saved_position() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    fs::write(
        desktop.directory.path().join("mimux-pet/desk-position"),
        "-200 700\n",
    )?;
    let output = desktop.command().output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"");
    let pet = desktop
        .window(b"Clawd")?
        .context("bare launch returned before mapping Clawd")?;
    let position = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((position.x, position.y), (0, 648));
    assert!(desktop.pixels(pet)?.iter().any(|&byte| byte != 0));
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_first_launch_keeps_the_position_the_legacy_binary_saved() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let state_home = desktop.directory.path().join("state");
    fs::create_dir_all(state_home.join("clawd-stage"))?;
    let legacy_position = state_home.join("clawd-stage/desk-position");
    fs::write(&legacy_position, "-200 700\n")?;

    let output = desktop
        .command()
        .env("XDG_STATE_HOME", &state_home)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pet = desktop
        .window(b"Clawd")?
        .context("bare launch returned before mapping Clawd")?;
    let position = desktop.conn.get_geometry(pet)?.reply()?;
    assert_eq!((position.x, position.y), (0, 648));
    assert!(state_home.join("mimux-pet/desk-position").exists());
    assert_eq!(fs::read_to_string(&legacy_position)?, "-200 700\n");
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn show_still_accepts_an_older_builds_look_argument() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let output = desktop
        .command()
        .args(["show", "--look", "classic"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pet = desktop
        .window(b"Clawd")?
        .context("show returned before mapping Clawd")?;
    wait_for("Clawd appears", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&BODY_PIXELS[0])
            .then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}
