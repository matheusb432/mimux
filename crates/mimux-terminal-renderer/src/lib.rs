//! Toolkit-independent terminal rendering for mimux-gui.
//!
//! Fonts are discovered through fontconfig, measured and rasterized with `FreeType`,
//! and shaped with `harfrust`, reproducing Ghostty 1.4.0's font choices, cell
//! metrics, and glyph placement. Rasterized glyphs live in grayscale and color
//! atlases beside the [`sprite`]s the renderer draws itself: decorations, cursors, and
//! box-drawing, block, braille, and Powerline characters. [`cells`] turns a terminal
//! screen into per-cell backgrounds and glyph instances, [`images`] carries its kitty graphics
//! images, and [`opengl`] draws both with Ghostty's shaders through `glow`, using the entry
//! points of the caller's context. The
//! native font libraries are the system shared libraries that GTK already loads, so no
//! bundled copy exports symbols into the GTK process, and no GL library is linked.
//!
//! Font discovery, loading, shaping, cell building, and drawing exist only on Linux; the
//! pure layout rules compile everywhere.

pub mod atlas;
#[cfg(target_os = "linux")]
pub mod cells;
pub mod font;
pub mod glyph;
pub mod images;
mod key_hash;
pub mod metrics;
#[cfg(target_os = "linux")]
pub mod opengl;
#[cfg(target_os = "linux")]
pub mod shadertoy;
pub mod shape;
pub mod sprite;
