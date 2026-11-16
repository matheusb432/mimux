//! `mimux-pet restart`: replacing this build's and a legacy pet, and sleeping or missing
//! displays.

use std::{
    fs, os::unix::process::CommandExt, path::PathBuf, process::Command, thread, time::Duration,
};

use mimux_client::local_server::pet_control;

use super::{BODY_PIXELS, Desktop, Process, copy_pet_executable, wait_for};

/// A stand-in for a pet whose session has ended, run as `python3 pet` so its command line reads as
/// a pet's: it holds the single-instance lock, then marks itself ready, until it is stopped or 30
/// seconds pass.
const SESSIONLESS_PET_STAND_IN: &str = r#"import fcntl, os, time
directory = os.path.join(os.environ["XDG_RUNTIME_DIR"], "clawd-stage")
os.makedirs(directory, mode=0o700, exist_ok=True)
lock = open(os.path.join(directory, "desk.lock"), "a")
fcntl.flock(lock, fcntl.LOCK_EX)
open(os.path.join(directory, "stand-in-ready"), "w").close()
time.sleep(30)
"#;

/// A running `pet` process as `/proc` shows it.
struct PetProcess {
    executable: PathBuf,
    arguments: Vec<String>,
    environment: Vec<String>,
}

impl Desktop {
    /// Every `pet` process isolated to this desktop, found by the runtime directory its
    /// environment names.
    fn pet_processes(&self) -> anyhow::Result<Vec<PetProcess>> {
        let runtime_entry = format!("XDG_RUNTIME_DIR={}", self.directory.path().display());
        let split_nul = |bytes: &[u8]| -> Vec<String> {
            bytes
                .split(|byte| *byte == 0)
                .filter(|part| !part.is_empty())
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect()
        };
        let mut pets = Vec::new();
        for entry in fs::read_dir("/proc")? {
            let process = entry?.path();
            // Other users' processes, and ones that exit mid-scan, cannot be read.
            let (Ok(environment), Ok(arguments), Ok(executable)) = (
                fs::read(process.join("environ")),
                fs::read(process.join("cmdline")),
                fs::read_link(process.join("exe")),
            ) else {
                continue;
            };
            let environment = split_nul(&environment);
            let arguments = split_nul(&arguments);
            if environment.contains(&runtime_entry)
                && arguments.get(1).map(String::as_str) == Some("pet")
            {
                pets.push(PetProcess {
                    executable,
                    arguments,
                    environment,
                });
            }
        }
        Ok(pets)
    }
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn restart_replaces_the_running_pet_in_place_and_keeps_a_hidden_one_hidden() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let floor_y = desktop.settled_pet(pet)?.y;

    assert!(desktop.command().arg("restart").status()?.success());
    assert!(
        wait_for("the running pet stops cleanly", || Ok(desktop
            .pet
            .0
            .try_wait()?))?
        .success()
    );
    let pet = wait_for("the restarted pet appears", || desktop.window(b"Clawd"))?;
    assert_eq!(desktop.settled_pet(pet)?.y, floor_y, "he keeps his floor");
    wait_for("the restarted pet takes settings requests", || {
        Ok(desktop
            .directory
            .path()
            .join("clawd-stage/desk.sock")
            .exists()
            .then_some(()))
    })?;

    assert!(desktop.command().arg("hide").status()?.success());
    wait_for("hide unmaps the pet", || {
        Ok((!desktop.is_visible(pet)?).then_some(()))
    })?;
    assert!(desktop.command().arg("restart").status()?.success());
    wait_for("a hidden pet restarts hidden beside his usage", || {
        Ok(
            (desktop.window(b"Clawd")?.is_none() && desktop.window(b"Clawd usage")?.is_some())
                .then_some(()),
        )
    })?;

    desktop.show()?;
    let pet = wait_for("show brings him back", || desktop.window(b"Clawd"))?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn restart_replaces_a_legacy_pet_with_this_build_and_keeps_its_arguments_and_environment()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;
    let legacy_path = desktop.directory.path().join("legacy-clawd-stage");
    copy_pet_executable(&legacy_path)?;
    desktop.pet = Process(
        desktop
            .command_from(&legacy_path)
            .arg0("clawd-stage")
            .args(["pet", "--width", "400", "--look", "classic"])
            .env("LEGACY_PET_MARK", "kept")
            .spawn()?,
    );
    wait_for("the legacy pet appears", || desktop.window(b"Clawd"))?;

