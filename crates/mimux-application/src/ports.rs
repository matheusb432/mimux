//! External capabilities used by application feature slices.

pub mod autostart_manager;
pub mod file_system;
pub mod file_upload_store;
pub mod mux_client;
pub mod terminal_client;

pub use autostart_manager::{AutostartManager, AutostartManagerError};
pub use file_system::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind, OpenedPath,
};
pub use file_upload_store::{FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind};
pub use mux_client::{MuxClient, MuxClientError};
pub use terminal_client::{
    TerminalClient, TerminalClientError, TerminalIo, TerminalSession, TerminalTarget,
    TerminalWorkingDirectory, TerminalWorkingDirectoryError,
};
