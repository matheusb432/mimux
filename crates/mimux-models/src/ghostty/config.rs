//! The subset of Ghostty's configuration that Mimux's native terminal applies.
//!
//! Values follow [Ghostty 1.4.0](https://ghostty.org/docs/config/reference) on Linux;
//! `mimux_wire::ghostty::config` decodes them from configuration files.

use std::{
    fmt::{self, Display, Formatter},
    num::NonZeroU16,
    str::FromStr,
    time::Duration,
};

use thiserror::Error;

use super::{FontFamily, FontStyleName, ShaderPath, Theme};
use crate::rgb_color::RgbColor;

pub mod keybind;

use keybind::KeybindDirective;

/// The configuration Ghostty resolves after themes, includes, and repeated keys apply.
/// `Default` holds Ghostty's Linux defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct GhosttyConfig {
    pub font_family: FontFamilies,
    pub font_style: FontStyles,
    /// OpenType features applied to every font, in configuration order.
    pub font_features: Vec<FontFeature>,
    pub font_size: FontSizePoints,
    pub freetype_load_flags: FreetypeLoadFlags,
    pub metric_adjustments: MetricAdjustments,
    /// The theme files whose settings apply beneath this configuration.
    pub theme: Option<ThemeSelection>,
    pub palette: PaletteOverrides,
    pub background: RgbColor,
    pub foreground: RgbColor,
    /// `None` lets the terminal choose.
    pub cursor_color: Option<TerminalColor>,
    /// `None` lets the terminal choose.
    pub cursor_text: Option<TerminalColor>,
    /// `None` inverts the window colors.
    pub selection_background: Option<TerminalColor>,
    /// `None` inverts the window colors.
    pub selection_foreground: Option<TerminalColor>,
    pub background_opacity: BackgroundOpacity,
    pub window_padding_x: WindowPadding,
    pub window_padding_y: WindowPadding,
    pub window_padding_balance: WindowPaddingBalance,
    pub window_padding_color: WindowPaddingColor,
    pub cursor_style: CursorStyle,
    /// `None` blinks and honors DEC mode 12; a value ignores that mode.
    pub cursor_style_blink: Option<bool>,
    /// Shaders run in order, each reading the previous one's output.
    pub custom_shaders: Vec<CustomShader>,
    pub custom_shader_animation: CustomShaderAnimation,
    pub custom_shader_fps: ShaderFrameRate,
    /// Changes applied in order over Ghostty's default bindings.
    pub keybinds: Vec<KeybindDirective>,
    pub copy_on_select: CopyOnSelect,
    /// Whether pastes that could run commands wait for confirmation.
    pub clipboard_paste_protection: bool,
    /// The longest gap between the clicks of a double or triple click.
    pub click_repeat_interval: Duration,
    pub mouse_scroll_multiplier: MouseScrollMultiplier,
    pub mouse_shift_capture: MouseShiftCapture,
    /// Whether a touchpad's horizontal swipe over the terminal switches tabs rather than
    /// reaching the program.
    pub gtk_horizontal_tab_scroll: bool,
    /// Whether a new tab starts its shell in the folder the shown tab's program reported.
    pub tab_inherit_working_directory: bool,
    pub image_storage_limit: ImageStorageLimit,
    pub clipboard_write_limit: ClipboardWriteLimit,
}

