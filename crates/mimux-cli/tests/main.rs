#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod ask;
mod cli;
mod passcode_prompt;
mod settings_picker;
mod support;
mod tmux;
mod update;
