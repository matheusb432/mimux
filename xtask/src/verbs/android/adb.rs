//! The adb commands the update runs, each bounded, and what it reads from their output.

use std::{fmt, path::Path, process::Output, time::Duration};

use anyhow::{Context as _, Result, bail};

use super::version::{Version, VersionCode};

pub(super) const PROGRAM: &str = "adb";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Bounds an install, which copies the APK to the device and has it verify the APK.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AdbSerial(String);

impl AdbSerial {
    /// The serial as `adb devices` lists it, which holds no whitespace.
    pub(super) fn new(serial: String) -> Result<Self> {
        if serial.is_empty() || serial.contains(char::is_whitespace) {
            bail!("{serial:?} is not an adb serial");
        }
        Ok(Self(serial))
    }
}

impl AsRef<str> for AdbSerial {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AdbSerial {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An Android package name, such as `com.mimux.android`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ApplicationId(String);

impl ApplicationId {
    pub(super) fn new(id: String) -> Result<Self> {
        let valid = !id.is_empty()
            && id.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '_')
            });
        if !valid {
            bail!("{id:?} is not an Android application ID");
        }
        Ok(Self(id))
    }
}

impl fmt::Display for ApplicationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One line of `adb devices -l`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AdbDevice {
    pub(super) serial: AdbSerial,
    online: bool,
    connection: AdbConnection,
}

#[derive(Debug, PartialEq, Eq)]
enum AdbConnection {
    Usb,
    /// An emulator, or a device over wireless adb.
    Other,
}

impl AdbDevice {
    fn from_devices_line(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let serial = AdbSerial(fields.next()?.to_owned());
        let state = fields.next()?;
        let connection = if fields.any(|field| field.starts_with("usb:")) {
            AdbConnection::Usb
        } else {
            AdbConnection::Other
        };
        Some(Self {
            serial,
            online: state == "device",
            connection,
        })
    }

    pub(super) fn is_usb_phone(&self) -> bool {
        self.online && self.connection == AdbConnection::Usb
    }
}

fn devices_from_listing(listing: &str) -> Vec<AdbDevice> {
    listing
        .lines()
        .skip_while(|line| !line.starts_with("List of devices attached"))
        .skip(1)
        .filter_map(AdbDevice::from_devices_line)
        .collect()
}

fn version_from_package_dump(dump: &str) -> Result<Version> {
    let field = |prefix: &str| {
        dump.lines()
            .find_map(|line| line.trim().strip_prefix(prefix))
    };
    let code = field("versionCode=")
        .and_then(|value| value.split_whitespace().next())
        .context("the installed app has no version code")?;
    Ok(Version {
        version_code: VersionCode::try_from(code.parse::<u32>()?)?,
        version_name: field("versionName=").unwrap_or_default().to_owned(),
    })
}

/// Whether `dumpsys activity services` lists the app's relay service as a foreground service.
fn relay_in_foreground_from_services_dump(dump: &str, application_id: &ApplicationId) -> bool {
    let record = format!("{application_id}/.RelayService}}");
    let mut in_relay_record = false;
    for line in dump.lines().map(str::trim) {
        if line.starts_with("* ServiceRecord{") {
            in_relay_record = line.ends_with(&record);
        } else if in_relay_record && line.starts_with("isForeground=true") {
            return true;
        }
    }
    false
}

pub(super) async fn devices() -> Result<Vec<AdbDevice>> {
    let output = checked(&["devices", "-l"]).await?;
    Ok(devices_from_listing(&output))
}

pub(super) async fn has_package(
    serial: &AdbSerial,
    application_id: &ApplicationId,
) -> Result<bool> {
    let output = run(&[
        "-s",
        serial.as_ref(),
        "shell",
        "pm",
        "path",
        &application_id.to_string(),
    ])
    .await?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.starts_with("package:")))
}

pub(super) async fn installed_version(
    serial: &AdbSerial,
    application_id: &ApplicationId,
) -> Result<Version> {
    let dump = shell(serial, &["dumpsys", "package", &application_id.to_string()]).await?;
    version_from_package_dump(&dump)
        .with_context(|| format!("reading {application_id} on {serial}"))
}

pub(super) async fn relay_in_foreground(
    serial: &AdbSerial,
    application_id: &ApplicationId,
) -> Result<bool> {
    let dump = shell(
        serial,
        &[
            "dumpsys",
            "activity",
            "services",
            &application_id.to_string(),
        ],
    )
    .await?;
    Ok(relay_in_foreground_from_services_dump(
        &dump,
        application_id,
    ))
}

/// Whether `path` exists on the device, as its shell's `test -e` says.
pub(super) async fn file_exists(serial: &AdbSerial, path: &str) -> Result<bool> {
    let output = run(&["-s", serial.as_ref(), "shell", "test", "-e", path]).await?;
    Ok(output.status.success())
}