impl Default for GhosttyConfig {
    fn default() -> Self {
        Self {
            font_family: FontFamilies::default(),
            font_style: FontStyles::default(),
            font_features: Vec::new(),
            font_size: FontSizePoints::default(),
            freetype_load_flags: FreetypeLoadFlags::default(),
            metric_adjustments: MetricAdjustments::default(),
            theme: None,
            palette: PaletteOverrides::default(),
            background: RgbColor::from_rgb(0x28, 0x2c, 0x34),
            foreground: RgbColor::from_rgb(0xff, 0xff, 0xff),
            cursor_color: None,
            cursor_text: None,
            selection_background: None,
            selection_foreground: None,
            background_opacity: BackgroundOpacity::OPAQUE,
            window_padding_x: WindowPadding::default(),
            window_padding_y: WindowPadding::default(),
            window_padding_balance: WindowPaddingBalance::Disabled,
            window_padding_color: WindowPaddingColor::Background,
            cursor_style: CursorStyle::Block,
            cursor_style_blink: None,
            custom_shaders: Vec::new(),
            custom_shader_animation: CustomShaderAnimation::Focused,
            custom_shader_fps: ShaderFrameRate::default(),
            keybinds: Vec::new(),
            copy_on_select: CopyOnSelect::Primary,
            clipboard_paste_protection: true,
            click_repeat_interval: CLICK_REPEAT_INTERVAL_DEFAULT,
            mouse_scroll_multiplier: MouseScrollMultiplier::default(),
            mouse_shift_capture: MouseShiftCapture::Disabled,
            gtk_horizontal_tab_scroll: true,
            tab_inherit_working_directory: true,
            image_storage_limit: ImageStorageLimit::default(),
            clipboard_write_limit: ClipboardWriteLimit::default(),
        }
    }
}

/// Ghostty's `click-repeat-interval` on Linux, where `0` selects it.
pub const CLICK_REPEAT_INTERVAL_DEFAULT: Duration = Duration::from_millis(500);

/// Font families per style, each in fallback order. An empty list uses Ghostty's built-in font.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FontFamilies {
    pub regular: Vec<FontFamily>,
    pub bold: Vec<FontFamily>,
    pub italic: Vec<FontFamily>,
    pub bold_italic: Vec<FontFamily>,
}

/// How each terminal font style picks its faces, Ghostty's `font-style*`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FontStyles {
    pub regular: FontStyleChoice,
    pub bold: FontStyleChoice,
    pub italic: FontStyleChoice,
    pub bold_italic: FontStyleChoice,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum FontStyleChoice {
    /// The face font discovery finds for the style's weight and slant.
    #[default]
    Default,
    /// Ghostty's `false`: text in this style uses the regular faces; ignored for regular text.
    Disabled,
    /// The configured families' faces advertising this style.
    Named(FontStyleName),
}

/// `FreeType` hinting and antialiasing switches, Ghostty's `freetype-load-flags`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct FreetypeLoadFlags {
    pub hinting: bool,
    /// Always uses the auto-hinter instead of the font's own hinter.
    pub force_autohint: bool,
    /// One-bit glyphs without antialiasing.
    pub monochrome: bool,
    /// Allows the auto-hinter.
    pub autohint: bool,
    /// Light hinting, which keeps glyph shapes closer to their outlines.
    pub light: bool,
}

impl Default for FreetypeLoadFlags {
    /// Ghostty 1.4.0's defaults.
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

/// Ghostty's `adjust-*` settings, each changing one metric of the cell the font sets; `None`
/// keeps the font's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MetricAdjustments {
    pub cell_width: Option<MetricAdjustment>,
    pub cell_height: Option<MetricAdjustment>,
    /// `adjust-font-baseline`: the baseline's height above the cell's bottom.
    pub font_baseline: Option<MetricAdjustment>,
    pub underline_position: Option<MetricAdjustment>,
    pub underline_thickness: Option<MetricAdjustment>,
    pub strikethrough_position: Option<MetricAdjustment>,
    pub strikethrough_thickness: Option<MetricAdjustment>,
    pub overline_position: Option<MetricAdjustment>,
    pub overline_thickness: Option<MetricAdjustment>,
    /// The bar and hollow block cursors' stroke and the underline cursor's height.
    pub cursor_thickness: Option<MetricAdjustment>,
    /// The block, hollow block, and bar cursors' height, centered in the cell.
    pub cursor_height: Option<MetricAdjustment>,
    pub box_thickness: Option<MetricAdjustment>,
    /// The tallest a Nerd Font icon may grow.
    pub icon_height: Option<MetricAdjustment>,
}

