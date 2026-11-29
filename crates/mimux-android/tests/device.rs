//! Checks on an attached device or emulator with the app installed, which `just android check`
//! runs. UI automation sees Slint's window as one opaque view, so they read the app's log and the
//! device's screenshots.

use std::{
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, bail};
use mimux_android::{AppWindow, FIRST_FRAME_LOG_LINE, LOG_TAG, Theme, ThemeSetting};
use slint::{Color, ComponentHandle as _, Rgb8Pixel};

use crate::support::Frame;

/// The framework class the manifest starts, which runs the library's `android_main`.
const ACTIVITY: &str = "android.app.NativeActivity";
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(30);
const HOME_SCREEN_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// The percentage of the screen's lower band that the home screen leaves its background.
const HOME_BACKGROUND_PERCENT_MIN: usize = 75;
/// How far a device's pixel may stray from the background's colours in each channel.
const BACKGROUND_TOLERANCE: u8 = 3;
const THEMES: [(ThemeSetting, &str); 5] = [
    (ThemeSetting::Mimux, "Mimux"),
    (ThemeSetting::Clay, "Clay"),
    (ThemeSetting::Paper, "Paper"),
    (ThemeSetting::Nocturne, "Nocturne"),
    (ThemeSetting::Fjord, "Fjord"),
];

/// The device and app the recipe names, and where it wants the screenshot.
struct Check {
    serial: String,
    application_id: String,
    screenshot: PathBuf,
}

impl Check {
    fn from_environment() -> anyhow::Result<Self> {
        let variable = |name: &str| std::env::var(name).with_context(|| format!("{name} is unset"));
        Ok(Self {
            serial: variable("MIMUX_ANDROID_SERIAL")?,
            application_id: variable("MIMUX_ANDROID_APPLICATION_ID")?,
            screenshot: variable("MIMUX_ANDROID_SCREENSHOT")?.into(),
        })
    }

    fn adb(&self, arguments: &[&str]) -> anyhow::Result<Vec<u8>> {
        let output = Command::new("adb")
            .arg("-s")
            .arg(&self.serial)
            .args(arguments)
            .output()
            .context("running adb")?;
        if !output.status.success() {
            bail!(
                "adb {} failed: {}",
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(output.stdout)
    }

    fn shell(&self, arguments: &[&str]) -> anyhow::Result<String> {
        let output = self.adb(&[&["shell"], arguments].concat())?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    fn screenshot(&self) -> anyhow::Result<Frame> {
        Frame::from_png(&self.adb(&["exec-out", "screencap", "-p"])?)
    }
}

/// Waits up to `timeout` for `attempt` to return a value.
fn poll<T>(
    timeout: Duration,
    mut attempt: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<Option<T>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = attempt()? {
            return Ok(Some(value));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// The two colours each theme's background runs between below its top, by the theme's name.
fn theme_backgrounds() -> anyhow::Result<Vec<(&'static str, Rgb8Pixel, Rgb8Pixel)>> {
    i_slint_backend_testing::init_no_event_loop();
    let window = AppWindow::new()?;
    let theme = window.global::<Theme>();
    let pixel = |colour: Color| Rgb8Pixel::new(colour.red(), colour.green(), colour.blue());
    Ok(THEMES
        .into_iter()
        .map(|(setting, name)| {
            theme.set_setting(setting);
            let colours = theme.get_colors();
            (name, pixel(colours.bg), pixel(colours.bg2))
        })
        .collect())
}

/// The theme whose background covers the most of the screen's lower band, below the cards of a
/// device's few computers and above any navigation bar, and how much of it.
fn closest_theme(
    frame: &Frame,
    backgrounds: &[(&'static str, Rgb8Pixel, Rgb8Pixel)],
) -> (&'static str, usize) {
    let height = frame.height();
    backgrounds
        .iter()
        .map(|(name, bg, bg2)| {
            let rows = height * 6 / 10..height * 85 / 100;
            (
                *name,
                frame.percent_between(*bg, *bg2, BACKGROUND_TOLERANCE, rows),
            )
        })
        .max_by_key(|(_, percent)| *percent)
        .unwrap_or(("no theme", 0))
}

#[test]
#[ignore = "needs a device with the app installed; `just android check` runs it"]
fn the_installed_app_starts_on_its_home_screen() {
    let check = Check::from_environment().unwrap();
    let backgrounds = theme_backgrounds().unwrap();
    let application_id = check.application_id.as_str();

    check
        .shell(&["input", "keyevent", "KEYCODE_WAKEUP"])
        .unwrap();
    check.shell(&["am", "force-stop", application_id]).unwrap();
    let component = format!("{application_id}/{ACTIVITY}");
    let started = check
        .shell(&["am", "start", "-W", "-n", &component])
        .unwrap();
    assert!(
        started.contains("Status: ok"),
        "the app did not start: {started}"
    );
    let process = check.shell(&["pidof", application_id]).unwrap();
    let process = process.trim();
    assert!(
        !process.is_empty(),
        "the app is not running after it started"
    );

    let first_frame = poll(FIRST_FRAME_TIMEOUT, || {
        let log = check.shell(&[
            "logcat",
            "-d",
            "--pid",
            process,
            "-s",
            &format!("{LOG_TAG}:I"),
        ])?;
        Ok(log.contains(FIRST_FRAME_LOG_LINE).then_some(()))
    })
    .unwrap();
    assert!(
        first_frame.is_some(),
        "the app logged no first frame within {FIRST_FRAME_TIMEOUT:?}"
    );

    let mut last_screenshot = None;
    let home = poll(HOME_SCREEN_TIMEOUT, || {
        let frame = check.screenshot()?;
        let (theme, percent) = closest_theme(&frame, &backgrounds);
        last_screenshot = Some((frame, theme, percent));
        Ok((percent >= HOME_BACKGROUND_PERCENT_MIN).then_some(()))
    })
    .unwrap();
    let (screenshot, theme, percent) = last_screenshot.unwrap();
    screenshot.write_png(&check.screenshot).unwrap();
    assert!(
        home.is_some(),
        "the screen's lower band is at most {percent}% a theme's home background, {theme}'s, below {HOME_BACKGROUND_PERCENT_MIN}%; see {}",
        check.screenshot.display()
    );
    println!("the home screen shows in {theme}, {percent}% of its lower band the background");

    let activities = check.shell(&["dumpsys", "activity", "activities"]).unwrap();
    let resumed = activities
        .lines()
        .find(|line| line.contains("mResumedActivity"))
        .unwrap_or_default();
    assert!(
        resumed.contains(&format!("{application_id}/")),
        "the app is not in front: {resumed}"
    );
}
