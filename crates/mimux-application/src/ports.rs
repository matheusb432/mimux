//! External capabilities used by application feature slices.

pub mod agent_client;
pub mod app_db;
pub mod autostart_manager;
pub mod build_delivery_boxes;
pub mod claude_usage_client;
pub mod file_name_indexes;
pub mod file_system;
pub mod file_upload_store;
pub mod git_projects;
pub mod idle_suspend_inhibitor;
pub mod local_app_sockets;
pub mod local_app_starter;
pub mod local_networks;
pub mod phone_card_publisher;
pub mod power_events;
pub mod project_file_visibility;
pub mod project_module_rows;
pub mod push_gateway;
pub mod remote_host_client;
pub mod resource_reader;
pub mod sleep_inhibitor;
pub mod task_tracker;
pub mod terminal_activity_client;
pub mod terminal_client;
pub mod terminal_pane_client;
pub mod traffic_reader;
pub mod upload_staging;
pub mod wake_packet_sender;

pub use agent_client::{AgentInputClient, RemoteAgentAnswerError, RemoteAgentClient};
pub use autostart_manager::{AutostartManager, AutostartManagerError};
pub use build_delivery_boxes::{
    DeliverySource, DeliveryTargetError, DeliveryTargets, InstallBuild, InstallError,
};
pub use claude_usage_client::{ClaudeUsageClient, ClaudeUsageFailure, ClaudeUsageFetchError};
pub use file_name_indexes::{FileListingBounds, FileNameIndexSnapshot, FileNameIndexes};
pub use file_system::{
    BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
    FileSystemErrorKind, FileSystemProbe, OpenedPath,
};
pub use file_upload_store::{FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind};
pub use git_projects::GitProjects;
pub use idle_suspend_inhibitor::IdleSuspendInhibitor;
pub use local_app_sockets::{AppSocketError, LocalAppSockets};
pub use local_app_starter::{AppStartError, LocalAppStarter};
pub use local_networks::{LocalNetworkReader, LocalNetworksError};
pub use phone_card_publisher::{
    PHONE_CARD_START_REQUESTS, PhoneCardAttempts, PhoneCardPublishError, PhoneCardPublisher,
};
pub use power_events::{PowerEvent, PowerEventSource, PowerEvents, PowerEventsError};
pub use project_file_visibility::ProjectFileVisibility;
pub use project_module_rows::ProjectModuleRows;
pub use push_gateway::{PushGateway, PushGatewayError};
pub use remote_host_client::{
    RemoteHostClient, RemoteHostCommandError, RemoteHostUnreachable, RemoteProjectUploadError,
    RemoteScratchSessionError, RemoteTerminalClient,
};
pub use resource_reader::{ResourceReadError, ResourceReader};
pub use sleep_inhibitor::{SleepInhibitor, SleepInhibitorError};
pub use task_tracker::{TaskTracker, TaskTrackerError, TrackedTaskSummary};
pub use terminal_client::{
    TerminalClient, TerminalClientError, TerminalCompanionControl, TerminalInput,
    TerminalInputFrame, TerminalIo, TerminalOutputReader, TerminalRead, TerminalReader,
    TerminalSession, TerminalTarget, TerminalVisibilityControl, TerminalWorkingDirectory,
    TerminalWorkingDirectoryError,
};
pub use terminal_pane_client::TerminalPaneClient;
pub use traffic_reader::TrafficReader;
pub use upload_staging::{UploadStaging, UploadStagingError};
pub use wake_packet_sender::{WakePacketSendError, WakePacketSender};