/// How one `adjust-*` setting changes its metric.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetricAdjustment {
    /// Grows or shrinks the metric by a share of itself, as Ghostty's `20%` or `-20%`.
    Percent(MetricPercent),
    /// Adds whole pixels, or removes them when negative.
    Pixels(i32),
}

/// A finite percentage change; `-100` or less shrinks a metric to nothing.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct MetricPercent(f64);

impl MetricPercent {
    pub fn try_new(percent: f64) -> Result<Self, GhosttyConfigValueError> {
        if !percent.is_finite() {
            return Err(GhosttyConfigValueError::MetricPercent);
        }
        Ok(Self(percent))
    }

    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// An OpenType feature setting such as `-calt` or `cv01=2`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FontFeature {
    pub tag: FontFeatureTag,
    /// `0` disables the feature, `1` enables it, and larger values select alternates.
    pub value: u32,
}

/// A four-character OpenType feature tag of printable ASCII, such as `calt`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FontFeatureTag([u8; 4]);

impl FontFeatureTag {
    pub fn try_new(bytes: [u8; 4]) -> Result<Self, GhosttyConfigValueError> {
        if !bytes.iter().all(|byte| (b' '..=b'~').contains(byte)) {
            return Err(GhosttyConfigValueError::FontFeatureTag);
        }
        Ok(Self(bytes))
    }

    #[must_use]
    pub const fn bytes(self) -> [u8; 4] {
        self.0
    }
}

impl Display for FontFeatureTag {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .try_for_each(|byte| formatter.write_fmt(format_args!("{}", char::from(*byte))))
    }
}

/// A font size in points; fractional sizes select the nearest pixel size.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct FontSizePoints(f32);

impl FontSizePoints {
    pub const DEFAULT: Self = Self(12.0);

    pub fn try_new(points: f32) -> Result<Self, GhosttyConfigValueError> {
        if !points.is_finite() || points <= 0.0 {
            return Err(GhosttyConfigValueError::FontSize);
        }
        Ok(Self(points))
    }

    #[must_use]
    pub const fn points(self) -> f32 {
        self.0
    }
}

impl Default for FontSizePoints {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Bytes of kitty graphics images each terminal screen keeps, as Ghostty's
/// `image-storage-limit`; zero refuses images.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageStorageLimit(u32);

impl Default for ImageStorageLimit {
    /// Ghostty's 320 MB.
    fn default() -> Self {
        Self(320_000_000)
    }
}

impl ImageStorageLimit {
    #[must_use]
    pub const fn from_bytes(bytes: u32) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn bytes(self) -> u32 {
        self.0
    }
}

/// Decoded bytes one Kitty clipboard protocol (OSC 5522) write may carry, as Ghostty's
/// `clipboard-write-limit-bytes`; a larger write fails and leaves the clipboard alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipboardWriteLimit {
    Bytes(usize),
    Unlimited,
}

impl Default for ClipboardWriteLimit {
    /// Ghostty's 64 MiB, the least the protocol lets a terminal accept.
    fn default() -> Self {
        Self::Bytes(64 * 1024 * 1024)
    }
}

impl ClipboardWriteLimit {
    /// The limit in bytes, where `usize::MAX` stands for no limit, as in Ghostty.
    #[must_use]
    pub const fn bytes_max(self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Unlimited => usize::MAX,
        }
    }
}

/// Background opacity from fully transparent (`0`) to opaque (`1`).
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct BackgroundOpacity(f64);

impl BackgroundOpacity {
    pub const OPAQUE: Self = Self(1.0);

    pub fn try_new(opacity: f64) -> Result<Self, GhosttyConfigValueError> {
        if !(0.0..=1.0).contains(&opacity) {
            return Err(GhosttyConfigValueError::BackgroundOpacity);
        }
        Ok(Self(opacity))
    }

