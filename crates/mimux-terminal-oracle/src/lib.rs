//! A screenshot oracle for Mimux's native terminal renderer.
//!
//! The harness renders invented VT fixtures in Ghostty 1.4.0 and through
//! [`mimux_terminal_engine`] and [`offscreen::render_offscreen`], then compares the pixels.
//! [`fixture::Manifest`] loads the fixtures; [`appearance`] writes the configuration both
//! renderers read; [`ghostty`] captures Ghostty's surface through a [`window::TerminalWindow`]
//! on a private X display; [`compare`] measures differences against a tolerance.
//! [`bench`] measures terminal windows' throughput, startup, idle CPU, input latency, and frame
//! time, observing frames through [`display_events`] on the private X display or through
//! [`gnome_session`] in a private headless GNOME Shell on the box's GPU, and runs them for
//! Ghostty and for [`mimux`]'s development terminal window back to back.
//!
//! # Fixture streams
//!
//! A `<name>.vt` file holds the bytes a program writes, in UTF-8 text with these escapes:
//! `\e` (ESC), `\a` (BEL), `\r`, `\n`, `\t`, `\\`, `\xHH` for one byte, and `\u{H…}` for one
//! character. Line breaks in the file only lay out the source and are not part of the stream,
//! so every terminal line ends with an explicit `\r\n`.
//!
//! Images are premultiplied RGBA with rows from top to bottom, which is what both an X11 ARGB
//! window and a GL framebuffer with premultiplied blending hold.
#![cfg(target_os = "linux")]

pub mod appearance;
pub mod bench;
pub mod compare;
pub mod display_events;
pub mod fixture;
pub mod ghostty;
pub mod gnome_session;
pub mod image;
pub mod mimux;
pub mod offscreen;
pub mod report;
pub mod stream;
pub mod window;
