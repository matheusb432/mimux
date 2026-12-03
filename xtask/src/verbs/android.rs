//! Brings Mimux's Android app on the attached phones up to this checkout's sources, for
//! `just android update` and the Android step of `just update`.
//!
//! A phone qualifies when adb reaches it over USB and it already has the app installed, so
//! emulators, devices over wireless adb, and phones without the app are left alone, and the rule
//! needs no configuration. Each build carries the fingerprint of the sources it was built from in
//! its version name, which tells whether a phone already runs these sources.

mod adb;
mod computer_list;
mod source_fingerprint;

use std::{path::Path, process::Command, time::Duration};

use adb::{AdbSerial, ApplicationId};
use anyhow::{Context as _, Result, bail};
use source_fingerprint::SourceFingerprint;

const RELAY_FOREGROUND_TIMEOUT: Duration = Duration::from_secs(30);
const RELAY_POLL_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) fn print_source_fingerprint(root: &Path) -> Result<()> {
    println!("{}", SourceFingerprint::from_checkout(root)?);
    Ok(())
}

pub(crate) fn update(root: &Path) -> Result<()> {
    runtime()?.block_on(update_phones(root))
}

/// Writes the computer list onto the device at `serial` from this box's Mimux configuration.
pub(crate) fn write_computers(root: &Path, serial: String) -> Result<()> {
    if which::which(adb::PROGRAM).is_err() {
        bail!("{} is not on PATH", adb::PROGRAM);
    }
    let serial = AdbSerial::new(serial)?;
    let application_id = ApplicationId::new(just_output(root, &["android", "_application-id"])?)?;
    runtime()?.block_on(computer_list::write(root, &serial, &application_id))
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

async fn update_phones(root: &Path) -> Result<()> {
    if let Some(missing) = missing_toolchain(root)? {
        println!("Android app: skipped; {missing}");
        return Ok(());
    }
    let application_id = ApplicationId::new(just_output(root, &["android", "_application-id"])?)?;
    let mut phones = Vec::new();
    for device in adb::devices().await? {
        if device.is_usb_phone() && adb::has_package(&device.serial, &application_id).await? {
            phones.push(device.serial);
        }
    }
    if phones.is_empty() {
        println!("Android app: skipped; no phone attached over USB has {application_id} installed");
        return Ok(());
    }
    let fingerprint = SourceFingerprint::from_checkout(root)?;
    for serial in &phones {
        let installed = adb::installed_fingerprint(serial, &application_id).await?;
        if installed.as_ref() == Some(&fingerprint) {
            println!(
                "Android app: skipped; {serial} already runs the build of these sources ({fingerprint})"
            );
            continue;
        }
        let installed = installed.map_or_else(
            || "a build without a fingerprint".to_owned(),
            |fingerprint| fingerprint.to_string(),
        );
        println!("Android app: updating {serial} from {installed} to {fingerprint}");
        update_phone(root, serial, &application_id).await?;
        println!("Android app: {serial} runs {fingerprint} with its wake relay in the foreground");
    }
    Ok(())
}

/// Writes the phone's `computers.toml` from this box's configuration, then installs over the app,
/// which keeps its data and its external files; writing first leaves the phone on its old build
/// when the write fails, so the next update retries it.
async fn update_phone(
    root: &Path,
    serial: &AdbSerial,
    application_id: &ApplicationId,
) -> Result<()> {
    // Doze would close the relay's network with the screen off; the exemption outlives an install,
    // so repeating it changes nothing on a phone that has it.
    adb::shell(
        serial,
        &[
            "dumpsys",
            "deviceidle",
            "whitelist",
            &format!("+{application_id}"),
        ],
    )
    .await?;
    computer_list::write(root, serial, application_id).await?;
    run_just(root, &["android", "_install", serial.as_ref()])?;
    ensure_relay_runs(serial, application_id).await
}

/// The app's boot receiver starts the relay once an install replaced the app; when it has not
/// within the bound, opening the app starts it, and Home leaves the phone on its launcher.
async fn ensure_relay_runs(serial: &AdbSerial, application_id: &ApplicationId) -> Result<()> {
    if wait_for_relay(serial, application_id).await? {
        return Ok(());
    }
    println!(
        "Android app: the relay did not start after the install on {serial}; opening the app to start it"
    );
    adb::shell(
        serial,
        &[
            "am",
            "start",
            "-n",
            &format!("{application_id}/.MainActivity"),
        ],
    )
    .await?;
    let relay_runs = wait_for_relay(serial, application_id).await;
    adb::shell(serial, &["input", "keyevent", "KEYCODE_HOME"]).await?;
    if !relay_runs? {
        bail!(
            "the wake relay on {serial} is not in the foreground {}s after opening the app",
            RELAY_FOREGROUND_TIMEOUT.as_secs()
        );
    }
    Ok(())
}

async fn wait_for_relay(serial: &AdbSerial, application_id: &ApplicationId) -> Result<bool> {
    let deadline = tokio::time::Instant::now() + RELAY_FOREGROUND_TIMEOUT;
    loop {
        if adb::relay_in_foreground(serial, application_id).await? {
            return Ok(true);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(RELAY_POLL_INTERVAL).await;
    }
}

/// What the `android` recipes' toolchain check and adb report missing, in one line.
fn missing_toolchain(root: &Path) -> Result<Option<String>> {
    let output = Command::new("just")
        .args(["android", "_require-toolchain"])
        .current_dir(root)
        .output()
        .context("just could not start")?;
    if !output.status.success() {
        // Just follows the recipe's own line with one of its own about the failed recipe.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr
            .lines()
            .next()
            .unwrap_or("the Android toolchain check failed");
        return Ok(Some(reason.trim().to_owned()));
    }
    if which::which(adb::PROGRAM).is_err() {
        return Ok(Some(format!("{} is not on PATH", adb::PROGRAM)));
    }
    Ok(None)
}

fn just_output(root: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("just")
        .args(arguments)
        .current_dir(root)
        .output()
        .context("just could not start")?;
    if !output.status.success() {
        bail!(
            "just {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn run_just(root: &Path, arguments: &[&str]) -> Result<()> {
    let status = Command::new("just")
        .args(arguments)
        .current_dir(root)
        .status()
        .context("just could not start")?;
    if !status.success() {
        bail!("just {} failed", arguments.join(" "));
    }
    Ok(())
}
