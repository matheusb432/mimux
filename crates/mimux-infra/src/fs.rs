#[cfg_attr(target_os = "linux", path = "fs/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "fs/portable.rs")]
mod platform;

pub use platform::LocalFileSystem;
