//! Port traits: the seams the application core talks through, implemented by
//! `infra` adapters at the composition root. Every port is cheap to clone,
//! thread-safe, and `'static` so process roots can move adapters across worker
//! boundaries.

mod artifact_store;
mod clock;
mod diff_review_reader;
mod diff_text_reader;
mod diff_viewer_client;
mod extension_filter_store;
mod file_system_client;
mod git_client;
mod html_renderer;
mod peer_checkouts;
mod project_catalogue;
mod project_client;
mod project_comparison_reader;
mod repository_preference_reader;
mod review_comment_reader;
mod text_editor_client;
mod user_settings;

pub use artifact_store::{ArtifactMeta, ArtifactRangeKey, ArtifactStore, PlacedArtifact};
pub use clock::Clock;
pub use diff_review_reader::DiffReviewReader;
pub use diff_text_reader::DiffTextReader;
pub use diff_viewer_client::{
    DiffRenderOutcome, DiffRenderRequest, DiffRenderResponse, DiffViewerClient,
};
pub use extension_filter_store::{ExtensionFilterReader, ExtensionFilterWriter};
pub use file_system_client::{
    FileSystemClient, FileSystemClientError, FileSystemClientErrorKind, FileSystemEntryKind,
};
pub use git_client::{
    GitBranchUpstreams, GitClient, GitCommitChanges, GitCommitReceipt, GitDiffFormat,
    GitDiffRequest, GitEffect, GitFileChange, GitFileChangeKind, GitLineChanges, GitPushReceipt,
    GitRepositoryState, GitStatusSnapshot, GitStatusUpstream, GitUpstreamTarget, GitWorkingTree,
    GitWorkingTreeSummary, GitWorktree, RemoteTipsFingerprint,
};
pub use html_renderer::{
    ArtifactCurrentReviewComment, ArtifactFileReview, ArtifactReview, ArtifactReviewComment,
    HtmlRenderer,
};
pub use peer_checkouts::{LfsCopy, PeerCheckouts, PeerProbeError, SharedPeerCheckouts};
#[cfg(any(test, feature = "testing"))]
pub use project_catalogue::InMemoryProjectCatalogue;
pub use project_catalogue::{
    NewCatalogueProject, ProjectCatalogue, ProjectCatalogueAccessError,
    RegisterCatalogueProjectError, SetCatalogueProjectStatusError, SharedProjectCatalogue,
};
pub use project_client::{
    ProjectCatalogueDataError, ProjectCatalogueUnavailableError, ProjectClient, ProjectClientError,
};
pub use project_comparison_reader::ProjectComparisonReader;
pub use repository_preference_reader::RepositoryPreferenceReader;
pub use review_comment_reader::ReviewCommentReader;
pub use text_editor_client::TextEditorClient;
pub use user_settings::{
    UserSettingsConfigurationError, UserSettingsEditConflict, UserSettingsEditError,
    UserSettingsEditOutcome, UserSettingsEditor, UserSettingsLoadError, UserSettingsReader,
    UserSettingsRecovery, UserSettingsRecoveryState,
};
