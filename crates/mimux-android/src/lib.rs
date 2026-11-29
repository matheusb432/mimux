//! Mimux's Android app: its Slint screens, their state, and, on Android, the process root that
//! shows them.

// Clippy holds Slint's generated code to Slint's own conventions, not this workspace's lints.
#[allow(clippy::all, clippy::pedantic, clippy::restriction)]
mod screens {
    slint::include_modules!();
}

mod home;
mod language;
mod theme;

#[cfg(target_os = "android")]
mod android;

pub use home::{
    Computer, ComputerName, ComputerState, HomeState, PhoneNetwork, TimeOfDay,
    WAKE_DURATION_TYPICAL,
};
pub use language::Language;
pub use screens::{AppWindow, ComputerKind, Screen, Theme, ThemeColors, ThemeName, ThemeSetting};
pub use theme::{LoadThemeSettingError, ThemeSettingFile};

/// The tag of the app's lines in Android's log.
pub const LOG_TAG: &str = "mimux";

/// The line the app logs once it has drawn its first frame.
pub const FIRST_FRAME_LOG_LINE: &str = "first frame drawn";
