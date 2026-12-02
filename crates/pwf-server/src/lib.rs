//! The tasks module: pwf's server role, which mimux-server hosts beside its own services.

mod doctor;
mod module;
mod project_snapshots;
mod release;
mod server;
mod services;
mod state;
mod task_changes;
mod task_file_changes;

pub use module::{
    TasksModule, TasksModuleStart, TasksSettings, legacy_database_exists, legacy_database_path,
};
pub use pwf_infra::{
    database::legacy_import::{LegacyImport, LegacyImportError},
    project_store::delete_project_settings,
    record_kinds::{TasksApplied, TasksRecordKind, TasksRecordKinds},
};
pub use pwf_models::fleet::{Fleet, FleetError};
pub use release::ReleaseService;
pub use server::{SERVICE_NAMES, ServerLifecycle, ServerState, serve_alone};
pub use state::AppState;
