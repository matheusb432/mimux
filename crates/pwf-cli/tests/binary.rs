#![cfg(test)]

//! Exercises public CLI contracts through the release `pwf` binary.

#[path = "binary/errors.rs"]
mod errors;
#[path = "binary/notes.rs"]
mod notes;
#[path = "binary/project_edit.rs"]
mod project_edit;
#[path = "binary/project_registry.rs"]
mod project_registry;
#[path = "binary/project_rename.rs"]
mod project_rename;
#[path = "binary/scope.rs"]
mod scope;
#[path = "binary/server.rs"]
mod server;
#[path = "binary/session_confirmation.rs"]
mod session_confirmation;
#[path = "binary/session_dispatch.rs"]
mod session_dispatch;
#[path = "binary/session_options.rs"]
mod session_options;
#[allow(dead_code, unused_imports)]
#[path = "support/mod.rs"]
mod support;
#[path = "binary/task.rs"]
mod task;
#[path = "binary/task_add_output.rs"]
mod task_add_output;
#[path = "binary/task_batch_query.rs"]
mod task_batch_query;
#[path = "binary/task_groups.rs"]
mod task_groups;
#[cfg(unix)]
#[path = "binary/task_land.rs"]
mod task_land;
#[path = "binary/tui.rs"]
mod tui;
