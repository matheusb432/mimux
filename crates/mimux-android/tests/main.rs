//! Tests on Linux, which build the screens with no windowing backend: the testing backend finds
//! their elements, and Slint's software renderer draws them into memory. Each test installs
//! Slint's platform for its own process, as Nextest runs every test in a process of its own.

#![cfg(not(target_os = "android"))]

mod computer_list_file;
mod device;
mod probe;
mod relay;
mod relay_page;
mod relay_web_transport;
mod render;
mod screens;
mod support;
mod theme_file;
