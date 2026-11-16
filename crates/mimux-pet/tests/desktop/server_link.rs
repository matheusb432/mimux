//! Clawd's link to the Mimux server: losing it, still opening the GUI, and reconnecting.

use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::Context;

use super::{Desktop, GUI_STAND_IN_NAME, Process, ask, poll_until, wait_for, write_stand_in};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_lost_server_unplugs_the_pet_but_clicks_still_open_the_gui_and_it_reconnects()
-> anyhow::Result<()> {
    use std::io::{BufRead as _, BufReader};

    let mut desktop = Desktop::new()?;
    desktop.mimux.create_active_profile()?;
    let gui = std::env::var_os("MIMUX_TEST_REAL_GUI")
        .context("just pet desktop supplies the real GUI")?;
    let mut bus = Process(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().context("private bus output")?).read_line(&mut address)?;
    let launcher = desktop.directory.path().join(GUI_STAND_IN_NAME);
    fs::write(launcher.with_extension("bus"), &address)?;
    std::os::unix::fs::symlink(&gui, launcher.with_extension("real"))?;
    write_stand_in(
        &launcher,
        r#"#!/bin/sh
IFS= read -r DBUS_SESSION_BUS_ADDRESS < "$0.bus"
export DBUS_SESSION_BUS_ADDRESS
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
exec "$0.real" "$@"
"#,
    )?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let unplugged = |desktop: &Desktop| -> anyhow::Result<bool> {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == [0xc7, 0xbd, 0xb9]))
    };
    let plain_height = desktop.menu_height(pet)?;
    ask(&desktop, "orchard")?;
    desktop.wait_for_session_rows(pet, plain_height, 1)?;
    desktop.mimux.stop()?;
    poll_until(Duration::from_secs(12), || {
        Ok(unplugged(&desktop)?.then_some(()))
    })?
    .context("Clawd trails the unplugged cord")?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let recovery_title = "Mimux — Server unreachable";
    let recovery = wait_for("the real GUI shows its startup recovery panel", || {
        desktop.gui_window(recovery_title)
    })
    .with_context(|| {
        format!(
            "GUI log: {}",
            fs::read_to_string(desktop.directory.path().join("clawd-stage/desk.log"))
                .unwrap_or_default()
        )
    })?;
    assert!(desktop.is_visible(recovery)?);
    let gui_command = |desktop: &Desktop| {
        let mut command = desktop.command_from(Path::new(&gui));
        command
            .env("DBUS_SESSION_BUS_ADDRESS", address.trim())
            .env("GDK_BACKEND", "x11")
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
        command
    };
    assert!(gui_command(&desktop).arg("settings").status()?.success());
    assert_eq!(desktop.gui_window(recovery_title)?, Some(recovery));
    desktop.mimux.restart()?;
    poll_until(Duration::from_secs(12), || {
        Ok((!unplugged(&desktop)?).then_some(()))
    })?
    .context("Clawd reconnects")?;
    poll_until(Duration::from_secs(15), || {
        Ok(desktop.gui_window(recovery_title)?.is_none().then_some(()))
    })?
    .context("the recovered GUI leaves its startup panel")?;
    wait_for("the GUI's session window opens", || {
        desktop.gui_window("Mimux")
    })
    .with_context(|| {
        format!(
            "GUI log: {}",
            fs::read_to_string(desktop.directory.path().join("clawd-stage/desk.log"))
                .unwrap_or_default()
        )
    })?;
    assert!(gui_command(&desktop).arg("stop").status()?.success());
    Ok(())
}
