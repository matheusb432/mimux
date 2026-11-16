//! Grid cell metrics derived from a primary font face.
//!
//! Ported from Ghostty 1.4.0's `src/font/Metrics.zig` (see `LICENSE-GHOSTTY`).
//! Keeping the same rounding and estimates makes cells, baselines, and decoration
//! lines land on the same pixels as Ghostty for the same face and size.

/// Measurements read from one face at its loaded size, in pixels.
///
/// Positions are relative to the baseline with +Y up. Optional values fall back to
/// Ghostty's estimates when the font does not provide them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceMetrics {
    /// Pixels per em at the loaded size.
    pub px_per_em: f64,
    /// Widest advance among printable ASCII glyphs.
    pub cell_width: f64,
    /// Typographic ascent.
    pub ascent: f64,
    /// Typographic descent, usually negative.
    pub descent: f64,
    /// Typographic line gap.
    pub line_gap: f64,
    /// Top of the underline stroke.
    pub underline_position: Option<f64>,
    /// Underline stroke thickness.
    pub underline_thickness: Option<f64>,
    /// Top of the strikethrough stroke.
    pub strikethrough_position: Option<f64>,
    /// Strikethrough stroke thickness.
    pub strikethrough_thickness: Option<f64>,
    /// Capital letter height.
    pub cap_height: Option<f64>,
    /// Lowercase letter height.
    pub ex_height: Option<f64>,
    /// Height of the box bounding all printable ASCII glyphs.
    pub ascii_height: Option<f64>,
    /// Advance of the CJK water ideograph U+6C34.
    pub ic_width: Option<f64>,
}

impl FaceMetrics {
    /// Ascent minus descent plus line gap.
    #[must_use]
    pub fn line_height(&self) -> f64 {
        self.ascent - self.descent + self.line_gap
    }

    /// Cap height, estimated as 75% of the ascent when absent.
    #[must_use]
    pub fn cap_height_or_estimate(&self) -> f64 {
        positive(self.cap_height).unwrap_or(0.75 * self.ascent)
    }

    /// Ex height, estimated as 75% of the cap height when absent.
    #[must_use]
    pub fn ex_height_or_estimate(&self) -> f64 {
        positive(self.ex_height).unwrap_or_else(|| 0.75 * self.cap_height_or_estimate())
    }

    /// ASCII height, estimated as 1.5 cap heights when absent.
    #[must_use]
    pub fn ascii_height_or_estimate(&self) -> f64 {
        positive(self.ascii_height).unwrap_or_else(|| 1.5 * self.cap_height_or_estimate())
    }

    /// Ideograph width, estimated from the ASCII height and two cell widths when absent.
    #[must_use]
    pub fn ic_width_or_estimate(&self) -> f64 {
        positive(self.ic_width)
            .unwrap_or_else(|| self.ascii_height_or_estimate().min(2.0 * self.cell_width))
    }

    fn underline_thickness_or_estimate(&self) -> f64 {
        positive(self.underline_thickness).unwrap_or_else(|| 0.15 * self.ex_height_or_estimate())
    }

    fn strikethrough_thickness_or_estimate(&self) -> f64 {
        positive(self.strikethrough_thickness)
            .unwrap_or_else(|| self.underline_thickness_or_estimate())
    }

    fn underline_position_or_estimate(&self) -> f64 {
        self.underline_position
            .unwrap_or_else(|| -self.underline_thickness_or_estimate())
    }

    fn strikethrough_position_or_estimate(&self) -> f64 {
        self.strikethrough_position.unwrap_or_else(|| {
            f64::midpoint(
                self.ex_height_or_estimate(),
                self.strikethrough_thickness_or_estimate(),
            )
        })
    }
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|value| *value > 0.0)
}

