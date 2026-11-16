//! The configuration that decides cell colors, cursor drawing, and blending.

use mimux_models::ghostty::config::{
    BackgroundOpacity, GhosttyConfig, TerminalColor, WindowPaddingColor,
};

/// How the renderer blends translucent glyphs and backgrounds (Ghostty's `alpha-blending`).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum AlphaBlending {
    /// Blends gamma-encoded colors.
    Native,
    /// Blends linear colors.
    Linear,
    /// Blends linear colors and corrects text weight to look like native blending; Ghostty's
    /// Linux default.
    #[default]
    LinearCorrected,
}

impl AlphaBlending {
    pub(crate) fn is_linear(self) -> bool {
        matches!(self, Self::Linear | Self::LinearCorrected)
    }
}

/// What fills the padding around the grid (Ghostty's `window-padding-color`).
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum PaddingColor {
    /// The default background.
    #[default]
    Background,
    /// The nearest edge cell's background, except for rows where that looks wrong.
    Extend,
    /// The nearest edge cell's background.
    ExtendAlways,
}

/// Ghostty's `faint-opacity` default, 0.5, as `ceil(255 × opacity)`.
const FAINT_ALPHA_DEFAULT: u8 = 128;

/// Settings the cell builder and the GPU renderer apply, with Ghostty 1.4.0's Linux defaults
/// for those the configuration model does not carry.
#[derive(Clone, Debug, PartialEq)]
pub struct CellSettings {
    /// `cursor-color`; `None` uses the program's color or the foreground.
    pub cursor_color: Option<TerminalColor>,
    /// `cursor-text`; `None` uses the background.
    pub cursor_text: Option<TerminalColor>,
    /// `selection-background`; `None` uses the foreground.
    pub selection_background: Option<TerminalColor>,
    /// `selection-foreground`; `None` uses the background.
    pub selection_foreground: Option<TerminalColor>,
    /// `background-opacity` of the default background.
    pub background_opacity: BackgroundOpacity,
    /// `background-opacity-cells`: also apply the opacity to explicit cell backgrounds.
    pub background_opacity_cells: bool,
    /// `faint-opacity` as an alpha byte.
    pub faint_alpha: u8,
    /// `cursor-opacity` of a focused cursor as an alpha byte.
    pub cursor_alpha: u8,
    /// `minimum-contrast` ratio from 1 to 21; 1 disables the adjustment.
    pub minimum_contrast: f32,
    /// `window-padding-color`.
    pub padding_color: PaddingColor,
    /// `alpha-blending`.
    pub alpha_blending: AlphaBlending,
}

impl Default for CellSettings {
    fn default() -> Self {
        Self::from_ghostty_config(&GhosttyConfig::default())
    }
}

impl CellSettings {
    /// The settings `config` selects.
    #[must_use]
    pub fn from_ghostty_config(config: &GhosttyConfig) -> Self {
        Self {
            cursor_color: config.cursor_color,
            cursor_text: config.cursor_text,
            selection_background: config.selection_background,
            selection_foreground: config.selection_foreground,
            background_opacity: config.background_opacity,
            background_opacity_cells: false,
            faint_alpha: FAINT_ALPHA_DEFAULT,
            cursor_alpha: u8::MAX,
            minimum_contrast: 1.0,
            padding_color: match config.window_padding_color {
                WindowPaddingColor::Background => PaddingColor::Background,
                WindowPaddingColor::Extend => PaddingColor::Extend,
                WindowPaddingColor::ExtendAlways => PaddingColor::ExtendAlways,
            },
            alpha_blending: AlphaBlending::LinearCorrected,
        }
    }

    /// The default background's alpha byte, `round(255 × background-opacity)`.
    pub(crate) fn background_alpha(&self) -> u8 {
        alpha_byte((self.background_opacity.value() * 255.0).round())
    }

    /// An explicit cell background's alpha byte under `background-opacity-cells`, truncated as
    /// Ghostty does.
    pub(super) fn cell_background_alpha(&self) -> u8 {
        alpha_byte((self.background_opacity.value() * 255.0).trunc())
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to a byte's range first"
)]
fn alpha_byte(value: f64) -> u8 {
    value.clamp(0.0, 255.0) as u8
}
