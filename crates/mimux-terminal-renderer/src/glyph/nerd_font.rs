//! Nerd Font icon constraints generated from Ghostty 1.3.1's `src/font/nerd_font_attributes.zig`.
//!
//! Ghostty generates its table from the Nerd Fonts `font-patcher` scaling rules, which are MIT
//! licensed by the Nerd Fonts authors; see `LICENSE-GHOSTTY` for Ghostty's license.
//! Regenerate from that file instead of editing arms by hand.

// Generated values keep Ghostty's literals exactly.
#![allow(clippy::excessive_precision, clippy::unreadable_literal)]

use super::constraint::{
    CellSpan, ConstraintAlign, ConstraintHeight, ConstraintSize, GlyphConstraint,
};

/// Returns the Nerd Font patcher constraint for an icon codepoint.
#[must_use]
#[allow(clippy::too_many_lines, clippy::match_same_arms)]
pub fn nerd_font_constraint(codepoint: u32) -> Option<GlyphConstraint> {
    Some(match codepoint {
        0x2630 => GlyphConstraint {
            size: ConstraintSize::Cover,
            height: ConstraintHeight::Icon,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.05,
            pad_left: 0.05,
            pad_right: 0.05,
            pad_bottom: 0.05,
            ..GlyphConstraint::NONE
        },
        0x276c..=0x276d => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.15,
            pad_bottom: 0.15,
            relative_width: 0.7142857142857143,
            relative_height: 0.8910614525139665,
            relative_x: 0.1428571428571428,
            relative_y: 0.0349162011173184,
            ..GlyphConstraint::NONE
        },
        0x276e..=0x276f => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.15,
            pad_bottom: 0.15,
            relative_width: 0.9885714285714285,
            relative_height: 0.8910614525139665,
            relative_x: 0.0057142857142857,
            relative_y: 0.0125698324022346,
            ..GlyphConstraint::NONE
        },
        0x2770..=0x2771 => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.15,
            pad_bottom: 0.15,
            ..GlyphConstraint::NONE
        },
        0xe0a0..=0xe0a3 | 0xe0cf => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0b0 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.03,
            pad_right: -0.03,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0b1 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0b2 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.03,
            pad_right: -0.03,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0b3 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0b4 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.03,
            pad_right: -0.03,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.59),
            ..GlyphConstraint::NONE
        },
        0xe0b5 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            max_xy_ratio: Some(0.5),
            ..GlyphConstraint::NONE
        },
        0xe0b6 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.03,
            pad_right: -0.03,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.59),
            ..GlyphConstraint::NONE
        },
        0xe0b7 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            max_xy_ratio: Some(0.5),
            ..GlyphConstraint::NONE
        },
        0xe0b8 | 0xe0bc => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            ..GlyphConstraint::NONE
        },
        0xe0b9 | 0xe0bd => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0ba | 0xe0be => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            ..GlyphConstraint::NONE
        },
        0xe0bb | 0xe0bf => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0c0 | 0xe0c8 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            ..GlyphConstraint::NONE
        },
        0xe0c1 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0c2 | 0xe0ca => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            ..GlyphConstraint::NONE
        },
        0xe0c3 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0c4 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            max_xy_ratio: Some(0.86),
            ..GlyphConstraint::NONE
        },
        0xe0c5 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            max_xy_ratio: Some(0.86),
            ..GlyphConstraint::NONE
        },
        0xe0c6 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            max_xy_ratio: Some(0.78),
            ..GlyphConstraint::NONE
        },
        0xe0c7 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            max_xy_ratio: Some(0.78),
            ..GlyphConstraint::NONE
        },
        0xe0cc => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.01,
            pad_right: -0.01,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.85),
            ..GlyphConstraint::NONE
        },
        0xe0cd => GlyphConstraint {
            size: ConstraintSize::Stretch,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            max_xy_ratio: Some(0.865),
            ..GlyphConstraint::NONE
        },
        0xe0ce | 0xe0d0..=0xe0d1 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xe0d2 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.01,
            pad_right: -0.01,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0d4 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.01,
            pad_right: -0.01,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0d6 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe0d7 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            max_xy_ratio: Some(0.7),
            ..GlyphConstraint::NONE
        },
        0xe300 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8984375000000000,
            relative_y: 0.0986328125000000,
            ..GlyphConstraint::NONE
        },
        0xe301 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8798828125000000,
            relative_y: 0.1171875000000000,
            ..GlyphConstraint::NONE
        },
        0xe302 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7646484375000000,
            relative_y: 0.2314453125000000,
            ..GlyphConstraint::NONE
        },
        0xe303 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8789062500000000,
            relative_y: 0.1171875000000000,
            ..GlyphConstraint::NONE
        },
        0xe304 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9755859375000000,
            relative_y: 0.0244140625000000,
            ..GlyphConstraint::NONE
        },
        0xe305 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9960937500000000,
            relative_y: 0.0019531250000000,
            ..GlyphConstraint::NONE
        },
        0xe306 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9863281250000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe307 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9951171875000000,
            relative_y: 0.0039062500000000,
            ..GlyphConstraint::NONE
        },
        0xe308 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9785156250000000,
            relative_y: 0.0195312500000000,
            ..GlyphConstraint::NONE
        },
        0xe309 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9736328125000000,
            relative_y: 0.0214843750000000,
            ..GlyphConstraint::NONE
        },
        0xe30a | 0xe35f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9648437500000000,
            relative_y: 0.0302734375000000,
            ..GlyphConstraint::NONE
        },
        0xe30b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8437500000000000,
            relative_y: 0.1513671875000000,
            ..GlyphConstraint::NONE
        },
        0xe30c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8027343750000000,
            relative_y: 0.1835937500000000,
            ..GlyphConstraint::NONE
        },
        0xe30d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7753906250000000,
            relative_y: 0.1083984375000000,
            ..GlyphConstraint::NONE
        },
        0xe30e | 0xe365 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9833984375000000,
            relative_y: 0.0166015625000000,
            ..GlyphConstraint::NONE
        },
        0xe30f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9716796875000000,
            relative_y: 0.0263671875000000,
            ..GlyphConstraint::NONE
        },
        0xe310 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6621093750000000,
            relative_y: 0.0986328125000000,
            ..GlyphConstraint::NONE
        },
        0xe311 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6425781250000000,
            relative_y: 0.1171875000000000,
            ..GlyphConstraint::NONE
        },
        0xe312 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5322265625000000,
            relative_y: 0.2314453125000000,
            ..GlyphConstraint::NONE
        },
        0xe313 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6416015625000000,
            relative_y: 0.1181640625000000,
            ..GlyphConstraint::NONE
        },
        0xe314 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7382812500000000,
            relative_y: 0.0195312500000000,
            ..GlyphConstraint::NONE
        },
        0xe315 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6787109375000000,
            relative_y: 0.1357421875000000,
            ..GlyphConstraint::NONE
        },
        0xe316 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7480468750000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe317 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7529296875000000,
            relative_y: 0.0048828125000000,
            ..GlyphConstraint::NONE
        },
        0xe318 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7314453125000000,
            relative_y: 0.0263671875000000,
            ..GlyphConstraint::NONE
        },
        0xe319 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7402343750000000,
            relative_y: 0.0195312500000000,
            ..GlyphConstraint::NONE
        },
        0xe31a | 0xe35e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7294921875000000,
            relative_y: 0.0283203125000000,
            ..GlyphConstraint::NONE
        },
        0xe31b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6074218750000000,
            relative_y: 0.1503906250000000,
            ..GlyphConstraint::NONE
        },
        0xe31c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7363281250000000,
            relative_y: 0.0224609375000000,
            ..GlyphConstraint::NONE
        },
        0xe31d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7460937500000000,
            relative_y: 0.0126953125000000,
            ..GlyphConstraint::NONE
        },
        0xe31e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.2675781250000000,
            relative_y: 0.3310546875000000,
            ..GlyphConstraint::NONE
        },
        0xe31f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7363281250000000,
            relative_y: 0.0986328125000000,
            ..GlyphConstraint::NONE
        },
        0xe320 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7177734375000000,
            relative_y: 0.1171875000000000,
            ..GlyphConstraint::NONE
        },
        0xe321 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8085937500000000,
            relative_y: 0.0253906250000000,
            ..GlyphConstraint::NONE
        },
        0xe322 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7509765625000000,
            relative_y: 0.0839843750000000,
            ..GlyphConstraint::NONE
        },
        0xe323 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8281250000000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe324 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8349609375000000,
            ..GlyphConstraint::NONE
        },
        0xe325 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8154296875000000,
            relative_y: 0.0214843750000000,
            ..GlyphConstraint::NONE
        },
        0xe326 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8144531250000000,
            relative_y: 0.0195312500000000,
            ..GlyphConstraint::NONE
        },
        0xe327 | 0xe361 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8076171875000000,
            relative_y: 0.0273437500000000,
            ..GlyphConstraint::NONE
        },
        0xe328 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6845703125000000,
            relative_y: 0.1503906250000000,
            ..GlyphConstraint::NONE
        },
        0xe329 | 0xe367 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8173828125000000,
            relative_y: 0.0175781250000000,
            ..GlyphConstraint::NONE
        },
        0xe32a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8105468750000000,
            relative_y: 0.0263671875000000,
            ..GlyphConstraint::NONE
        },
        0xe32b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5175781250000000,
            relative_y: 0.2421875000000000,
            ..GlyphConstraint::NONE
        },
        0xe32c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6992187500000000,
            relative_y: 0.1005859375000000,
            ..GlyphConstraint::NONE
        },
        0xe32d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6787109375000000,
            relative_y: 0.1201171875000000,
            ..GlyphConstraint::NONE
        },
        0xe32e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5654296875000000,
            relative_y: 0.2324218750000000,
            ..GlyphConstraint::NONE
        },
        0xe32f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7714843750000000,
            relative_y: 0.0273437500000000,
            ..GlyphConstraint::NONE
        },
        0xe330 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7148437500000000,
            relative_y: 0.0830078125000000,
            ..GlyphConstraint::NONE
        },
        0xe331 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7919921875000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe332 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7871093750000000,
            relative_y: 0.0126953125000000,
            ..GlyphConstraint::NONE
        },
        0xe333 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7714843750000000,
            relative_y: 0.0263671875000000,
            ..GlyphConstraint::NONE
        },
        0xe334 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7773437500000000,
            relative_y: 0.0195312500000000,
            ..GlyphConstraint::NONE
        },
        0xe335 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7714843750000000,
            relative_y: 0.0283203125000000,
            ..GlyphConstraint::NONE
        },
        0xe336 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6503906250000000,
            relative_y: 0.1503906250000000,
            ..GlyphConstraint::NONE
        },
        0xe337 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7753906250000000,
            relative_y: 0.0234375000000000,
            ..GlyphConstraint::NONE
        },
        0xe338 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7792968750000000,
            relative_y: 0.0185546875000000,
            ..GlyphConstraint::NONE
        },
        0xe339 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8445945945945946,
            ..GlyphConstraint::NONE
        },
        0xe33a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5283203125000000,
            relative_y: 0.2324218750000000,
            ..GlyphConstraint::NONE
        },
        0xe33b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5449218750000000,
            relative_y: 0.2148437500000000,
            ..GlyphConstraint::NONE
        },
        0xe33c..=0xe33d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5273437500000000,
            relative_y: 0.2324218750000000,
            ..GlyphConstraint::NONE
        },
        0xe33e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.3293918918918919,
            relative_y: 0.6706081081081081,
            ..GlyphConstraint::NONE
        },
        0xe33f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5200000000000000,
            relative_y: 0.2707692307692308,
            ..GlyphConstraint::NONE
        },
        0xe340 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8307692307692308,
            relative_y: 0.0861538461538462,
            ..GlyphConstraint::NONE
        },
        0xe341 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8327702702702703,
            relative_y: 0.0050675675675676,
            ..GlyphConstraint::NONE
        },
        0xe344 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5307692307692308,
            relative_y: 0.2092307692307692,
            ..GlyphConstraint::NONE
        },
        0xe345 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5332112630208333,
            relative_y: 0.2040934244791667,
            ..GlyphConstraint::NONE
        },
        0xe347 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8307692307692308,
            relative_y: 0.1246153846153846,
            ..GlyphConstraint::NONE
        },
        0xe349 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5307967032967034,
            relative_y: 0.2615384615384616,
            ..GlyphConstraint::NONE
        },
        0xe34c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8659995118379302,
            relative_y: 0.1340004881620698,
            ..GlyphConstraint::NONE
        },
        0xe34d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9890163534293386,
            relative_y: 0.0002440810349036,
            ..GlyphConstraint::NONE
        },
        0xe34f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5751953125000000,
            relative_y: 0.1142578125000000,
            ..GlyphConstraint::NONE
        },
        0xe351 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6533203125000000,
            relative_y: 0.1328125000000000,
            ..GlyphConstraint::NONE
        },
        0xe352 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5215384615384615,
            relative_y: 0.2846153846153846,
            ..GlyphConstraint::NONE
        },
        0xe353 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8308012820512821,
            relative_y: 0.1230448717948718,
            ..GlyphConstraint::NONE
        },
        0xe354..=0xe356 | 0xe358..=0xe359 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9935233160621761,
            relative_y: 0.0025906735751295,
            ..GlyphConstraint::NONE
        },
        0xe357 | 0xe3a9 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9961139896373057,
            ..GlyphConstraint::NONE
        },
        0xe35a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9935233160621761,
            relative_y: 0.0012953367875648,
            ..GlyphConstraint::NONE
        },
        0xe35b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9987046632124352,
            relative_y: 0.0012953367875648,
            ..GlyphConstraint::NONE
        },
        0xe360 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7695312500000000,
            relative_y: 0.0302734375000000,
            ..GlyphConstraint::NONE
        },
        0xe362 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9902343750000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe363 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7900390625000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe364 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8251953125000000,
            relative_y: 0.0097656250000000,
            ..GlyphConstraint::NONE
        },
        0xe366 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7832031250000000,
            relative_y: 0.0166015625000000,
            ..GlyphConstraint::NONE
        },
        0xe369 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.4902343750000000,
            relative_y: 0.2548828125000000,
            ..GlyphConstraint::NONE
        },
        0xe36b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9333658774713205,
            relative_y: 0.0266048328044911,
            ..GlyphConstraint::NONE
        },
        0xe36c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7076171875000000,
            relative_y: 0.1083984375000000,
            ..GlyphConstraint::NONE
        },
        0xe36d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8427734375000000,
            relative_y: 0.0625000000000000,
            ..GlyphConstraint::NONE
        },
        0xe36e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7529721467391304,
            relative_y: 0.0956606657608696,
            ..GlyphConstraint::NONE
        },
        0xe36f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6835937500000000,
            relative_y: 0.1250000000000000,
            ..GlyphConstraint::NONE
        },
        0xe370 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8642578125000000,
            relative_y: 0.0625000000000000,
            ..GlyphConstraint::NONE
        },
        0xe371 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6103515625000000,
            relative_y: 0.1933593750000000,
            ..GlyphConstraint::NONE
        },
        0xe372 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7949218750000000,
            relative_y: 0.0576171875000000,
            ..GlyphConstraint::NONE
        },
        0xe373 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8652343750000000,
            relative_y: 0.0058593750000000,
            ..GlyphConstraint::NONE
        },
        0xe374 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.3154296875000000,
            relative_y: 0.2861328125000000,
            ..GlyphConstraint::NONE
        },
        0xe375 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6772460937500000,
            relative_y: 0.1303710937500000,
            ..GlyphConstraint::NONE
        },
        0xe376 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6992187500000000,
            relative_y: 0.1337890625000000,
            ..GlyphConstraint::NONE
        },
        0xe377 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7314453125000000,
            relative_y: 0.1552734375000000,
            ..GlyphConstraint::NONE
        },
        0xe378 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7314453125000000,
            relative_y: 0.1542968750000000,
            ..GlyphConstraint::NONE
        },
        0xe379 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5751953125000000,
            relative_y: 0.1826171875000000,
            ..GlyphConstraint::NONE
        },
        0xe37a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5263671875000000,
            relative_y: 0.2285156250000000,
            ..GlyphConstraint::NONE
        },
        0xe37b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5751953125000000,
            relative_y: 0.1835937500000000,
            ..GlyphConstraint::NONE
        },
        0xe37d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9003906250000000,
            relative_y: 0.0957031250000000,
            ..GlyphConstraint::NONE
        },
        0xe37e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6015625000000000,
            relative_y: 0.2324218750000000,
            ..GlyphConstraint::NONE
        },
        0xe37f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5200000000000000,
            relative_y: 0.2784615384615385,
            ..GlyphConstraint::NONE
        },
        0xe380 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5200000000000000,
            relative_y: 0.2630769230769231,
            ..GlyphConstraint::NONE
        },
        0xe38e..=0xe391 | 0xe394 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4990253411306043,
            relative_height: 0.9987012987012988,
            relative_x: 0.4996751137102014,
            ..GlyphConstraint::NONE
        },
        0xe392..=0xe393 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4996751137102014,
            relative_height: 0.9987012987012988,
            relative_x: 0.4990253411306043,
            ..GlyphConstraint::NONE
        },
        0xe395 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5471085120207927,
            relative_height: 0.9987012987012988,
            relative_x: 0.4515919428200130,
            ..GlyphConstraint::NONE
        },
        0xe396 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5945419103313840,
            relative_height: 0.9987012987012988,
            relative_x: 0.4041585445094217,
            ..GlyphConstraint::NONE
        },
        0xe397 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6426250812215725,
            relative_x: 0.3573749187784275,
            ..GlyphConstraint::NONE
        },
        0xe398 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6900584795321637,
            relative_x: 0.3099415204678362,
            ..GlyphConstraint::NONE
        },
        0xe399 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7381416504223521,
            relative_x: 0.2618583495776478,
            ..GlyphConstraint::NONE
        },
        0xe39a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7855750487329435,
            relative_x: 0.2144249512670565,
            ..GlyphConstraint::NONE
        },
        0xe39b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9987004548408057,
            relative_height: 0.9987012987012988,
            ..GlyphConstraint::NONE
        },
        0xe39c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8323586744639376,
            relative_height: 0.9935064935064936,
            ..GlyphConstraint::NONE
        },
        0xe39d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7855750487329435,
            relative_height: 0.9948051948051948,
            ..GlyphConstraint::NONE
        },
        0xe39e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7381416504223521,
            relative_height: 0.9961038961038962,
            ..GlyphConstraint::NONE
        },
        0xe39f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6907082521117609,
            relative_height: 0.9961038961038962,
            ..GlyphConstraint::NONE
        },
        0xe3a0 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6426250812215725,
            relative_height: 0.9961038961038962,
            ..GlyphConstraint::NONE
        },
        0xe3a1 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5945419103313840,
            relative_height: 0.9974025974025974,
            ..GlyphConstraint::NONE
        },
        0xe3a2..=0xe3a3 | 0xe3a5 | 0xe3a7..=0xe3a8 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4990253411306043,
            relative_height: 0.9987012987012988,
            ..GlyphConstraint::NONE
        },
        0xe3a4 | 0xe3a6 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4996751137102014,
            relative_height: 0.9987012987012988,
            ..GlyphConstraint::NONE
        },
        0xe3aa => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9902343750000000,
            relative_y: 0.0078125000000000,
            ..GlyphConstraint::NONE
        },
        0xe3ab => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7900390625000000,
            relative_y: 0.0058593750000000,
            ..GlyphConstraint::NONE
        },
        0xe3ac => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8251953125000000,
            relative_y: 0.0078125000000000,
            ..GlyphConstraint::NONE
        },
        0xe3ad => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7519531250000000,
            relative_y: 0.0068359375000000,
            ..GlyphConstraint::NONE
        },
        0xe3ae => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6152343750000000,
            relative_y: 0.2324218750000000,
            ..GlyphConstraint::NONE
        },
        0xe3af | 0xe3b3 | 0xe3b5..=0xe3bb => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9986072423398329,
            relative_y: 0.0013927576601671,
            ..GlyphConstraint::NONE
        },
        0xe3b0..=0xe3b2 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9958217270194986,
            relative_y: 0.0041782729805014,
            ..GlyphConstraint::NONE
        },
        0xe3c1 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6590187942396876,
            relative_y: 0.1349768123016842,
            ..GlyphConstraint::NONE
        },
        0xe3c2 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7939956065413717,
            ..GlyphConstraint::NONE
        },
        0x23fb..=0x23fe
        | 0x2665
        | 0x26a1
        | 0x2b58
        | 0xe000..=0xe00a
        | 0xe200..=0xe2a9
        | 0xe342..=0xe343
        | 0xe346
        | 0xe348
        | 0xe34a..=0xe34b
        | 0xe34e
        | 0xe350
        | 0xe35c..=0xe35d
        | 0xe368
        | 0xe36a
        | 0xe37c
        | 0xe381..=0xe38d
        | 0xe3b4
        | 0xe3bc..=0xe3c0
        | 0xe3c3..=0xe3e3
        | 0xe5fa..=0xe6b8
        | 0xe700..=0xe8ef
        | 0xea60
        | 0xea62..=0xea7c
        | 0xea7e..=0xea88
        | 0xea8a..=0xea8c
        | 0xea8f..=0xea98
        | 0xeaa3..=0xeab3
        | 0xeab8..=0xeac7
        | 0xeac9
        | 0xeacc..=0xead3
        | 0xead7..=0xeb09
        | 0xeb0b..=0xeb42
        | 0xeb44..=0xeb4e
        | 0xeb50..=0xeb6d
        | 0xeb72..=0xeb89
        | 0xeb8b..=0xeb99
        | 0xeb9b..=0xebd4
        | 0xebd7..=0xec06
        | 0xec08..=0xec0a
        | 0xec0d..=0xec1e
        | 0xed00..=0xedff
        | 0xee0c..=0xefce
        | 0xf000..=0xf004
        | 0xf006..=0xf025
        | 0xf028..=0xf02a
        | 0xf02c..=0xf030
        | 0xf034
        | 0xf036..=0xf043
        | 0xf045
        | 0xf047
        | 0xf053..=0xf05f
        | 0xf062
        | 0xf064..=0xf076
        | 0xf079..=0xf07d
        | 0xf07f..=0xf088
        | 0xf08a..=0xf0a3
        | 0xf0a6..=0xf0d6
        | 0xf0db
        | 0xf0df..=0xf0ff
        | 0xf108..=0xf12f
        | 0xf131..=0xf140
        | 0xf142..=0xf152
        | 0xf155
        | 0xf15a..=0xf174
        | 0xf176
        | 0xf179..=0xf181
        | 0xf183..=0xf220
        | 0xf223
        | 0xf22e..=0xf254
        | 0xf259
        | 0xf25c..=0xf381
        | 0xf400..=0xf415
        | 0xf417..=0xf423
        | 0xf425..=0xf430
        | 0xf435..=0xf437
        | 0xf439..=0xf43d
        | 0xf43f..=0xf442
        | 0xf446..=0xf449
        | 0xf44c..=0xf45b
        | 0xf45d..=0xf45f
        | 0xf462..=0xf466
        | 0xf468..=0xf46b
        | 0xf46d..=0xf46f
        | 0xf471..=0xf475
        | 0xf477..=0xf479
        | 0xf47f..=0xf48a
        | 0xf48c..=0xf492
        | 0xf494..=0xf499
        | 0xf49b..=0xf4c2
        | 0xf4c4..=0xf4ee
        | 0xf4f3..=0xf51c
        | 0xf51e..=0xf533
        | 0xf0001..=0xf1af0 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xea61 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7513020833333334,
            relative_height: 0.9291573452647278,
            relative_x: 0.0846354166666667,
            relative_y: 0.0708426547352722,
            ..GlyphConstraint::NONE
        },
        0xea7d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8394854586129754,
            relative_height: 0.8751387347391787,
            relative_x: 0.0917225950782998,
            relative_y: 0.0416204217536071,
            ..GlyphConstraint::NONE
        },
        0xea99 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9395973154362416,
            relative_height: 0.4778024417314096,
            relative_x: 0.0302013422818792,
            relative_y: 0.2269700332963374,
            ..GlyphConstraint::NONE
        },
        0xea9a | 0xeaa1 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7673378076062640,
            relative_height: 0.8523862375138734,
            relative_x: 0.1526845637583893,
            relative_y: 0.0754716981132075,
            ..GlyphConstraint::NONE
        },
        0xea9b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8590604026845637,
            relative_height: 0.7613762486126526,
            relative_x: 0.0721476510067114,
            relative_y: 0.0871254162042175,
            ..GlyphConstraint::NONE
        },
        0xea9c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8590604026845637,
            relative_height: 0.7574916759156493,
            relative_x: 0.0721476510067114,
            relative_y: 0.0832408435072142,
            ..GlyphConstraint::NONE
        },
        0xea9d | 0xeaa0 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4082774049217002,
            relative_height: 0.5077691453940066,
            relative_x: 0.2863534675615212,
            relative_y: 0.2763596004439512,
            ..GlyphConstraint::NONE
        },
        0xea9e..=0xea9f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5117449664429530,
            relative_height: 0.4051054384017758,
            relative_x: 0.2136465324384788,
            relative_y: 0.3068812430632630,
            ..GlyphConstraint::NONE
        },
        0xeaa2 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8061116965226555,
            relative_height: 0.9438247156716689,
            relative_x: 0.0679662802950474,
            relative_y: 0.0147523709167545,
            ..GlyphConstraint::NONE
        },
        0xeab4 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9945482866043613,
            relative_height: 0.5264797507788161,
            relative_y: 0.2024922118380062,
            ..GlyphConstraint::NONE
        },
        0xeab5 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5264797507788161,
            relative_height: 0.9945482866043613,
            relative_x: 0.2024922118380062,
            relative_y: 0.0054517133956386,
            ..GlyphConstraint::NONE
        },
        0xeab6 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5264797507788161,
            relative_height: 0.9945482866043613,
            relative_x: 0.2710280373831775,
            ..GlyphConstraint::NONE
        },
        0xeab7 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9945482866043613,
            relative_height: 0.5264797507788161,
            relative_x: 0.0054517133956386,
            relative_y: 0.2710280373831775,
            ..GlyphConstraint::NONE
        },
        0xead4..=0xead5 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7069825436408977,
            relative_x: 0.1483790523690773,
            ..GlyphConstraint::NONE
        },
        0xead6 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8780760626398211,
            relative_y: 0.0687919463087248,
            ..GlyphConstraint::NONE
        },
        0xeb43 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7335766423357665,
            relative_height: 0.9996188152778837,
            relative_x: 0.1991657977059437,
            relative_y: 0.0003811847221163,
            ..GlyphConstraint::NONE
        },
        0xeb6e | 0xeb71 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.4954604409857328,
            relative_y: 0.2522697795071336,
            ..GlyphConstraint::NONE
        },
        0xeb6f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4973958333333333,
            relative_x: 0.2493489583333333,
            ..GlyphConstraint::NONE
        },
        0xeb70 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4973958333333333,
            relative_height: 0.9961089494163424,
            relative_x: 0.2493489583333333,
            relative_y: 0.0038910505836576,
            ..GlyphConstraint::NONE
        },
        0xeb8a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.3468834688346883,
            relative_height: 0.3353615785256410,
            relative_x: 0.2642276422764228,
            relative_y: 0.3313050881410256,
            ..GlyphConstraint::NONE
        },
        0xeb9a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8740779768177028,
            relative_height: 0.9438247156716689,
            relative_x: 0.0679662802950474,
            relative_y: 0.0147523709167545,
            ..GlyphConstraint::NONE
        },
        0xebd5 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9322210636079249,
            relative_height: 0.9318897917604415,
            relative_y: 0.0681102082395584,
            ..GlyphConstraint::NONE
        },
        0xebd6 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9996446423917936,
            relative_y: 0.0003553576082064,
            ..GlyphConstraint::NONE
        },
        0xec07 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.3495911047345768,
            relative_height: 0.3355179398148149,
            relative_x: 0.2615335565120357,
            relative_y: 0.3311487268518519,
            ..GlyphConstraint::NONE
        },
        0xec0b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9327424400417101,
            relative_height: 0.9996188152778837,
            relative_y: 0.0003811847221163,
            ..GlyphConstraint::NONE
        },
        0xec0c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8008342022940563,
            relative_x: 0.1991657977059437,
            ..GlyphConstraint::NONE
        },
        0xee00 | 0xee03 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::End,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            relative_width: 0.8681172291296625,
            relative_height: 0.8626692456479691,
            relative_x: 0.1314387211367673,
            relative_y: 0.0686653771760155,
            ..GlyphConstraint::NONE
        },
        0xee01 | 0xee04 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.05,
            pad_right: -0.05,
            pad_bottom: -0.005,
            relative_height: 0.8626692456479691,
            relative_y: 0.0686653771760155,
            ..GlyphConstraint::NONE
        },
        0xee02 | 0xee05 => GlyphConstraint {
            size: ConstraintSize::Stretch,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Start,
            align_vertical: ConstraintAlign::Center1,
            pad_top: -0.005,
            pad_left: -0.025,
            pad_right: -0.025,
            pad_bottom: -0.005,
            relative_width: 0.8685612788632326,
            relative_height: 0.8626692456479691,
            relative_y: 0.0686653771760155,
            ..GlyphConstraint::NONE
        },
        0xee06 => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_width: 0.7059415911379657,
            relative_height: 0.2234524408656266,
            relative_x: 0.1470292044310171,
            relative_y: 0.7765475591343735,
            ..GlyphConstraint::NONE
        },
        0xee07 => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_width: 0.5000000000000000,
            relative_height: 0.7498741821841973,
            relative_x: 0.5000000000000000,
            relative_y: 0.2501258178158027,
            ..GlyphConstraint::NONE
        },
        0xee08 => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_width: 0.6299093655589124,
            relative_height: 0.8535480624056366,
            relative_x: 0.3700906344410876,
            ..GlyphConstraint::NONE
        },
        0xee09 => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_height: 0.4997483643683945,
            ..GlyphConstraint::NONE
        },
        0xee0a => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_width: 0.6299093655589124,
            relative_height: 0.8535480624056366,
            ..GlyphConstraint::NONE
        },
        0xee0b => GlyphConstraint {
            size: ConstraintSize::Cover,
            max_span: CellSpan::One,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            pad_top: 0.015,
            pad_left: 0.015,
            pad_right: 0.015,
            pad_bottom: 0.015,
            relative_width: 0.5000000000000000,
            relative_height: 0.7498741821841973,
            relative_y: 0.2501258178158027,
            ..GlyphConstraint::NONE
        },
        0xf005 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9999664113932554,
            relative_y: 0.0000335886067446,
            ..GlyphConstraint::NONE
        },
        0xf026..=0xf027 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9786184354605580,
            relative_y: 0.0103951316192896,
            ..GlyphConstraint::NONE
        },
        0xf02b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9758052740827267,
            relative_y: 0.0238869355863696,
            ..GlyphConstraint::NONE
        },
        0xf031..=0xf033 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9987922705314010,
            relative_y: 0.0006038647342995,
            ..GlyphConstraint::NONE
        },
        0xf035 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9989935587761675,
            relative_y: 0.0004025764895330,
            ..GlyphConstraint::NONE
        },
        0xf044 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9925925925925926,
            ..GlyphConstraint::NONE
        },
        0xf046 | 0xf153..=0xf154 | 0xf158 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8751322751322751,
            relative_y: 0.0624338624338624,
            ..GlyphConstraint::NONE
        },
        0xf048 | 0xf04a | 0xf04e | 0xf051 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8577706898990622,
            relative_y: 0.0711892586341537,
            ..GlyphConstraint::NONE
        },
        0xf049 | 0xf050 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8579450878868969,
            relative_y: 0.0710148606463189,
            ..GlyphConstraint::NONE
        },
        0xf04b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9997041418532618,
            relative_y: 0.0002958581467381,
            ..GlyphConstraint::NONE
        },
        0xf04c..=0xf04d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8572940020656472,
            relative_y: 0.0713404035569438,
            ..GlyphConstraint::NONE
        },
        0xf04f => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7138835298072554,
            relative_y: 0.1433479295317200,
            ..GlyphConstraint::NONE
        },
        0xf052 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9999748091795350,
            ..GlyphConstraint::NONE
        },
        0xf060..=0xf061 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8567975830815709,
            relative_y: 0.0719033232628399,
            ..GlyphConstraint::NONE
        },
        0xf063 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9987915407854985,
            relative_y: 0.0006042296072508,
            ..GlyphConstraint::NONE
        },
        0xf077 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5700483091787439,
            relative_y: 0.2862318840579710,
            ..GlyphConstraint::NONE
        },
        0xf078 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5700483091787439,
            relative_y: 0.1437198067632850,
            ..GlyphConstraint::NONE
        },
        0xf07e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.4989429175475687,
            relative_y: 0.2505285412262157,
            ..GlyphConstraint::NONE
        },
        0xf089 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9998488512696494,
            relative_y: 0.0001511487303507,
            ..GlyphConstraint::NONE
        },
        0xf0a4..=0xf0a5 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7502645502645503,
            relative_y: 0.1248677248677249,
            ..GlyphConstraint::NONE
        },
        0xf0d7 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.4281400966183575,
            relative_y: 0.2053140096618357,
            ..GlyphConstraint::NONE
        },
        0xf0d8 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.4281400966183575,
            relative_y: 0.3472222222222222,
            ..GlyphConstraint::NONE
        },
        0xf0d9 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7140772371750631,
            relative_y: 0.1333462732919255,
            ..GlyphConstraint::NONE
        },
        0xf0da => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7140396210163651,
            relative_y: 0.1333838894506235,
            ..GlyphConstraint::NONE
        },
        0xf0dc => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            ..GlyphConstraint::NONE
        },
        0xf0dd => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            relative_height: 0.4275362318840580,
            relative_y: 0.0012077294685990,
            ..GlyphConstraint::NONE
        },
        0xf0de => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            relative_height: 0.4287439613526570,
            relative_y: 0.5712560386473430,
            ..GlyphConstraint::NONE
        },
        0xf100..=0xf101 | 0xf104..=0xf105 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8573155985489722,
            relative_y: 0.0713422007255139,
            ..GlyphConstraint::NONE
        },
        0xf102 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9286577992744861,
            relative_y: 0.0713422007255139,
            ..GlyphConstraint::NONE
        },
        0xf103 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9286577992744861,
            ..GlyphConstraint::NONE
        },
        0xf106..=0xf107 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.5000000000000000,
            relative_y: 0.2853688029020556,
            ..GlyphConstraint::NONE
        },
        0xf130 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9998602571268865,
            ..GlyphConstraint::NONE
        },
        0xf141 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.2593984962406015,
            relative_y: 0.3696741854636592,
            ..GlyphConstraint::NONE
        },
        0xf156 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8752505446623093,
            relative_y: 0.0623155929038282,
            ..GlyphConstraint::NONE
        },
        0xf157 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8756468797564688,
            relative_y: 0.0624338624338624,
            ..GlyphConstraint::NONE
        },
        0xf159 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8756067947646895,
            relative_y: 0.0623492063492063,
            ..GlyphConstraint::NONE
        },
        0xf175 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9989423585404548,
            relative_y: 0.0005288207297726,
            ..GlyphConstraint::NONE
        },
        0xf177..=0xf178 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6250661025912215,
            relative_y: 0.1877313590692755,
            ..GlyphConstraint::NONE
        },
        0xf182 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9998046921689268,
            ..GlyphConstraint::NONE
        },
        0xf221 | 0xf224..=0xf226 | 0xf228 | 0xf22a | 0xf22c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9994854643684076,
            ..GlyphConstraint::NONE
        },
        0xf222 | 0xf227 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.8746819883943630,
            relative_y: 0.0624017379870223,
            ..GlyphConstraint::NONE
        },
        0xf229 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9370837263813853,
            relative_y: 0.0624017379870223,
            ..GlyphConstraint::NONE
        },
        0xf22b | 0xf22d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6874767744332962,
            relative_y: 0.1560043449675557,
            ..GlyphConstraint::NONE
        },
        0xf255..=0xf256 | 0xf25a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9993997599039616,
            ..GlyphConstraint::NONE
        },
        0xf257 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7810124049619848,
            relative_y: 0.0935945806894186,
            ..GlyphConstraint::NONE
        },
        0xf258 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.7498142113988452,
            relative_y: 0.1247927742525582,
            ..GlyphConstraint::NONE
        },
        0xf25b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.9975006099019084,
            ..GlyphConstraint::NONE
        },
        0xf416 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_height: 0.6090604026845637,
            relative_y: 0.2119686800894855,
            ..GlyphConstraint::NONE
        },
        0xf424 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5019531250000000,
            relative_height: 0.5755033557046980,
            relative_x: 0.2480468750000000,
            relative_y: 0.2108501118568233,
            ..GlyphConstraint::NONE
        },
        0xf431 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6240234375000000,
            relative_height: 0.7695749440715883,
            relative_x: 0.2031250000000000,
            relative_y: 0.1420581655480984,
            ..GlyphConstraint::NONE
        },
        0xf432 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6718750000000000,
            relative_height: 0.7147651006711410,
            relative_x: 0.1875000000000000,
            relative_y: 0.1610738255033557,
            ..GlyphConstraint::NONE
        },
        0xf433 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6240234375000000,
            relative_height: 0.7695749440715883,
            relative_x: 0.2041015625000000,
            relative_y: 0.0883668903803132,
            ..GlyphConstraint::NONE
        },
        0xf434 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6718750000000000,
            relative_height: 0.7147651006711410,
            relative_x: 0.1406250000000000,
            relative_y: 0.1599552572706935,
            ..GlyphConstraint::NONE
        },
        0xf438 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.2436523437500000,
            relative_height: 0.4560546875000000,
            relative_x: 0.3813476562500000,
            relative_y: 0.2719726562500000,
            ..GlyphConstraint::NONE
        },
        0xf43e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5029296875000000,
            relative_height: 0.5755033557046980,
            relative_x: 0.2500000000000000,
            relative_y: 0.2136465324384788,
            ..GlyphConstraint::NONE
        },
        0xf443 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7500000000000000,
            relative_x: 0.1250000000000000,
            ..GlyphConstraint::NONE
        },
        0xf444..=0xf445 | 0xf4c3 | 0xf51d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5000000000000000,
            relative_height: 0.5000000000000000,
            relative_x: 0.2500000000000000,
            relative_y: 0.2500000000000000,
            ..GlyphConstraint::NONE
        },
        0xf44a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.2436523437500000,
            relative_height: 0.4560546875000000,
            relative_x: 0.3750000000000000,
            relative_y: 0.2719726562500000,
            ..GlyphConstraint::NONE
        },
        0xf44b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4560546875000000,
            relative_height: 0.2436523437500000,
            relative_x: 0.2719726562500000,
            relative_y: 0.3188476562500000,
            ..GlyphConstraint::NONE
        },
        0xf45c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5019531250000000,
            relative_height: 0.5749440715883669,
            relative_x: 0.2480468750000000,
            relative_y: 0.2114093959731544,
            ..GlyphConstraint::NONE
        },
        0xf460 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.3593750000000000,
            relative_height: 0.6240234375000000,
            relative_x: 0.3750000000000000,
            relative_y: 0.1884765625000000,
            ..GlyphConstraint::NONE
        },
        0xf461 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6237816764132553,
            relative_height: 0.9988851727982163,
            relative_x: 0.1881091617933723,
            ..GlyphConstraint::NONE
        },
        0xf467 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5639648437500000,
            relative_height: 0.5649414062500000,
            relative_x: 0.2187500000000000,
            relative_y: 0.2177734375000000,
            ..GlyphConstraint::NONE
        },
        0xf46c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5039062500000000,
            relative_height: 0.5771812080536913,
            relative_x: 0.2490234375000000,
            relative_y: 0.2091722595078300,
            ..GlyphConstraint::NONE
        },
        0xf470 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9926757812500000,
            relative_height: 0.2690429687500000,
            relative_y: 0.6865234375000000,
            ..GlyphConstraint::NONE
        },
        0xf476 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8732325694783033,
            relative_x: 0.0633837152608484,
            ..GlyphConstraint::NONE
        },
        0xf47a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.5843079922027290,
            relative_height: 0.9509476031215162,
            relative_x: 0.2066276803118908,
            relative_y: 0.0234113712374582,
            ..GlyphConstraint::NONE
        },
        0xf47b..=0xf47c => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.6250000000000000,
            relative_height: 0.3593750000000000,
            relative_x: 0.1875000000000000,
            relative_y: 0.3281250000000000,
            ..GlyphConstraint::NONE
        },
        0xf47d => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.3593750000000000,
            relative_height: 0.6240234375000000,
            relative_x: 0.2656250000000000,
            relative_y: 0.1875000000000000,
            ..GlyphConstraint::NONE
        },
        0xf47e => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.4560546875000000,
            relative_height: 0.2436523437500000,
            relative_x: 0.2719726562500000,
            relative_y: 0.3750000000000000,
            ..GlyphConstraint::NONE
        },
        0xf48b => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7187500000000000,
            relative_height: 0.0937500000000000,
            relative_x: 0.1250000000000000,
            relative_y: 0.4687500000000000,
            ..GlyphConstraint::NONE
        },
        0xf493 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8313840155945419,
            relative_height: 0.9509476031215162,
            relative_x: 0.0843079922027290,
            relative_y: 0.0234113712374582,
            ..GlyphConstraint::NONE
        },
        0xf49a => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.8727450024378351,
            relative_x: 0.0633837152608484,
            ..GlyphConstraint::NONE
        },
        0xf4ef | 0xf4f2 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.7142857142857143,
            relative_x: 0.1428571428571428,
            ..GlyphConstraint::NONE
        },
        0xf4f0 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9642857142857143,
            relative_height: 0.7407407407407407,
            relative_y: 0.1111111111111111,
            ..GlyphConstraint::NONE
        },
        0xf4f1 => GlyphConstraint {
            size: ConstraintSize::FitCover1,
            height: ConstraintHeight::Icon,
            align_horizontal: ConstraintAlign::Center1,
            align_vertical: ConstraintAlign::Center1,
            relative_width: 0.9642857142857143,
            relative_height: 0.7407407407407407,
            relative_x: 0.0357142857142857,
            relative_y: 0.1111111111111111,
            ..GlyphConstraint::NONE
        },
        _ => return None,
    })
}
