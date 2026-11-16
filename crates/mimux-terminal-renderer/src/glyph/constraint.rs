//! Glyph sizing and alignment rules for symbols, emoji, and Nerd Font icons.
//!
//! Ported from `RenderOptions.Constraint` in Ghostty 1.4.0's `src/font/Glyph.zig`
//! (see `LICENSE-GHOSTTY`).

use crate::metrics::CellMetrics;

/// A glyph's bounding box in pixels, relative to the bottom-left of its cell with +Y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphRect {
    /// Left edge.
    pub x: f64,
    /// Bottom edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// How many grid cells a glyph may cover horizontally.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CellSpan {
    /// One cell.
    #[default]
    One,
    /// Two cells.
    Two,
}

impl CellSpan {
    fn cells(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }

    fn min(self, other: Self) -> Self {
        if self == Self::One || other == Self::One {
            Self::One
        } else {
            Self::Two
        }
    }
}

/// Sizing rule.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ConstraintSize {
    /// Keep the glyph's size.
    #[default]
    None,
    /// Scale down to fit, preserving aspect ratio.
    Fit,
    /// Scale up or down to exactly match the bounds, preserving aspect ratio.
    Cover,
    /// Fit, but scale up to cover at least one cell (Nerd Font rule).
    FitCover1,
    /// Stretch to the bounds, ignoring aspect ratio.
    Stretch,
}

/// Alignment rule on one axis.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ConstraintAlign {
    /// Keep the glyph's position.
    #[default]
    None,
    /// Align the bottom or left edges.
    Start,
    /// Align the top or right edges.
    End,
    /// Center within the bounds.
    Center,
    /// Center within the first cell even for multi-cell bounds (Nerd Font rule).
    Center1,
}

/// Height used as the constraint bound.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ConstraintHeight {
    /// The primary face's line height.
    #[default]
    Cell,
    /// The icon height from the cell metrics.
    Icon,
}

/// Sizing and alignment applied to a glyph before rasterizing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphConstraint {
    /// Sizing rule.
    pub size: ConstraintSize,
    /// Vertical alignment.
    pub align_vertical: ConstraintAlign,
    /// Horizontal alignment.
    pub align_horizontal: ConstraintAlign,
    /// Top padding as a fraction of the face height.
    pub pad_top: f64,
    /// Left padding as a fraction of the face width.
    pub pad_left: f64,
    /// Right padding as a fraction of the face width.
    pub pad_right: f64,
    /// Bottom padding as a fraction of the face height.
    pub pad_bottom: f64,
    /// Glyph width relative to its scale group.
    pub relative_width: f64,
    /// Glyph height relative to its scale group.
    pub relative_height: f64,
    /// Glyph left bearing relative to its scale group.
    pub relative_x: f64,
    /// Glyph bottom bearing relative to its scale group.
    pub relative_y: f64,
    /// Maximum width-to-height ratio when stretching.
    pub max_xy_ratio: Option<f64>,
    /// Most cells the glyph may use.
    pub max_span: CellSpan,
    /// Height bound.
    pub height: ConstraintHeight,
}

impl Default for GlyphConstraint {
    fn default() -> Self {
        Self::NONE
    }
}

impl GlyphConstraint {
    /// Leaves the glyph unchanged.
    pub const NONE: Self = Self {
        size: ConstraintSize::None,
        align_vertical: ConstraintAlign::None,
        align_horizontal: ConstraintAlign::None,
        pad_top: 0.0,
        pad_left: 0.0,
        pad_right: 0.0,
        pad_bottom: 0.0,
        relative_width: 1.0,
        relative_height: 1.0,
        relative_x: 0.0,
        relative_y: 0.0,
        max_xy_ratio: None,
        max_span: CellSpan::Two,
        height: ConstraintHeight::Cell,
    };

    /// Shrinks a symbol to fit its cells without moving it.
    pub const FIT: Self = Self {
        size: ConstraintSize::Fit,
        ..Self::NONE
    };

    /// Covers the cells with a centered color glyph, as Ghostty does for emoji.
    pub const EMOJI: Self = Self {
        size: ConstraintSize::Cover,
        align_horizontal: ConstraintAlign::Center,
        align_vertical: ConstraintAlign::Center,
        pad_left: 0.025,
        pad_right: 0.025,
        ..Self::NONE
    };

    /// Whether the constraint sizes or moves anything.
    #[must_use]
    pub fn does_anything(&self) -> bool {
        self.size != ConstraintSize::None
            || self.align_horizontal != ConstraintAlign::None
            || self.align_vertical != ConstraintAlign::None
    }

