//! Font selection values and, on Linux, discovery, loading, and the font grid.

#[cfg(target_os = "linux")]
mod collection;
#[cfg(target_os = "linux")]
mod discovery;
#[cfg(target_os = "linux")]
mod embedded;
#[cfg(target_os = "linux")]
mod face;
#[cfg(target_os = "linux")]
mod ghostty_config;
#[cfg(target_os = "linux")]
mod grid;
mod scale;
#[cfg(target_os = "linux")]
mod strike_resize;

#[cfg(target_os = "linux")]
pub use collection::SizeAdjustment;
#[cfg(target_os = "linux")]
pub use discovery::{
    DiscoveredFace, DiscoveredFaces, DiscoveryError, FontDescriptor, FontDiscovery,
};
#[cfg(target_os = "linux")]
pub use embedded::EmbeddedFont;
#[cfg(target_os = "linux")]
pub use face::{FontLoadError, RasterError};
#[cfg(target_os = "linux")]
pub use grid::{
    AtlasKind, AtlasLimits, AtlasLimitsError, CodepointFont, CodepointRangeError, FallbackFamily,
    FontGrid, FontGridConfig, FontGridError, FontGridId, FontIndex, GlyphRenderOptions,
    RenderGlyphError, RenderedGlyph, StyleFonts, StyleSelection, ghostty_embedded_fallbacks,
};
pub use scale::{ContentScale, ContentScaleError};
use thiserror::Error;

/// A terminal text style that selects a font face.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum FontStyle {
    /// Regular weight, upright.
    #[default]
    Regular,
    /// Bold weight, upright.
    Bold,
    /// Regular weight, italic.
    Italic,
    /// Bold weight, italic.
    BoldItalic,
}

impl FontStyle {
    /// Every style in Ghostty's collection order.
    pub const ALL: [Self; 4] = [Self::Regular, Self::Bold, Self::Italic, Self::BoldItalic];

    /// The style for a cell's bold and italic attributes.
    #[must_use]
    pub fn from_attributes(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }

    /// Whether the style uses a bold face.
    #[must_use]
    pub fn is_bold(self) -> bool {
        matches!(self, Self::Bold | Self::BoldItalic)
    }

    /// Whether the style uses an italic face.
    #[must_use]
    pub fn is_italic(self) -> bool {
        matches!(self, Self::Italic | Self::BoldItalic)
    }

    #[cfg(target_os = "linux")]
    fn position(self) -> usize {
        match self {
            Self::Regular => 0,
            Self::Bold => 1,
            Self::Italic => 2,
            Self::BoldItalic => 3,
        }
    }
}

/// Whether a glyph renders as monochrome text or as a color emoji.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Presentation {
    /// Monochrome text drawn in the cell's foreground color.
    Text,
    /// Color glyph drawn with its own colors.
    Emoji,
}

/// A font size in points at a display resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSize {
    points: f32,
    horizontal_dpi: u16,
    vertical_dpi: u16,
}

/// The requested font size cannot be rendered.
#[derive(Clone, Copy, Debug, Error, PartialEq)]
pub enum FontSizeError {
    /// The point size is not a positive finite number.
    #[error("font size must be a positive number of points, got {0}")]
    Points(f32),
    /// A DPI is zero.
    #[error("display resolution must be positive, got {horizontal}x{vertical} DPI")]
    Resolution {
        /// Horizontal DPI.
        horizontal: u16,
        /// Vertical DPI.
        vertical: u16,
    },
}

impl FontSize {
    /// Ghostty's DPI when the platform reports none.
    pub const DEFAULT_DPI: u16 = 96;

    /// A size in points rendered at the given horizontal and vertical DPI.
    pub fn new(points: f32, horizontal_dpi: u16, vertical_dpi: u16) -> Result<Self, FontSizeError> {
        if !points.is_finite() || points <= 0.0 {
            return Err(FontSizeError::Points(points));
        }
        if horizontal_dpi == 0 || vertical_dpi == 0 {
            return Err(FontSizeError::Resolution {
                horizontal: horizontal_dpi,
                vertical: vertical_dpi,
            });
        }
        Ok(Self {
            points,
            horizontal_dpi,
            vertical_dpi,
        })
    }

    /// Size in points.
    #[must_use]
    pub fn points(self) -> f32 {
        self.points
    }

    /// Horizontal DPI.
    #[must_use]
    pub fn horizontal_dpi(self) -> u16 {
        self.horizontal_dpi
    }

    /// Vertical DPI.
    #[must_use]
    pub fn vertical_dpi(self) -> u16 {
        self.vertical_dpi
    }

    /// The same resolution with the point size multiplied by `factor`; non-positive
    /// or non-finite factors keep the size.
    #[must_use]
    pub fn scaled(self, factor: f64) -> Self {
        #[allow(clippy::cast_possible_truncation)]
        let points = (f64::from(self.points) * factor) as f32;
        Self::new(points, self.horizontal_dpi, self.vertical_dpi).unwrap_or(self)
    }
}

/// `FreeType` hinting and antialiasing switches, matching Ghostty's `freetype-load-flags`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct FreetypeLoadFlags {
    /// Enables hinting.
    pub hinting: bool,
    /// Always uses the auto-hinter.
    pub force_autohint: bool,
    /// Renders one-bit monochrome glyphs.
    pub monochrome: bool,
    /// Allows the auto-hinter.
    pub autohint: bool,
    /// Uses light hinting.
    pub light: bool,
}

impl Default for FreetypeLoadFlags {
    fn default() -> Self {
        Self {
            hinting: true,
            force_autohint: false,
            monochrome: false,
            autohint: true,
            light: true,
        }
    }
}

/// Which missing styles Ghostty may synthesize from the regular face.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SyntheticStyles {
    /// Embolden the regular face for bold.
    pub bold: bool,
    /// Slant the regular face for italic.
    pub italic: bool,
    /// Embolden and slant for bold italic.
    pub bold_italic: bool,
}

impl Default for SyntheticStyles {
    fn default() -> Self {
        Self {
            bold: true,
            italic: true,
            bold_italic: true,
        }
    }
}

/// A variable font axis setting such as `wght=700`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontVariation {
    /// Axis tag.
    pub axis: [u8; 4],
    /// Axis value in design units.
    pub value: f32,
}
