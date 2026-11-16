#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod cell_link;
mod engine;
mod images;
mod input;
