//! External capabilities used by application feature slices.

pub mod app_db;
pub mod autostart_manager;
pub mod file_system;
pub mod file_upload_store;
pub mod mux_client;
pub mod project_file_visibility;
pub mod push_gateway;
pub mod terminal_activity_client;
pub mod terminal_client;

pub use autostart_manager::{AutostartManager, AutostartManagerError};
pub use file_system::{
    BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
    FileSystemErrorKind, FileSystemProbe, OpenedPath,
};
pub use file_upload_store::{FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind};
pub use mux_client::{MuxClient, MuxClientError};
pub use project_file_visibility::ProjectFileVisibility;
pub use push_gateway::{PushGateway, PushGatewayError};
pub use terminal_client::{
    TerminalClient, TerminalClientError, TerminalIo, TerminalSession, TerminalTarget,
    TerminalWorkingDirectory, TerminalWorkingDirectoryError,
};
