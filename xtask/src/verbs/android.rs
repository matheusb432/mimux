//! Brings Mimux's Android app up to this checkout's sources, for `just android update` and the
//! Android step of `just update`: publishes a build of them to this box's server, where phones
//! update themselves from, and installs it on the attached phones.
//!
//! A phone qualifies for the install when adb reaches it over USB and it already has the app
//! installed, so emulators, devices over wireless adb, and phones without the app are left alone,
//! and the rule needs no configuration. Each build carries the fingerprint of the sources it was
//! built from in its version name, which tells whether a build or a phone is of these sources.

mod adb;
mod computer_list;
mod release;
mod server;
mod source_fingerprint;
mod version;

use std::{path::Path, process::Command, time::Duration};

use adb::{AdbSerial, ApplicationId};
use anyhow::{Context as _, Result, bail};
use release::{BuildHistory, BuiltRelease};
use source_fingerprint::SourceFingerprint;
use version::Version;

const PUBLISHED_ABIS: &[&str] = &["armeabi-v7a", "arm64-v8a"];

const RELAY_FOREGROUND_TIMEOUT: Duration = Duration::from_secs(30);
const RELAY_POLL_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) fn print_source_fingerprint(root: &Path) -> Result<()> {
    println!("{}", SourceFingerprint::from_checkout(root)?);
    Ok(())
}

pub(crate) fn print_version_code(root: &Path, serial: Option<String>) -> Result<()> {
    let installed = match serial {
        Some(serial) => {
            let serial = AdbSerial::new(serial)?;
            let application_id =
                ApplicationId::new(just_output(root, &["android", "_application-id"])?)?;
            runtime()?.block_on(installed_version(&serial, &application_id))?
        }
        None => None,
    };
    let history = BuildHistory::read(root, installed)?;
    println!("{}", history.reserve_code()?);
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
    runtime()?.block_on(computer_list::write(
        root,
        &serial,
        &application_id,
        computer_list::Sync::Explicit,
    ))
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
    let fingerprint = SourceFingerprint::from_checkout(root)?;
    let application_id = ApplicationId::new(just_output(root, &["android", "_application-id"])?)?;
    // An adb failure still leaves a release available for phones updating over the network.
    let phones = usb_phones(&application_id).await;
    let installed = phones
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|(_, version)| version.clone());
    let history = BuildHistory::read(root, installed)?;
    let release = release_of_sources(root, &fingerprint, &history)?;
    release.publish(root).await?;
    for (serial, version) in phones? {
        if SourceFingerprint::from_version_name(&version.version_name).as_ref()
            == Some(&fingerprint)
        {
            println!(
                "Android app: skipped; {serial} already runs the build of these sources ({fingerprint})"
            );
            continue;
        }
        println!(
            "Android app: updating {serial} from {} to {fingerprint}",
            version.version_name
        );
        update_phone(root, &serial, &application_id, &release).await?;
        println!("Android app: {serial} runs {fingerprint} with its wake relay in the foreground");
    }
    Ok(())
}

async fn installed_version(
    serial: &AdbSerial,
    application_id: &ApplicationId,
) -> Result<Option<Version>> {
    if adb::has_package(serial, application_id).await? {
        return adb::installed_version(serial, application_id)
            .await
            .map(Some);
    }
    Ok(None)
}

async fn usb_phones(application_id: &ApplicationId) -> Result<Vec<(AdbSerial, Version)>> {
    let mut phones = Vec::new();
    if which::which(adb::PROGRAM).is_err() {
        println!(
            "Android app: phones over USB skipped; {} is not on PATH",
            adb::PROGRAM
        );
        return Ok(phones);
    }
    for device in adb::devices().await? {
        if device.is_usb_phone()
            && let Some(version) = installed_version(&device.serial, application_id).await?
        {
            phones.push((device.serial, version));
        }
    }
    if phones.is_empty() {
        println!("Android app: no phone attached over USB has {application_id} installed");
    }
    Ok(phones)
}

fn release_of_sources(
    root: &Path,
    fingerprint: &SourceFingerprint,
    history: &BuildHistory,
) -> Result<BuiltRelease> {
    if let Some(release) = history.reusable(fingerprint, PUBLISHED_ABIS) {
        println!("Android app: this checkout's last build is of these sources ({fingerprint})");
        return Ok(release.clone());
    }
    println!(
        "Android app: building {fingerprint} for {}",
        PUBLISHED_ABIS.join(", ")
    );
    let code = history.reserve_code()?;
    let argument = code.to_string();
    let mut arguments = vec!["android", "_build", &argument];
    arguments.extend_from_slice(PUBLISHED_ABIS);
    run_just(root, &arguments)?;
    BuiltRelease::last_in(root)?
        .filter(|release| {
            release.version.version_code == code && release.covers(fingerprint, PUBLISHED_ABIS)
        })
        .with_context(|| {
            format!("the Android build wrote no build of {fingerprint} with version code {code}")
        })
}

/// Refreshes a USB-managed list from this box's configuration, then installs the published
/// build over the app, which keeps its data and its external files; writing first leaves the phone
/// on its old build when the write fails, so the next update retries it.
async fn update_phone(
    root: &Path,
    serial: &AdbSerial,
    application_id: &ApplicationId,
    release: &BuiltRelease,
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
    computer_list::write(root, serial, application_id, computer_list::Sync::Automatic).await?;
    let abi = just_output(root, &["android", "_device-abi", serial.as_ref()])?;
    let Some(apk) = release.apks.get(&abi) else {
        bail!("{serial} runs {abi}, which the published build has no APK for");
    };
    adb::install(serial, apk).await?;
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

/// What the `android` recipes' toolchain check reports missing, in one line.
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