    /// Returns the glyph's box after sizing and alignment within `span` cells.
    #[must_use]
    pub fn constrain(&self, glyph: GlyphRect, metrics: &CellMetrics, span: CellSpan) -> GlyphRect {
        if !self.does_anything() {
            return glyph;
        }
        if self.size != ConstraintSize::Stretch {
            return self.constrain_inner(glyph, metrics, span);
        }
        // Stretched glyphs align to the pixel grid rather than the face, so they
        // need no negative padding against rounding gaps.
        let mut grid = *metrics;
        grid.face_width = f64::from(metrics.cell_width);
        grid.face_height = f64::from(metrics.cell_height);
        grid.face_y = 0.0;
        let constraint = Self {
            pad_bottom: self.pad_bottom.max(0.0),
            pad_top: self.pad_top.max(0.0),
            pad_left: self.pad_left.max(0.0),
            pad_right: self.pad_right.max(0.0),
            ..*self
        };
        constraint.constrain_inner(glyph, &grid, span)
    }

    fn constrain_inner(
        &self,
        glyph: GlyphRect,
        metrics: &CellMetrics,
        span: CellSpan,
    ) -> GlyphRect {
        let span = if self.size == ConstraintSize::Stretch
            && metrics.face_width > 0.9 * metrics.face_height
        {
            CellSpan::One
        } else {
            self.max_span.min(span)
        };

        let group_width = glyph.width / self.relative_width;
        let group_height = glyph.height / self.relative_height;
        let mut group = GlyphRect {
            width: group_width,
            height: group_height,
            x: glyph.x - group_width * self.relative_x,
            y: glyph.y - group_height * self.relative_y,
        };

        let (width_factor, height_factor) = self.scale_factors(&group, metrics, span);
        let center_x = group.x + group.width / 2.0;
        let center_y = group.y + group.height / 2.0;
        group.width *= width_factor;
        group.height *= height_factor;
        group.x = center_x - group.width / 2.0;
        group.y = center_y - group.height / 2.0;

        group.y = self.aligned_y(&group, metrics);
        group.x = self.aligned_x(&group, metrics, span);

        GlyphRect {
            width: width_factor * glyph.width,
            height: height_factor * glyph.height,
            x: group.x + group.width * self.relative_x,
            y: group.y + group.height * self.relative_y,
        }
    }

    fn scale_factors(
        &self,
        group: &GlyphRect,
        metrics: &CellMetrics,
        span: CellSpan,
    ) -> (f64, f64) {
        if self.size == ConstraintSize::None {
            return (1.0, 1.0);
        }
        let multi_cell = span == CellSpan::Two;
        let target_width =
            (f64::from(span.cells()) - (self.pad_left + self.pad_right)) * metrics.face_width;
        let height_bound = match self.height {
            ConstraintHeight::Cell => metrics.face_height,
            ConstraintHeight::Icon if multi_cell => metrics.icon_height,
            ConstraintHeight::Icon => metrics.icon_height_single,
        };
        let target_height = (1.0 - (self.pad_bottom + self.pad_top)) * height_bound;

        let mut width_factor = target_width / group.width;
        let mut height_factor = target_height / group.height;
        match self.size {
            ConstraintSize::None | ConstraintSize::Stretch => {}
            ConstraintSize::Fit => {
                height_factor = width_factor.min(height_factor).min(1.0);
                width_factor = height_factor;
            }
            ConstraintSize::Cover => {
                height_factor = width_factor.min(height_factor);
                width_factor = height_factor;
            }
            ConstraintSize::FitCover1 => {
                height_factor = width_factor.min(height_factor);
                if multi_cell && height_factor > 1.0 {
                    let (_, single) = self.scale_factors(group, metrics, CellSpan::One);
                    height_factor = single.max(1.0);
                }
                width_factor = height_factor;
            }
        }

        if let Some(ratio) = self.max_xy_ratio
            && group.width * width_factor > group.height * height_factor * ratio
        {
            width_factor = group.height * height_factor * ratio / group.width;
        }
        (width_factor, height_factor)
    }

    fn aligned_y(&self, group: &GlyphRect, metrics: &CellMetrics) -> f64 {
        if self.size == ConstraintSize::None && self.align_vertical == ConstraintAlign::None {
            return group.y;
        }
        let start = metrics.face_y + self.pad_bottom * metrics.face_height;
        let end = metrics.face_y
            + (metrics.face_height - group.height - self.pad_top * metrics.face_height);
        let center = f64::midpoint(start, end);
        match self.align_vertical {
            ConstraintAlign::None if end < start => center,
            ConstraintAlign::None => group.y.min(end).max(start),
            ConstraintAlign::Start => start,
            ConstraintAlign::End => end,
            ConstraintAlign::Center | ConstraintAlign::Center1 => center,
        }
    }

