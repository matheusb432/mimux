#[cfg_attr(target_os = "linux", path = "ops/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "ops/portable.rs")]
mod platform;

#[cfg(target_os = "linux")]
pub use platform::{
    StatusReport, is_mimux_server, listeners_on_port, read_live_pid, resolve_port, run_down,
    run_status, run_up,
};
#[cfg(not(target_os = "linux"))]
pub use platform::{resolve_port, run_down, run_status, run_up};
