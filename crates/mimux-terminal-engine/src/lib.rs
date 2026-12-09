//! Mimux's terminal engine: VT parsing, terminal state, render snapshots, and input encoding.
//!
//! [`TerminalEngine`] wraps [libghostty-vt](https://libghostty.tip.ghostty.org/), Ghostty's
//! terminal emulation library, behind Mimux-owned types. The upstream C API is explicitly
//! unstable, so its types stay inside this crate and an upgrade changes only this crate.
//!
//! # Ownership and threads
//!
//! The engine is not thread-safe and is neither `Send` nor `Sync`: create it on the thread that
//! owns the terminal, feed it stream bytes and input there, and hand the renderer owned
//! [`RenderFrame`] values, which are `Send`. [`TerminalEngine::update_frame`] copies only the rows
//! that changed into a frame the caller keeps, and accumulates their damage until the renderer
//! clears it.
//!
//! # Build
//!
//! A vendored upstream `libghostty-vt` supplies the safe binding; see
//! `vendor/libghostty-vt/MIMUX-PATCH.md`. Its `-sys` crate carries a Mimux build script that
//! compiles the pinned Ghostty source offline; see `vendor/libghostty-vt-sys/MIMUX-PATCH.md` for
//! the pin, the fetch recipe, and upgrades.
//! The crate builds only on Linux and is empty elsewhere.
#![cfg(target_os = "linux")]

mod cell_link;
mod engine;
mod error;
mod events;
mod frame;
mod geometry;
mod image;
mod input;
mod keycodes;
mod render_hold;
mod search;
mod selection;
mod selection_gesture;

pub use engine::{EngineOptions, OutputBatch, TerminalDefaults, TerminalEngine};
pub use error::EngineError;
pub use events::{ClipboardDestination, ClipboardWrite, TerminalEvent};
pub use frame::{
    CellColor, CellStyle, CellWidth, CursorShape, FrameCell, FrameCursor, FrameDamage, FrameRow,
    RenderFrame, Rgb, StyleFlags, UnderlineStyle,
};
pub use geometry::{
    CellPixelSize, GridSize, Padding, ScreenPosition, SurfaceLayout, SurfacePoint, ViewportPosition,
};
pub use image::{FrameImages, ImageId, ImageLayer, ImagePixels, ImagePlacement};
pub use input::{
    FocusChange, Key, KeyAction, KeyInput, Modifiers, MouseAction, MouseButton, MouseInput,
    WheelTarget, codepoint_width,
};
pub use search::{SearchMatch, SearchQuery};
pub use selection::SelectionShape;
pub use selection_gesture::{SelectionAutoscroll, SelectionDrag, SelectionPress};
