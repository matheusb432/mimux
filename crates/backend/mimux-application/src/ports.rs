//! External capabilities used by application feature slices.

pub mod app_db_store;
pub mod file_system;
pub mod project_client;
pub mod terminal_client;

pub use app_db_store::AppDbStore;
pub use file_system::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    FileSystemRoot, FileSystemRootError, OpenedPath,
};
pub use project_client::{ProjectClient, ProjectClientError};
pub use terminal_client::{
    TerminalClient, TerminalClientError, TerminalIo, TerminalSession, TerminalTarget,
};
