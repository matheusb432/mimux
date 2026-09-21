//! Generated-client adapters for managed-project operations.

mod create_project;
mod delete_project;
mod disable_project;
mod enable_project;
mod list_directory;
mod project_mutation;
pub(crate) mod query;
mod set_project_appearance;
mod update_project;

pub(crate) use create_project::{CreateProject, use_create_project};
pub(crate) use delete_project::use_delete_project;
pub(crate) use disable_project::use_disable_project;
pub(crate) use enable_project::use_enable_project;
pub(crate) use list_directory::{ProjectDirectory, list_project_directory};
pub(crate) use set_project_appearance::{SetProjectAppearance, use_set_project_appearance};
pub(crate) use update_project::{UpdateProject, unacknowledged_warnings, use_update_project};