    /// Clamps finite values into range, as Ghostty does; `NaN` has no opacity.
    pub fn clamped(opacity: f64) -> Result<Self, GhosttyConfigValueError> {
        Self::try_new(opacity.clamp(0.0, 1.0))
    }

    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Padding in points on both sides of one axis: left and right, or top and bottom.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WindowPadding {
    pub start_points: u32,
    pub end_points: u32,
}

impl Default for WindowPadding {
    fn default() -> Self {
        Self {
            start_points: 2,
            end_points: 2,
        }
    }
}

/// The theme for each desktop color scheme; a single name applies to both.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThemeSelection {
    pub light: Theme,
    pub dark: Theme,
}

impl ThemeSelection {
    #[must_use]
    pub fn for_scheme(&self, scheme: ColorScheme) -> &Theme {
        match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        }
    }

    /// Whether the theme changes with the desktop color scheme.
    #[must_use]
    pub fn follows_scheme(&self) -> bool {
        self.light != self.dark
    }
}

/// The desktop color scheme that selects between light and dark themes.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

/// Explicitly configured palette entries; unset entries keep the terminal's default palette.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteOverrides([Option<RgbColor>; 256]);

impl PaletteOverrides {
    #[must_use]
    pub fn get(&self, index: u8) -> Option<RgbColor> {
        self.0[usize::from(index)]
    }

    pub fn set(&mut self, index: u8, color: RgbColor) {
        self.0[usize::from(index)] = Some(color);
    }

    /// Set entries in index order.
    pub fn iter(&self) -> impl Iterator<Item = (u8, RgbColor)> + '_ {
        (0..=u8::MAX).filter_map(|index| self.get(index).map(|color| (index, color)))
    }
}

impl Default for PaletteOverrides {
    fn default() -> Self {
        Self([None; 256])
    }
}

/// A color that is fixed or follows the colors of the cell it covers.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalColor {
    Rgb(RgbColor),
    CellForeground,
    CellBackground,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CursorStyle {
    Block,
    Bar,
    Underline,
    BlockHollow,
}

/// A shader file and whether its absence is reported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomShader {
    pub path: ShaderPath,
    /// A `?` prefix makes a missing file silent.
    pub optional: bool,
}

/// When shaders run their animation loop.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CustomShaderAnimation {
    /// Ghostty's `false`: render only when the terminal changes.
    Disabled,
    /// Ghostty's `true`: animate while the surface is focused.
    Focused,
    Always,
}

impl CustomShaderAnimation {
    /// What the appearance editors offer, in order.
    pub const CHOICES: [Self; 3] = [Self::Focused, Self::Always, Self::Disabled];
}

/// How often an animated shader draws on its own; a terminal that changes draws regardless.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ShaderFrameRate {
    /// The lowest rate of at least this many frames a second that divides the display's refresh
    /// evenly, or every refresh on a display refreshing at or below it.
    Target(NonZeroU16),
    /// On every frame the display's clock offers.
    Uncapped,
}

impl ShaderFrameRate {
    const TARGET_DEFAULT: NonZeroU16 = NonZeroU16::new(60).unwrap();
    /// What the appearance editors offer, in order.
    pub const CHOICES: [Self; 4] = [
        Self::Target(NonZeroU16::new(30).unwrap()),
        Self::Target(Self::TARGET_DEFAULT),
        Self::Target(NonZeroU16::new(120).unwrap()),
        Self::Uncapped,
    ];
}

impl Default for ShaderFrameRate {
    fn default() -> Self {
        Self::Target(Self::TARGET_DEFAULT)
    }
}

impl Display for ShaderFrameRate {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Target(target) => write!(formatter, "{target}"),
            Self::Uncapped => formatter.write_str("off"),
        }
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error("a shader frame rate is `off` or a whole number of frames a second above zero")]
pub struct ShaderFrameRateError;

impl FromStr for ShaderFrameRate {
    type Err = ShaderFrameRateError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text == "off" {
            return Ok(Self::Uncapped);
        }
        text.parse()
            .map(Self::Target)
            .map_err(|_| ShaderFrameRateError)
    }
}