    fn aligned_x(&self, group: &GlyphRect, metrics: &CellMetrics, span: CellSpan) -> f64 {
        if self.size == ConstraintSize::None && self.align_horizontal == ConstraintAlign::None {
            return group.x;
        }
        let full_face_span =
            metrics.face_width + f64::from((span.cells() - 1) * metrics.cell_width);
        let pad_right = self.pad_right * metrics.face_width;
        let start = self.pad_left * metrics.face_width;
        let end = full_face_span - group.width - pad_right;
        match self.align_horizontal {
            ConstraintAlign::None => group.x.min(end).max(start),
            ConstraintAlign::Start => start,
            ConstraintAlign::End => end.max(start),
            ConstraintAlign::Center => f64::midpoint(start, end).max(start),
            ConstraintAlign::Center1 => {
                let end_first_cell = metrics.face_width - group.width - pad_right;
                f64::midpoint(start, end_first_cell).max(start)
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unreadable_literal)]
mod tests {
    use super::{
        CellSpan, ConstraintAlign, ConstraintHeight, ConstraintSize, GlyphConstraint, GlyphRect,
    };
    use crate::{glyph::nerd_font::nerd_font_constraint, metrics::CellMetrics};

    // Fixture values come from Ghostty 1.4.0's `Glyph.zig` "Constraints" test: grid
    // metrics for JetBrains Mono and glyph boxes measured from real fonts.
    fn jetbrains_mono_metrics() -> CellMetrics {
        CellMetrics {
            cell_width: 10,
            cell_height: 22,
            cell_baseline: 5,
            underline_position: 19,
            underline_thickness: 1,
            strikethrough_position: 12,
            strikethrough_thickness: 1,
            overline_position: 0,
            overline_thickness: 1,
            box_thickness: 1,
            cursor_thickness: 1,
            cursor_height: 22,
            icon_height: 21.12,
            icon_height_single: 44.48 / 3.0,
            face_width: 9.6,
            face_height: 21.12,
            face_y: 0.2,
        }
    }

    fn assert_rect(actual: GlyphRect, expected: GlyphRect) {
        for (actual, expected) in [
            (actual.x, expected.x),
            (actual.y, expected.y),
            (actual.width, expected.width),
            (actual.height, expected.height),
        ] {
            assert!(
                (actual - expected).abs() < 1e-6,
                "expected {expected:?} got {actual:?}"
            );
        }
    }

    #[test]
    fn fit_shrinks_wide_symbols_to_one_cell_and_leaves_two_cell_ones() {
        let metrics = jetbrains_mono_metrics();
        let black_square = GlyphRect {
            width: 10.272,
            height: 10.272,
            x: 2.864,
            y: 5.304,
        };

        assert_rect(
            GlyphConstraint::FIT.constrain(black_square, &metrics, CellSpan::One),
            GlyphRect {
                width: 9.6,
                height: 9.6,
                x: 0.0,
                y: 5.64,
            },
        );
        assert_rect(
            GlyphConstraint::FIT.constrain(black_square, &metrics, CellSpan::Two),
            black_square,
        );
    }

    #[test]
    fn emoji_cover_two_padded_cells_centered() {
        let disguised_face = GlyphRect {
            width: 20.0,
            height: 20.0,
            x: 0.46,
            y: 1.0,
        };

        assert_rect(
            GlyphConstraint::EMOJI.constrain(
                disguised_face,
                &jetbrains_mono_metrics(),
                CellSpan::Two,
            ),
            GlyphRect {
                width: 18.72,
                height: 18.72,
                x: 0.44,
                y: 1.4,
            },
        );
    }

    #[test]
    fn nerd_font_icons_scale_as_a_group_within_their_cells() {
        let metrics = jetbrains_mono_metrics();
        let constraint = nerd_font_constraint(0xea61).unwrap();
        assert_eq!(constraint.size, ConstraintSize::FitCover1);
        assert_eq!(constraint.height, ConstraintHeight::Icon);
        assert_eq!(constraint.align_horizontal, ConstraintAlign::Center1);
        let lightbulb = GlyphRect {
            width: 9.015625,
            height: 13.015625,
            x: 3.015625,
            y: 3.76525,
        };

        assert_rect(
            constraint.constrain(lightbulb, &metrics, CellSpan::One),
            GlyphRect {
                width: 7.2125,
                height: 10.4125,
                x: 0.8125,
                y: 5.950695224719102,
            },
        );
        assert_rect(
            constraint.constrain(lightbulb, &metrics, CellSpan::Two),
            GlyphRect {
                width: lightbulb.width,
                height: lightbulb.height,
                x: 1.015625,
                y: 4.7483690308988775,
            },
        );
    }

    #[test]
    fn stretched_powerline_glyphs_cover_whole_cells() {
        let metrics = jetbrains_mono_metrics();
        let constraint = nerd_font_constraint(0xe0c0).unwrap();
        assert_eq!(constraint.size, ConstraintSize::Stretch);
        let flame = GlyphRect {
            width: 16.796875,
            height: 16.46875,
            x: -0.796875,
            y: 1.7109375,
        };

        for (span, cells) in [(CellSpan::One, 1.0), (CellSpan::Two, 2.0)] {
            assert_rect(
                constraint.constrain(flame, &metrics, span),
                GlyphRect {
                    width: cells * 10.0,
                    height: 22.0,
                    x: 0.0,
                    y: 0.0,
                },
            );
        }
    }
}
