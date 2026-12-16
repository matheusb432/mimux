//! Mimux's Android app: its Slint screens, their state, and, on Android, the process root that
//! shows them.

// Only turns on image decoders, as the dependency's comment in Cargo.toml explains.
#[cfg(not(target_os = "android"))]
use i_slint_core as _;

// Clippy holds Slint's generated code to Slint's own conventions, not this workspace's lints.
#[allow(clippy::all, clippy::pedantic, clippy::restriction)]
mod screens {
    slint::include_modules!();
}

mod boot_clock;
mod computer_list;
mod editor;
mod home;
mod language;
mod phone_network;
mod probe;
mod relay;
mod theme;
mod tracker;
mod update;
mod watch;

#[cfg(target_os = "android")]
mod android;

pub use boot_clock::BootInstant;
pub use computer_list::{ComputerListFile, LoadComputerListError};
pub use home::{Computer, ComputerState, HomeState, PhoneNetwork, TimeOfDay};
pub use language::Language;
pub use phone_network::{ReadPhoneNetworksError, read_phone_networks};
pub use probe::{PROBE_PORT, PROBE_TIMEOUT, Reach, probe};
pub use relay::{
    CERTIFICATE_DIRECTORY_NAME, LISTEN_ADDRESS_CHECK_INTERVAL, PAGE_REFRESH_INTERVAL,
    PageOriginRule, RELAY_PORT, Relay, RelaySettings, RelayStatus, SESSION_LIFETIME_MAX,
    SESSION_SILENCE_MAX, SESSIONS_MAX, WAKE_REQUEST_WINDOW, WAKE_REQUESTS_MAX, WallClock,
    tailnet_address,
};
pub use screens::{
    AppWindow, ComputerKind, RelayState, RelayView, Screen, Theme, ThemeColors, ThemeName,
    ThemeSetting, UpdateState, UpdateView,
};
pub use theme::{LoadThemeSettingError, ThemeSettingFile};
pub use tracker::{
    ComputerTracker, PROBE_INTERVAL_IDLE, ProbeRequest, WAKE_CHECK_INTERVAL, WAKE_WAIT_MAX,
    WakeDecision,
};
pub use update::{
    AppUpdate, InstallOutcome, InstallStart, InstalledBuild, UPDATE_CHECK_INTERVAL,
    UPDATE_CHECK_RESUME_GAP, UPDATE_REQUEST_TIMEOUT, UpdateCheckSchedule, UpdateOffer,
    UpdatePortError, UpdatePorts, UpdateStatus, built_abi,
};
pub use watch::{ComputerWatch, PhonePorts, WATCH_READ_GAP_MAX, WakeOutcome, WatchPorts};

/// The tag of the app's lines in Android's log.
pub const LOG_TAG: &str = "mimux";

/// The line the app logs once it has drawn its first frame.
pub const FIRST_FRAME_LOG_LINE: &str = "first frame drawn";
