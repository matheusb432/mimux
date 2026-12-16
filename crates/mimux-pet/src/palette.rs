//! Shared colors for the menus and usage widget.

use crate::{canvas::Rgba, paint};

/// A block's face, where its content sits.
pub const FACE: Rgba = Rgba::rgb(0x2b, 0x22, 0x20);
/// A block's shaded far side and base, and the darkest wells.
pub const SIDE: Rgba = Rgba::rgb(0x19, 0x13, 0x12);
/// The lit top edge of a block, raised keys, and empty meter cells.
pub const LIP: Rgba = Rgba::rgb(0x3d, 0x30, 0x2c);
/// Insets sunk into the face: rails, previews, fields, and rules.
pub const WELL: Rgba = Rgba::rgb(0x21, 0x1a, 0x18);
pub const INK: Rgba = Rgba::rgb(0xf6, 0xeb, 0xe4);
/// Labels, secondary text, and durations.
pub const MUTED: Rgba = Rgba::rgb(0xb2, 0x9d, 0x94);
/// Hints, disabled text, and cold caches.
pub const FAINT: Rgba = Rgba::rgb(0x7d, 0x6a, 0x63);
pub const ACCENT: Rgba = Rgba::rgb(0xd7, 0x77, 0x57);
/// Nearly spent usage and errors.
pub const ALERT: Rgba = Rgba::rgb(0xff, 0x6a, 0x8e);
/// A session done since the user last looked, matching Mimo's done badge.
pub const DONE: Rgba = paint::DONE_BADGE;