/// Pixel layout of one grid cell.
///
/// Positions marked "from the top" are measured down from the top edge of the cell;
/// the baseline and `face_y` are measured up from the bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CellMetrics {
    /// Cell width in pixels.
    pub cell_width: u32,
    /// Cell height in pixels.
    pub cell_height: u32,
    /// Baseline distance from the bottom of the cell.
    pub cell_baseline: u32,
    /// Top of the underline from the top of the cell.
    pub underline_position: u32,
    /// Underline thickness.
    pub underline_thickness: u32,
    /// Top of the strikethrough from the top of the cell.
    pub strikethrough_position: u32,
    /// Strikethrough thickness.
    pub strikethrough_thickness: u32,
    /// Top of the overline from the top of the cell; negative values sit above it.
    pub overline_position: i32,
    /// Overline thickness.
    pub overline_thickness: u32,
    /// Stroke thickness for box-drawing sprites.
    pub box_thickness: u32,
    /// Bar and underline cursor thickness.
    pub cursor_thickness: u32,
    /// Cursor height.
    pub cursor_height: u32,
    /// Nerd Font icon constraint height for multi-cell icons.
    pub icon_height: f64,
    /// Nerd Font icon constraint height for single-cell icons.
    pub icon_height_single: f64,
    /// Unrounded face width.
    pub face_width: f64,
    /// Unrounded face height.
    pub face_height: f64,
    /// Offset from the bottom of the cell to the bottom of the face's bounding box.
    pub face_y: f64,
}

impl CellMetrics {
    /// Lays out a cell for the primary face's measurements.
    #[must_use]
    pub fn from_face_metrics(face: &FaceMetrics) -> Self {
        let face_width = face.cell_width;
        let face_height = face.line_height();
        let cell_width = face_width.round();
        let cell_height = face_height.round();

        let face_baseline = face.line_gap / 2.0 - face.descent;
        let cell_baseline = (face_baseline - (cell_height - face_height) / 2.0).round();
        let face_y = cell_baseline - face_baseline;
        let top_to_baseline = cell_height - cell_baseline;

        let cap_height = face.cap_height_or_estimate();
        let underline_thickness = face.underline_thickness_or_estimate().ceil().max(1.0);
        let strikethrough_thickness = face.strikethrough_thickness_or_estimate().ceil().max(1.0);
        let underline_position = (top_to_baseline - face.underline_position_or_estimate()).round();
        let strikethrough_position =
            (top_to_baseline - face.strikethrough_position_or_estimate()).round();

        let mut metrics = Self {
            cell_width: pixels(cell_width),
            cell_height: pixels(cell_height),
            cell_baseline: pixels(cell_baseline),
            underline_position: pixels(underline_position),
            underline_thickness: pixels(underline_thickness),
            strikethrough_position: pixels(strikethrough_position),
            strikethrough_thickness: pixels(strikethrough_thickness),
            overline_position: 0,
            overline_thickness: pixels(underline_thickness),
            box_thickness: pixels(underline_thickness),
            cursor_thickness: 1,
            cursor_height: pixels(cell_height),
            icon_height: face_height,
            icon_height_single: (2.0 * cap_height + face_height) / 3.0,
            face_width,
            face_height,
            face_y,
        };
        metrics.clamp();
        metrics
    }

    /// Applies Ghostty's `adjust-*` modifiers in [`MetricKey`] order.
    #[must_use]
    pub fn with_modifiers(mut self, modifiers: &MetricModifiers) -> Self {
        for key in MetricKey::ALL {
            if let Some(modifier) = modifiers.get(key) {
                self.apply(key, modifier);
            }
        }
        self.clamp();
        self
    }