/// Where selected text is copied without an explicit copy action, Ghostty 1.4.0's
/// `copy-on-select` on Linux.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CopyOnSelect {
    /// Ghostty's `none`, or `false`.
    Disabled,
    /// Ghostty's `primary`, or `true`: the primary selection.
    Primary,
    /// The system clipboard.
    Clipboard,
    /// The primary selection and the system clipboard.
    Both,
}

/// Where the space left beside and below whole cells goes, Ghostty's `window-padding-balance`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WindowPaddingBalance {
    /// Ghostty's `false`: the grid sits on the configured top and left padding, and the space
    /// pads the right and bottom edges.
    Disabled,
    /// Ghostty's `true`: the space spreads evenly around the grid, but the top padding stays at
    /// most the configured left and right padding plus a cell's width, halved, and the rest pads
    /// the bottom.
    TopLimited,
    /// Ghostty's `equal`: the space spreads evenly around the grid.
    Equal,
}

/// What fills the padding around the grid, Ghostty's `window-padding-color`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WindowPaddingColor {
    /// The default background.
    Background,
    /// The nearest edge cell's background, except on rows where Ghostty judges it looks wrong.
    Extend,
    /// The nearest edge cell's background.
    ExtendAlways,
}

/// Whether Shift-modified clicks reach a program that tracks the mouse instead of selecting text.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MouseShiftCapture {
    /// Ghostty's `false`: Shift selects unless the program asks for Shift through XTSHIFTESCAPE.
    Disabled,
    /// Ghostty's `true`: the program gets Shift unless it declines it through XTSHIFTESCAPE.
    Enabled,
    /// Shift always selects, whatever the program asks.
    Never,
    /// The program always gets Shift, whatever it asks.
    Always,
}

impl MouseShiftCapture {
    /// Whether a Shift-modified mouse event goes to the program, given what it last asked for
    /// through XTSHIFTESCAPE, as Ghostty 1.4.0's `Surface.mouseShiftCapture` decides.
    #[must_use]
    pub fn captures(self, requested: Option<bool>) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::Disabled => requested.unwrap_or(false),
            Self::Enabled => requested.unwrap_or(true),
        }
    }
}

/// How far scrolling moves per wheel step or touchpad pixel, per kind of device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseScrollMultiplier {
    /// Devices that report pixels, such as touchpads.
    pub precision: ScrollMultiplier,
    /// Devices that report steps, such as mouse wheels.
    pub discrete: ScrollMultiplier,
}

impl Default for MouseScrollMultiplier {
    fn default() -> Self {
        Self {
            precision: ScrollMultiplier(1.0),
            discrete: ScrollMultiplier(3.0),
        }
    }
}

/// A scroll distance factor from 0.01 to 10,000, the range Ghostty clamps to.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct ScrollMultiplier(f64);

impl ScrollMultiplier {
    const MIN: f64 = 0.01;
    const MAX: f64 = 10_000.0;