    assert!(desktop.command().arg("restart").status()?.success());

    assert!(
        wait_for("the legacy pet stops cleanly", || Ok(desktop
            .pet
            .0
            .try_wait()?))?
        .success()
    );
    let pet = wait_for("the restarted pet appears", || desktop.window(b"Clawd"))?;
    let pets = desktop.pet_processes()?;
    assert_eq!(pets.len(), 1, "one pet runs");
    assert_eq!(
        pets[0].executable,
        fs::canonicalize(env!("CARGO_BIN_EXE_mimux-pet"))?
    );
    assert_eq!(
        pets[0].arguments,
        [
            "mimux-pet",
            "pet",
            "--notify-ready",
            "--width",
            "400",
            "--height",
            "120"
        ]
    );
    assert!(
        pets[0]
            .environment
            .iter()
            .any(|entry| entry == "LEGACY_PET_MARK=kept")
    );
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn restart_does_nothing_while_no_pet_runs() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    desktop.pet.0.kill()?;
    desktop.pet.0.wait()?;

    assert!(desktop.command().arg("restart").status()?.success());
    thread::sleep(Duration::from_millis(300));
    assert!(desktop.window(b"Clawd")?.is_none());
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn while_every_monitor_sleeps_show_and_restart_say_so_and_clawd_appears_once_one_wakes()
-> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let runtime = desktop.directory.path().join("clawd-stage");
    wait_for("pet appears", || desktop.window(b"Clawd"))?;
    desktop.stop()?;
    let lit = desktop.turn_displays_off()?;

    for command in ["show", "restart"] {
        let output = desktop.command().arg(command).output()?;
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout)?,
            format!("{}\n", pet_control::MONITOR_WAKE_NOTICE)
        );
        assert_eq!(desktop.pet_processes()?.len(), 1, "one pet waits");
        assert!(desktop.window(b"Clawd")?.is_none());
        assert!(desktop.window(b"Clawd usage")?.is_none());
        assert!(pet_control::is_waiting_for_monitor(&runtime)?);
    }

    desktop.turn_displays_on(&lit)?;
    let pet = wait_for("Clawd appears once a monitor wakes", || {
        desktop.window(b"Clawd")
    })?;
    assert!(!pet_control::is_waiting_for_monitor(&runtime)?);
    wait_for("Clawd paints himself", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&BODY_PIXELS[0])
            .then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn restart_says_clawd_starts_at_the_next_login_once_no_session_serves_his_display_but_show_fails()
-> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    fs::write(directory.path().join("pet"), SESSIONLESS_PET_STAND_IN)?;
    let sessionless = |program: &str| {
        let mut command = Command::new(program);
        command
            .current_dir(directory.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("XDG_RUNTIME_DIR", directory.path())
            .env("XDG_STATE_HOME", directory.path())
            .env("XDG_CONFIG_HOME", directory.path())
            .env("XDG_DATA_HOME", directory.path());
        command
    };
    let mut stand_in = Process(sessionless("python3").arg("pet").spawn()?);
    let ready = directory.path().join("clawd-stage/stand-in-ready");
    wait_for("the stand-in holds the lock", || {
        Ok(ready.exists().then_some(()))
    })?;

    let output = sessionless(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("restart")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "No graphical session runs, so Clawd will start at the next login.\n"
    );
    wait_for("restart stops the pet", || Ok(stand_in.0.try_wait()?))?;
    let log = fs::read_to_string(directory.path().join("clawd-stage/desk.log"))?;
    assert!(log.contains("no graphical session runs"), "{log}");

    let output = sessionless(env!("CARGO_BIN_EXE_mimux-pet"))
        .arg("show")
        .output()?;
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr)?;
    assert!(
        error.contains("Clawd did not start") && error.contains("no graphical session runs"),
        "{error}"
    );
    Ok(())
}