pub(super) async fn pull(serial: &AdbSerial, device_path: &str, local_path: &Path) -> Result<()> {
    checked(&[
        "-s",
        serial.as_ref(),
        "pull",
        device_path,
        &local_path.to_string_lossy(),
    ])
    .await?;
    Ok(())
}

pub(super) async fn push(serial: &AdbSerial, local_path: &Path, device_path: &str) -> Result<()> {
    checked(&[
        "-s",
        serial.as_ref(),
        "push",
        &local_path.to_string_lossy(),
        device_path,
    ])
    .await?;
    Ok(())
}

pub(super) async fn shell(serial: &AdbSerial, command: &[&str]) -> Result<String> {
    let mut arguments = vec!["-s", serial.as_ref(), "shell"];
    arguments.extend_from_slice(command);
    checked(&arguments).await
}

/// Installs the APK at `apk` over the app on the device, keeping the app's data.
pub(super) async fn install(serial: &AdbSerial, apk: &Path) -> Result<()> {
    checked_within(
        INSTALL_TIMEOUT,
        &[
            "-s",
            serial.as_ref(),
            "install",
            "-r",
            &apk.to_string_lossy(),
        ],
    )
    .await?;
    Ok(())
}

async fn checked(arguments: &[&str]) -> Result<String> {
    checked_within(COMMAND_TIMEOUT, arguments).await
}

async fn checked_within(timeout: Duration, arguments: &[&str]) -> Result<String> {
    let output = run_within(timeout, arguments).await?;
    if !output.status.success() {
        bail!(
            "{PROGRAM} {} failed: {}{}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn run(arguments: &[&str]) -> Result<Output> {
    run_within(COMMAND_TIMEOUT, arguments).await
}

async fn run_within(timeout: Duration, arguments: &[&str]) -> Result<Output> {
    tokio::time::timeout(
        timeout,
        tokio::process::Command::new(PROGRAM)
            .args(arguments)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .with_context(|| {
        format!(
            "{PROGRAM} {} did not finish within {}s",
            arguments.join(" "),
            timeout.as_secs()
        )
    })?
    .with_context(|| format!("{PROGRAM} could not start"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application_id() -> ApplicationId {
        ApplicationId::new("com.mimux.android".to_owned()).unwrap()
    }

    #[test]
    fn only_an_online_device_over_usb_is_a_phone() {
        let listing = "\
* daemon started successfully
List of devices attached
0123456789abcdef       device usb:1-1.4 product:demo_phone model:Demo_Phone device:demo transport_id:8
emulator-5554          device product:sdk_gphone_x86 model:Android_SDK_built_for_x86 device:generic_x86 transport_id:1
192.0.2.20:5555        device product:spare_phone model:Spare_Phone device:spare transport_id:3
R58M123ABC             unauthorized usb:1-2 transport_id:4

";
        let phones = devices_from_listing(listing)
            .into_iter()
            .filter(AdbDevice::is_usb_phone)
            .map(|device| device.serial.to_string())
            .collect::<Vec<_>>();

        assert_eq!(phones, ["0123456789abcdef"]);
    }

    #[test]
    fn an_empty_listing_has_no_devices() {
        assert_eq!(devices_from_listing("List of devices attached\n\n"), []);
    }

    #[test]
    fn the_installed_version_comes_from_the_package_dump() {
        let dump = "\
Packages:
  Package [com.mimux.android] (f3a1c2):
    versionCode=1 minSdk=27 targetSdk=37
    versionName=0.1.0+0123456789ab
    splits=[base]
";

        assert_eq!(
            version_from_package_dump(dump).unwrap(),
            Version {
                version_name: "0.1.0+0123456789ab".to_owned(),
                version_code: VersionCode::try_from(1).unwrap(),
            }
        );
    }

    #[test]
    fn the_relay_runs_only_while_its_own_record_is_in_the_foreground() {
        let foreground = "\
ACTIVITY MANAGER SERVICES (dumpsys activity services)
  User 0 active services:
  * ServiceRecord{f90eb53 u0 com.mimux.android/.RelayService}
    intent={cmp=com.mimux.android/.RelayService}
    isForeground=true foregroundId=1
";
        let other_service_in_foreground = "\
  * ServiceRecord{f90eb53 u0 com.mimux.android/.RelayService}
    isForeground=false foregroundId=0
  * ServiceRecord{a1b2c3d u0 com.mimux.android/.OtherService}
    isForeground=true foregroundId=2
";

        assert!(relay_in_foreground_from_services_dump(
            foreground,
            &application_id()
        ));
        assert!(!relay_in_foreground_from_services_dump(
            other_service_in_foreground,
            &application_id()
        ));
        assert!(!relay_in_foreground_from_services_dump(
            "  (nothing)\n",
            &application_id()
        ));
    }
}
