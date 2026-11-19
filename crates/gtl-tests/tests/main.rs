//! Integration tests that drive gtl's CLI and client against the git module, served on gtl's local
//! socket as mimux-server serves it.

mod common;
mod support {
    pub mod cli_fixture;
}

mod confirmation;
mod diff;
mod diff_commit_target;
mod diff_patch;
mod diff_remote;
mod diff_settings;
mod diff_tui;
mod project_add;
mod project_scope;
mod project_settings;
mod project_status;
mod prompt;
mod push;
mod row_sessions;
mod server_ctl;
mod server_error;
mod terminal_pages;
mod worktree_status;
