#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod ask;
mod cli;
mod ghostty_picker;
mod passcode_prompt;
mod support;