    fn apply(&mut self, key: MetricKey, modifier: MetricModifier) {
        match key {
            MetricKey::CellWidth => {
                self.cell_width = modifier.apply_unsigned(self.cell_width).max(1);
            }
            MetricKey::CellHeight => self.apply_cell_height(modifier),
            MetricKey::CellBaseline => {
                self.cell_baseline = modifier.apply_unsigned(self.cell_baseline);
            }
            MetricKey::UnderlinePosition => {
                self.underline_position = modifier.apply_unsigned(self.underline_position);
            }
            MetricKey::UnderlineThickness => {
                self.underline_thickness = modifier.apply_unsigned(self.underline_thickness);
            }
            MetricKey::StrikethroughPosition => {
                self.strikethrough_position = modifier.apply_unsigned(self.strikethrough_position);
            }
            MetricKey::StrikethroughThickness => {
                self.strikethrough_thickness =
                    modifier.apply_unsigned(self.strikethrough_thickness);
            }
            MetricKey::OverlinePosition => {
                self.overline_position = modifier.apply_signed(self.overline_position);
            }
            MetricKey::OverlineThickness => {
                self.overline_thickness = modifier.apply_unsigned(self.overline_thickness);
            }
            MetricKey::BoxThickness => {
                self.box_thickness = modifier.apply_unsigned(self.box_thickness);
            }
            MetricKey::CursorThickness => {
                self.cursor_thickness = modifier.apply_unsigned(self.cursor_thickness);
            }
            MetricKey::CursorHeight => {
                self.cursor_height = modifier.apply_unsigned(self.cursor_height);
            }
            MetricKey::IconHeight => {
                self.icon_height = modifier.apply_float(self.icon_height);
                self.icon_height_single = modifier.apply_float(self.icon_height_single);
            }
        }
    }

    /// Changes the cell height and re-centers the face, giving an odd extra pixel to
    /// the edge the rounded face is farther from.
    fn apply_cell_height(&mut self, modifier: MetricModifier) {
        let original = self.cell_height;
        let new = modifier.apply_unsigned(original).max(1);
        if new == original {
            return;
        }
        self.cell_height = new;

        let original = f64::from(original);
        let half_difference = (f64::from(new) - original) / 2.0;
        let position_from_center = self.face_y - (original - self.face_height) / 2.0;
        let (top, bottom) = if position_from_center > 0.0 {
            (half_difference.ceil(), half_difference.floor())
        } else {
            (half_difference.floor(), half_difference.ceil())
        };

        self.cell_baseline = add_whole_pixels(self.cell_baseline, bottom);
        self.face_y += bottom;
        self.underline_position = add_whole_pixels(self.underline_position, top);
        self.strikethrough_position = add_whole_pixels(self.strikethrough_position, top);
        self.overline_position = self.overline_position.saturating_add(signed_pixels(top));
    }

    fn clamp(&mut self) {
        self.cell_width = self.cell_width.max(1);
        self.cell_height = self.cell_height.max(1);
        self.underline_thickness = self.underline_thickness.max(1);
        self.strikethrough_thickness = self.strikethrough_thickness.max(1);
        self.overline_thickness = self.overline_thickness.max(1);
        self.box_thickness = self.box_thickness.max(1);
        self.cursor_thickness = self.cursor_thickness.max(1);
        self.cursor_height = self.cursor_height.max(1);
        self.icon_height = self.icon_height.max(1.0);
        self.icon_height_single = self.icon_height_single.max(1.0);
        self.face_height = self.face_height.max(1.0);
        self.face_width = self.face_width.max(1.0);
    }
}

/// Converts a whole, non-negative pixel count produced by rounding.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pixels(value: f64) -> u32 {
    value.clamp(0.0, f64::from(u32::MAX)) as u32
}

#[allow(clippy::cast_possible_truncation)]
fn signed_pixels(value: f64) -> i32 {
    value.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

fn add_whole_pixels(value: u32, delta: f64) -> u32 {
    if delta >= 0.0 {
        value.saturating_add(pixels(delta))
    } else {
        value.saturating_sub(pixels(-delta))
    }
}

/// A Ghostty `adjust-*` setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetricModifier {
    /// Multiplies the metric; Ghostty's `20%` is a factor of 1.2.
    Factor(f64),
    /// Adds whole pixels.
    Pixels(i32),
}

impl MetricModifier {
    /// The factor for a Ghostty percentage such as `20` for `20%` or `-20` for `-20%`.
    #[must_use]
    pub fn from_percent(percent: f64) -> Self {
        Self::Factor((1.0 + percent / 100.0).max(0.0))
    }

    fn apply_unsigned(self, value: u32) -> u32 {
        match self {
            Self::Factor(factor) => pixels((f64::from(value) * factor.max(0.0)).round()),
            Self::Pixels(delta) => {
                let sum = i64::from(value).saturating_add(i64::from(delta)).max(0);
                u32::try_from(sum).unwrap_or(u32::MAX)
            }
        }
    }

