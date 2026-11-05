#[cfg_attr(target_os = "linux", path = "fs/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "fs/portable.rs")]
mod platform;
mod project_file_visibility;
mod project_upload;
mod upload_staging;

pub use platform::LocalFileSystem;
pub use project_file_visibility::GitIgnoreFileVisibility;
pub use upload_staging::UploadStagingDirectory;
