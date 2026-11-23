#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod frame_destination;
mod frame_traffic;
mod glass_strip;
mod held_shader_output;