    fn apply_signed(self, value: i32) -> i32 {
        match self {
            Self::Factor(factor) => signed_pixels((f64::from(value) * factor.max(0.0)).round()),
            Self::Pixels(delta) => value.saturating_add(delta),
        }
    }

    fn apply_float(self, value: f64) -> f64 {
        match self {
            Self::Factor(factor) => value * factor.max(0.0),
            Self::Pixels(delta) => value + f64::from(delta),
        }
    }
}

/// Metrics that Ghostty's `adjust-*` settings can change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricKey {
    /// `adjust-cell-width`.
    CellWidth,
    /// `adjust-cell-height`.
    CellHeight,
    /// `adjust-font-baseline`.
    CellBaseline,
    /// `adjust-underline-position`.
    UnderlinePosition,
    /// `adjust-underline-thickness`.
    UnderlineThickness,
    /// `adjust-strikethrough-position`.
    StrikethroughPosition,
    /// `adjust-strikethrough-thickness`.
    StrikethroughThickness,
    /// `adjust-overline-position`.
    OverlinePosition,
    /// `adjust-overline-thickness`.
    OverlineThickness,
    /// `adjust-box-thickness`.
    BoxThickness,
    /// `adjust-cursor-thickness`.
    CursorThickness,
    /// `adjust-cursor-height`.
    CursorHeight,
    /// `adjust-icon-height`.
    IconHeight,
}

impl MetricKey {
    const ALL: [Self; 13] = [
        Self::CellWidth,
        Self::CellHeight,
        Self::CellBaseline,
        Self::UnderlinePosition,
        Self::UnderlineThickness,
        Self::StrikethroughPosition,
        Self::StrikethroughThickness,
        Self::OverlinePosition,
        Self::OverlineThickness,
        Self::BoxThickness,
        Self::CursorThickness,
        Self::CursorHeight,
        Self::IconHeight,
    ];
}

/// At most one modifier per metric; setting a metric again replaces its modifier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetricModifiers {
    entries: Vec<(MetricKey, MetricModifier)>,
}

impl MetricModifiers {
    /// Sets or replaces the modifier for `key`.
    pub fn set(&mut self, key: MetricKey, modifier: MetricModifier) {
        match self
            .entries
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some(entry) => entry.1 = modifier,
            None => self.entries.push((key, modifier)),
        }
    }

    fn get(&self, key: MetricKey) -> Option<MetricModifier> {
        self.entries
            .iter()
            .find_map(|&(existing, modifier)| (existing == key).then_some(modifier))
    }
}

#[cfg(test)]
mod tests {
    use super::{CellMetrics, FaceMetrics, MetricKey, MetricModifier, MetricModifiers};

    fn cell_metrics() -> CellMetrics {
        CellMetrics {
            cell_width: 0,
            cell_height: 0,
            cell_baseline: 0,
            underline_position: 0,
            underline_thickness: 0,
            strikethrough_position: 0,
            strikethrough_thickness: 0,
            overline_position: 0,
            overline_thickness: 0,
            box_thickness: 0,
            cursor_thickness: 1,
            cursor_height: 0,
            icon_height: 0.0,
            icon_height_single: 0.0,
            face_width: 0.0,
            face_height: 0.0,
            face_y: 0.0,
        }
    }

    fn modifiers(key: MetricKey, modifier: MetricModifier) -> MetricModifiers {
        let mut modifiers = MetricModifiers::default();
        modifiers.set(key, modifier);
        modifiers
    }

    // Expected values in the modifier tests come from Ghostty 1.4.0's Metrics.zig tests.
    #[test]
    fn shrinking_cell_height_recenters_the_face_toward_its_rounding_error() {
        let metrics = CellMetrics {
            face_y: 0.33,
            cell_baseline: 50,
            underline_position: 55,
            strikethrough_position: 30,
            cell_height: 100,
            face_height: 99.67,
            cursor_height: 100,
            ..cell_metrics()
        }
        .with_modifiers(&modifiers(
            MetricKey::CellHeight,
            MetricModifier::from_percent(-25.0),
        ));

        assert!((metrics.face_y - -12.67).abs() < 1e-9);
        assert_eq!(metrics.cell_height, 75);
        assert_eq!(metrics.cell_baseline, 37);
        assert_eq!(metrics.underline_position, 43);
        assert_eq!(metrics.strikethrough_position, 18);
        assert_eq!(metrics.overline_position, -12);
        assert_eq!(metrics.cursor_height, 100);
    }