    /// Clamps `factor` into range, as Ghostty does; `NaN` has no factor.
    pub fn clamped(factor: f64) -> Result<Self, GhosttyConfigValueError> {
        if factor.is_nan() {
            return Err(GhosttyConfigValueError::ScrollMultiplier);
        }
        Ok(Self(factor.clamp(Self::MIN, Self::MAX)))
    }

    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum GhosttyConfigValueError {
    #[error("font size must be a positive number of points")]
    FontSize,
    #[error("background opacity must be a number from 0 to 1")]
    BackgroundOpacity,
    #[error("font feature tags are four printable ASCII characters")]
    FontFeatureTag,
    #[error("a scroll multiplier must be a number")]
    ScrollMultiplier,
    #[error("a metric adjustment's percentage must be a finite number")]
    MetricPercent,
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shader_frame_rate_reads_off_or_a_whole_number_above_zero() {
        assert_eq!("off".parse(), Ok(ShaderFrameRate::Uncapped));
        assert_eq!(
            "48".parse(),
            Ok(ShaderFrameRate::Target(NonZeroU16::new(48).unwrap()))
        );
        for invalid in ["0", "-1", "60.5", "", "Off", "65536"] {
            assert_eq!(
                invalid.parse::<ShaderFrameRate>(),
                Err(ShaderFrameRateError)
            );
        }
        assert_eq!(ShaderFrameRate::default().to_string(), "60");
        assert_eq!(ShaderFrameRate::Uncapped.to_string(), "off");
    }

    use super::*;

    #[test]
    fn shift_capture_follows_the_program_only_where_ghostty_lets_it() {
        use MouseShiftCapture::{Always, Disabled, Enabled, Never};
        for (setting, unasked, declined, asked) in [
            (Disabled, false, false, true),
            (Enabled, true, false, true),
            (Never, false, false, false),
            (Always, true, true, true),
        ] {
            assert_eq!(setting.captures(None), unasked, "{setting:?}");
            assert_eq!(setting.captures(Some(false)), declined, "{setting:?}");
            assert_eq!(setting.captures(Some(true)), asked, "{setting:?}");
        }
    }

    #[test]
    fn numeric_values_reject_values_ghostty_cannot_render() {
        for points in [0.5, 12.0, 13.5, 400.0] {
            assert_eq!(FontSizePoints::try_new(points).unwrap().points(), points);
        }
        for points in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                FontSizePoints::try_new(points),
                Err(GhosttyConfigValueError::FontSize)
            );
        }
        for opacity in [0.0, 0.85, 1.0] {
            assert_eq!(
                BackgroundOpacity::try_new(opacity).unwrap().value(),
                opacity
            );
        }
        for opacity in [-0.1, 1.1, f64::NAN] {
            assert!(BackgroundOpacity::try_new(opacity).is_err());
        }
        assert_eq!(BackgroundOpacity::clamped(9.0).unwrap().value(), 1.0);
        assert_eq!(BackgroundOpacity::clamped(-3.0).unwrap().value(), 0.0);
        assert!(BackgroundOpacity::clamped(f64::NAN).is_err());
        assert_eq!(ScrollMultiplier::clamped(0.5).unwrap().value(), 0.5);
        assert_eq!(ScrollMultiplier::clamped(0.0).unwrap().value(), 0.01);
        assert_eq!(
            ScrollMultiplier::clamped(f64::INFINITY).unwrap().value(),
            10_000.0
        );
        assert_eq!(
            ScrollMultiplier::clamped(f64::NAN),
            Err(GhosttyConfigValueError::ScrollMultiplier)
        );
        for percent in [-150.0, 0.0, 20.5] {
            assert_eq!(MetricPercent::try_new(percent).unwrap().value(), percent);
        }
        for percent in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                MetricPercent::try_new(percent),
                Err(GhosttyConfigValueError::MetricPercent)
            );
        }
    }

    #[test]
    fn feature_tags_hold_printable_ascii() {
        assert_eq!(
            FontFeatureTag::try_new(*b"calt").unwrap().to_string(),
            "calt"
        );
        assert!(FontFeatureTag::try_new(*b"ss 1").is_ok());
        for bytes in [*b"ca\tt", [b'c', b'a', b'l', 0xc3]] {
            assert_eq!(
                FontFeatureTag::try_new(bytes),
                Err(GhosttyConfigValueError::FontFeatureTag)
            );
        }
    }

    #[test]
    fn palette_overrides_report_only_set_entries_in_index_order() {
        let mut palette = PaletteOverrides::default();
        palette.set(255, RgbColor::from_rgb(1, 2, 3));
        palette.set(4, RgbColor::from_rgb(4, 5, 6));
        palette.set(255, RgbColor::from_rgb(7, 8, 9));
        assert_eq!(
            palette.iter().collect::<Vec<_>>(),
            [
                (4, RgbColor::from_rgb(4, 5, 6)),
                (255, RgbColor::from_rgb(7, 8, 9))
            ]
        );
        assert_eq!(palette.get(0), None);
    }
}
