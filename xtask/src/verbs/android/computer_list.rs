//! Writes the computer list onto a device: the checkout's server builds it from this box's Mimux
//! configuration, keeping the kinds of the list the device holds, and adb carries both lists.

use std::{path::Path, time::Duration};

use anyhow::{Context as _, Result, bail};

use super::adb::{self, AdbSerial, ApplicationId};

const FILE_NAME: &str = "computers.toml";
/// Bounds the server's run, which asks `ssh` and Tailscale with bounds of their own per host.
const SERVER_TIMEOUT: Duration = Duration::from_secs(120);

/// Where the app reads its list on the device: its external files directory, which adb writes
/// without root.
fn device_directory(application_id: &ApplicationId) -> String {
    format!("/sdcard/Android/data/{application_id}/files")
}

#[derive(Clone, Copy)]
pub(super) enum Sync {
    Explicit,
    Automatic,
}

impl Sync {
    fn preserves(self, present: &[u8]) -> bool {
        matches!(self, Self::Automatic) && present.starts_with(b"# Managed by Mimux for Android.\n")
    }
}

/// Writes the list onto the device at `serial`, printing each line of the server's report.
pub(super) async fn write(
    root: &Path,
    serial: &AdbSerial,
    application_id: &ApplicationId,
    sync: Sync,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let present = directory.path().join("present.toml");
    let written = directory.path().join(FILE_NAME);
    let device_directory = device_directory(application_id);
    let device_path = format!("{device_directory}/{FILE_NAME}");
    let has_present = adb::file_exists(serial, &device_path).await?;
    if has_present {
        adb::pull(serial, &device_path, &present).await?;
        if sync.preserves(&std::fs::read(&present)?) {
            println!("Android app: {serial}: keeping the list saved on the phone");
            return Ok(());
        }
    }
    let server = super::server::executable(root)?;
    let mut command = tokio::process::Command::new(&server);
    command
        .current_dir(root)
        .arg("phone-computers")
        .arg("--output")
        .arg(&written)
        .kill_on_drop(true);
    if has_present {
        command.arg("--present").arg(&present);
    }
    let output = tokio::time::timeout(SERVER_TIMEOUT, command.output())
        .await
        .with_context(|| {
            format!(
                "{} phone-computers did not finish within {}s",
                server.display(),
                SERVER_TIMEOUT.as_secs()
            )
        })?
        .with_context(|| format!("{} could not start", server.display()))?;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        println!("Android app: {serial}: {line}");
    }
    if !output.status.success() {
        bail!(
            "{} phone-computers failed: {}",
            server.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    adb::shell(serial, &["mkdir", "-p", &device_directory]).await?;
    adb::push(serial, &written, &device_path).await?;
    println!("Android app: {serial}: wrote {device_path}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_updates_preserve_even_an_empty_list_saved_on_the_phone() {
        let edited = b"# Managed by Mimux for Android.\ncomputers = []\n";
        assert!(Sync::Automatic.preserves(edited));
        assert!(!Sync::Explicit.preserves(edited));
        assert!(!Sync::Automatic.preserves(b"# Written from desk's Mimux configuration.\n"));
    }

    #[test]
    fn the_list_lives_in_the_apps_external_files_directory() {
        let application_id = ApplicationId::new("com.mimux.android".to_owned()).unwrap();

        assert_eq!(
            device_directory(&application_id),
            "/sdcard/Android/data/com.mimux.android/files"
        );
    }
}