    #[test]
    fn growing_cell_height_gives_the_odd_pixel_to_the_top() {
        let metrics = CellMetrics {
            face_y: 0.33,
            cell_baseline: 50,
            underline_position: 55,
            strikethrough_position: 30,
            cell_height: 100,
            face_height: 99.67,
            cursor_height: 100,
            ..cell_metrics()
        }
        .with_modifiers(&modifiers(
            MetricKey::CellHeight,
            MetricModifier::from_percent(75.0),
        ));

        assert!((metrics.face_y - 37.33).abs() < 1e-9);
        assert_eq!(metrics.cell_height, 175);
        assert_eq!(metrics.cell_baseline, 87);
        assert_eq!(metrics.underline_position, 93);
        assert_eq!(metrics.strikethrough_position, 68);
        assert_eq!(metrics.overline_position, 38);
    }

    #[test]
    fn icon_height_modifiers_scale_both_icon_heights_only() {
        let base = CellMetrics {
            icon_height: 100.0,
            icon_height_single: 80.0,
            face_height: 100.0,
            face_y: 1.0,
            ..cell_metrics()
        };

        let scaled = base.with_modifiers(&modifiers(
            MetricKey::IconHeight,
            MetricModifier::from_percent(-25.0),
        ));
        assert!((scaled.icon_height - 75.0).abs() < 1e-9);
        assert!((scaled.icon_height_single - 60.0).abs() < 1e-9);
        assert!((scaled.face_height - 100.0).abs() < 1e-9);

        let shifted = base.with_modifiers(&modifiers(
            MetricKey::IconHeight,
            MetricModifier::Pixels(-5),
        ));
        assert!((shifted.icon_height - 95.0).abs() < 1e-9);
        assert!((shifted.icon_height_single - 75.0).abs() < 1e-9);
    }

    #[test]
    fn pixel_modifiers_saturate_at_zero_and_clamp_to_minimums() {
        let metrics = CellMetrics {
            cell_width: 100,
            underline_thickness: 2,
            ..cell_metrics()
        };

        let mut set = MetricModifiers::default();
        set.set(MetricKey::CellWidth, MetricModifier::Pixels(-120));
        set.set(MetricKey::UnderlineThickness, MetricModifier::Pixels(-5));
        let adjusted = metrics.with_modifiers(&set);

        assert_eq!(adjusted.cell_width, 1);
        assert_eq!(adjusted.underline_thickness, 1);
    }

    #[test]
    fn missing_face_measurements_use_ghostty_estimates() {
        let face = FaceMetrics {
            px_per_em: 16.0,
            cell_width: 9.6,
            ascent: 16.0,
            descent: -4.0,
            line_gap: 0.0,
            underline_position: None,
            underline_thickness: None,
            strikethrough_position: None,
            strikethrough_thickness: None,
            cap_height: None,
            ex_height: None,
            ascii_height: None,
            ic_width: None,
        };

        let metrics = CellMetrics::from_face_metrics(&face);

        // cap 12, ex 9, underline thickness ceil(1.35) = 2 placed one thickness below
        // the baseline, and strikethrough centered at half of ex height plus thickness.
        assert_eq!(metrics.cell_width, 10);
        assert_eq!(metrics.cell_height, 20);
        assert_eq!(metrics.cell_baseline, 4);
        assert_eq!(metrics.underline_thickness, 2);
        assert_eq!(metrics.underline_position, 17);
        assert_eq!(metrics.strikethrough_position, 11);
        assert!((metrics.icon_height_single - (24.0 + 20.0) / 3.0).abs() < 1e-9);
    }
}
