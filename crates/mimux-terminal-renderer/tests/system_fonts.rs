//! Font grid behavior against fonts installed on the host.
//!
//! Tests skip with a message when their packaged font is missing; `mise bootstrap`
//! installs the packages they use.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use mimux_models::ghostty::{
    FontFamily,
    config::{self, FontFeatureTag, FontSizePoints, GhosttyConfig},
};
use mimux_terminal_renderer::{
    atlas::AtlasFormat,
    font::{
        AtlasKind, AtlasLimits, ContentScale, FallbackFamily, FontDescriptor, FontDiscovery,
        FontGrid, FontGridConfig, FontIndex, FontSize, FontStyle, GlyphRenderOptions, Presentation,
        RenderGlyphError, SizeAdjustment,
    },
    glyph::constraint::{CellSpan, GlyphConstraint},
    shape::{CellStyle, CellWidth, FontFeature, RowCell, RunBreaks, ShapedGlyph, Shaper},
};

const DEJAVU: &str = "DejaVu Sans Mono";
const DEJAVU_SANS: &str = "DejaVu Sans";
const LIBERATION: &str = "Liberation Mono";
const JETBRAINS: &str = "JetBrains Mono";
/// Families of the fonts the renderer embeds.
const COLOR_EMOJI: &str = "Noto Color Emoji";
const SYMBOLS: &str = "Symbols Nerd Font";

fn installed(family: &str) -> bool {
    let discovery = FontDiscovery::new().unwrap();
    let descriptor = FontDescriptor {
        family: Some(family.to_owned()),
        ..FontDescriptor::default()
    };
    let found = discovery
        .discover(&descriptor)
        .unwrap()
        .next()
        .is_some_and(|face| face.has_family(family));
    if !found {
        eprintln!("skipping: the {family} font is not installed");
    }
    found
}

/// The grid for a Ghostty configuration naming only `family` and `points`, at 96 DPI.
fn config(family: &str, points: f32) -> FontGridConfig {
    let mut ghostty = GhosttyConfig {
        font_size: FontSizePoints::try_new(points).unwrap(),
        ..GhosttyConfig::default()
    };
    ghostty.font_family.regular = vec![FontFamily::try_new(family.to_owned()).unwrap()];
    FontGridConfig::from_ghostty_config(&ghostty, ContentScale::UNSCALED).unwrap()
}

fn grid(family: &str, points: f32) -> FontGrid {
    FontGrid::new(&config(family, points)).unwrap()
}

fn text_options() -> GlyphRenderOptions {
    GlyphRenderOptions {
        constraint: GlyphConstraint::NONE,
        constraint_span: CellSpan::One,
    }
}

fn cells(text: &str) -> Vec<RowCell<'static>> {
    text.chars()
        .map(|character| RowCell {
            base: Some(character),
            ..RowCell::default()
        })
        .collect()
}

fn shape_row(
    grid: &mut FontGrid,
    shaper: &mut Shaper,
    row: &[RowCell<'_>],
    breaks: RunBreaks,
) -> Vec<(usize, usize, Vec<ShapedGlyph>)> {
    let mut pending = shaper.runs(row, breaks);
    let mut runs = Vec::new();
    while let Some(run) = pending.next(grid).unwrap() {
        runs.push((run.first_column, run.columns, run.glyphs.to_vec()));
    }
    runs
}

// Expected cell sizes are Ghostty 1.4.0's replies to `CSI 16 t`, and underline and
// strikethrough rows are where its screenshots draw them, with an isolated configuration
// naming only the family and size, on a private Xvfb display at 96 DPI. Rendering
// `Hgx_|` with these fonts matches Ghostty pixel for pixel, which pins the baseline.
#[test]
fn cell_metrics_match_ghostty_for_packaged_fonts() {
    struct Expected {
        family: &'static str,
        points: f32,
        cell: (u32, u32),
        baseline: u32,
        underline: (u32, u32),
        strikethrough: (u32, u32),
    }
    let cases = [
        Expected {
            family: DEJAVU,
            points: 12.0,
            cell: (10, 19),
            baseline: 4,
            underline: (15, 1),
            strikethrough: (11, 1),
        },
        Expected {
            family: LIBERATION,
            points: 15.0,
            cell: (12, 23),
            baseline: 6,
            underline: (21, 1),
            strikethrough: (12, 1),
        },
    ];
    for case in cases {
        if !installed(case.family) {
            continue;
        }
        let grid = grid(case.family, case.points);
        let metrics = grid.metrics();
        assert_eq!(
            (metrics.cell_width, metrics.cell_height),
            case.cell,
            "{}",
            case.family
        );
        assert_eq!(metrics.cell_baseline, case.baseline, "{}", case.family);
        assert_eq!(
            (metrics.underline_position, metrics.underline_thickness),
            case.underline,
            "{}",
            case.family
        );
        assert_eq!(
            (
                metrics.strikethrough_position,
                metrics.strikethrough_thickness
            ),
            case.strikethrough,
            "{}",
            case.family
        );
        assert_eq!(metrics.cursor_height, metrics.cell_height);
    }
}

#[test]
fn monospace_families_list_installed_monospace_fonts_once_in_order() {
    if !installed(DEJAVU) {
        return;
    }
    let discovery = FontDiscovery::new().unwrap();
    let families = discovery.monospace_families(usize::MAX).unwrap();
    assert!(
        families.iter().any(|family| family == DEJAVU),
        "{families:?}"
    );
    assert!(!families.iter().any(|family| family == DEJAVU_SANS));
    assert!(families.is_sorted_by(|earlier, later| earlier < later));
    let first = discovery.monospace_families(1).unwrap();
    assert_eq!(first, families[..1]);
}

#[test]
fn without_families_the_first_embedded_fallback_is_the_primary_at_its_own_size() {
    if !installed(JETBRAINS) {
        return;
    }
    let unconfigured = FontGrid::new(
        &FontGridConfig::from_ghostty_config(&GhosttyConfig::default(), ContentScale::UNSCALED)
            .unwrap(),
    )
    .unwrap();
    let configured = grid(JETBRAINS, 12.0);
    let cell = |grid: &FontGrid| (grid.metrics().cell_width, grid.metrics().cell_height);
    assert_eq!(cell(&unconfigured), cell(&configured));
}

#[test]
fn without_families_or_the_first_fallback_monospace_leads_the_embedded_fonts() {
    let mut config = FontGridConfig::new(FontSize::new(12.0, 96, 96).unwrap());
    config.fallbacks = vec![FallbackFamily {
        family: "Mimux Missing Mono".to_owned(),
        style: FontStyle::Regular,
        size_adjustment: SizeAdjustment::IcWidth,
    }];
    let unconfigured = FontGrid::new(&config).unwrap();
    let monospace = grid("monospace", 12.0);
    let primary = unconfigured.family(FontIndex::PRIMARY);
    assert_eq!(primary, monospace.family(FontIndex::PRIMARY));
    assert_ne!(primary.as_deref(), Some(SYMBOLS));
    assert_ne!(primary.as_deref(), Some(COLOR_EMOJI));
}

#[test]
fn fonts_measure_at_the_content_scale_resolution() {
    if !installed(DEJAVU) {
        return;
    }
    let mut ghostty = GhosttyConfig::default();
    ghostty.font_family.regular = vec![FontFamily::try_new(DEJAVU.to_owned()).unwrap()];
    let cell = |scale: f32| {
        let config =
            FontGridConfig::from_ghostty_config(&ghostty, ContentScale::new(scale).unwrap())
                .unwrap();
        let grid = FontGrid::new(&config).unwrap();
        (grid.metrics().cell_width, grid.metrics().cell_height)
    };
    let cell_at_96_dpi = |points: f32| {
        let grid = grid(DEJAVU, points);
        (grid.metrics().cell_width, grid.metrics().cell_height)
    };
    assert_eq!(cell(1.0), (10, 19));
    // Twice the resolution is twice the pixels per point, so it measures the face anew rather
    // than doubling the rounded cell.
    assert_eq!(cell(2.0), cell_at_96_dpi(24.0));
    assert_ne!(cell(2.0), (20, 38));
}

#[test]
fn resizing_relayouts_the_cell_and_invalidates_glyphs() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let before = grid
        .render_codepoint(u32::from('H'), FontStyle::Regular, None, text_options())
        .unwrap()
        .unwrap();
    let generation = grid.atlas_generation(AtlasKind::Grayscale);

    grid.set_size(FontSize::new(13.5, 96, 96).unwrap()).unwrap();

    // Ghostty 1.4.0 reports an 11x21 cell for DejaVu Sans Mono at 13.5 points.
    assert_eq!(
        (grid.metrics().cell_width, grid.metrics().cell_height),
        (11, 21)
    );
    assert!(grid.atlas_generation(AtlasKind::Grayscale) > generation);
    let after = grid
        .render_codepoint(u32::from('H'), FontStyle::Regular, None, text_options())
        .unwrap()
        .unwrap();
    assert!(after.region.height > before.region.height);
}

#[test]
fn styles_use_the_family_faces_and_fall_back_for_missing_codepoints() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let regular = grid
        .font_for_codepoint(u32::from('A'), FontStyle::Regular, None)
        .unwrap();
    let bold = grid
        .font_for_codepoint(u32::from('A'), FontStyle::Bold, None)
        .unwrap();
    assert_ne!(regular, bold);
    assert_eq!(bold.style(), FontStyle::Bold);
    assert_eq!(grid.family(bold).as_deref(), Some(DEJAVU));

    let ideograph = 0x6C34;
    let fallback = grid
        .font_for_codepoint(ideograph, FontStyle::Bold, None)
        .unwrap();
    assert_ne!(grid.family(fallback).as_deref(), Some(DEJAVU));
    assert!(grid.has_codepoint(fallback, ideograph, None));
    assert_eq!(
        grid.font_for_codepoint(ideograph, FontStyle::Regular, None),
        Some(fallback),
        "bold lookups reuse the regular fallback"
    );
}

#[test]
fn emoji_presentation_selects_the_embedded_emoji_fonts() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let grinning = 0x1F600;
    let font = grid
        .font_for_codepoint(grinning, FontStyle::Regular, None)
        .unwrap();
    assert_eq!(grid.family(font).as_deref(), Some(COLOR_EMOJI));
    let text_grinning = grid
        .font_for_codepoint(grinning, FontStyle::Regular, Some(Presentation::Text))
        .unwrap();
    assert_eq!(grid.family(text_grinning).as_deref(), Some("Noto Emoji"));

    let heart = 0x2764;
    let text_heart = grid
        .font_for_codepoint(heart, FontStyle::Regular, None)
        .unwrap();
    assert_eq!(grid.family(text_heart).as_deref(), Some(DEJAVU));
    let emoji_heart = grid
        .font_for_codepoint(heart, FontStyle::Regular, Some(Presentation::Emoji))
        .unwrap();
    assert_eq!(grid.family(emoji_heart).as_deref(), Some(COLOR_EMOJI));

    let rendered = grid
        .render_codepoint(
            grinning,
            FontStyle::Regular,
            None,
            GlyphRenderOptions {
                constraint: GlyphConstraint::NONE,
                constraint_span: CellSpan::Two,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(rendered.atlas, AtlasKind::Color);
    assert_eq!(rendered.presentation, Presentation::Emoji);
    assert_eq!(grid.atlas(AtlasKind::Color).format(), AtlasFormat::Rgba);
    let metrics = *grid.metrics();
    assert!(rendered.region.width <= 2 * metrics.cell_width);
    assert!(rendered.region.height <= metrics.cell_height);
}

#[test]
fn emoji_zwj_sequences_shape_to_one_glyph_in_their_wide_cell() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let mut shaper = Shaper::new(&[]);
    let technologist = ['\u{200D}', '\u{1F4BB}'];
    let row = [
        RowCell {
            base: Some('\u{1F469}'),
            extra: &technologist,
            width: CellWidth::Wide,
            style: CellStyle::default(),
        },
        RowCell {
            width: CellWidth::SpacerTail,
            ..RowCell::default()
        },
        RowCell {
            base: Some('x'),
            ..RowCell::default()
        },
    ];

    let runs = shape_row(&mut grid, &mut shaper, &row, RunBreaks::default());

    assert_eq!(
        runs.len(),
        2,
        "the emoji font and the text font form separate runs"
    );
    let (first_column, columns, glyphs) = &runs[0];
    assert_eq!((*first_column, *columns), (0, 2));
    assert_eq!(glyphs.len(), 1, "the ZWJ sequence ligates into one glyph");
    assert_eq!(glyphs[0].column, 0);
    assert_eq!(runs[1].2[0].column, 2);
}

// Ghostty creates a fallback's HarfBuzz font at the grid's size and only then resizes the
// FreeType face to match the primary, so layout tables keep the opening scale while advances
// follow the resize. HarfBuzz 8.3's `hb_ft` font, created for DejaVu Sans at 12 points before the
// face is resized to Liberation Mono's x-height (26.6 scale 1024, then 961), offsets this arrow 9
// pixels into its cell, and 18 at 24 points; a font created at the resized size gives 8 and 17.
// The same scale moves FreeMono's Devanagari vowel signs 3 and 4 pixels in Ghostty 1.4.0's
// `combining-marks` oracle reference.
#[test]
fn resized_fallbacks_position_marks_at_the_scale_they_opened_with() {
    if !installed(LIBERATION) || !installed(DEJAVU_SANS) {
        return;
    }
    let mut config = config(LIBERATION, 12.0);
    config.fallbacks = vec![FallbackFamily {
        family: DEJAVU_SANS.to_owned(),
        style: FontStyle::Regular,
        size_adjustment: SizeAdjustment::IcWidth,
    }];
    let mut grid = FontGrid::new(&config).unwrap();
    let mut shaper = Shaper::new(&[]);
    let arrow = ['\u{20D7}'];
    let row = [RowCell {
        base: Some('x'),
        extra: &arrow,
        ..RowCell::default()
    }];
    let fallback = grid
        .font_for_codepoint(0x20D7, FontStyle::Regular, None)
        .unwrap();
    assert_eq!(grid.family(fallback).as_deref(), Some(DEJAVU_SANS));
    let mut arrow_offset = |grid: &mut FontGrid| {
        let runs = shape_row(grid, &mut shaper, &row, RunBreaks::default());
        let (_, _, glyphs) = &runs[0];
        assert_eq!(glyphs.len(), 2, "the base and the arrow");
        glyphs[1].x_offset
    };

    assert_eq!(arrow_offset(&mut grid), 9);

    grid.set_size(FontSize::new(24.0, 96, 96).unwrap()).unwrap();
    assert_eq!(
        arrow_offset(&mut grid),
        18,
        "a resized grid shapes like a grid built at the new size"
    );
}

#[test]
fn sprite_characters_win_over_fonts_and_keep_their_codepoints() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let mut shaper = Shaper::new(&[]);
    // DejaVu Sans Mono has box-drawing glyphs, but Ghostty draws them as sprites.
    let corner = 0x250C;
    assert!(grid.has_codepoint(FontIndex::PRIMARY, corner, None));
    assert_eq!(
        grid.font_for_codepoint(corner, FontStyle::Regular, None),
        Some(FontIndex::SPRITE)
    );

    let runs = shape_row(
        &mut grid,
        &mut shaper,
        &cells("a┌─┐b"),
        RunBreaks::default(),
    );

    let spans: Vec<_> = runs
        .iter()
        .map(|(first, columns, _)| (*first, *columns))
        .collect();
    assert_eq!(spans, vec![(0, 1), (1, 3), (4, 1)]);
    let sprites: Vec<_> = runs[1]
        .2
        .iter()
        .map(|glyph| (glyph.column, glyph.glyph, glyph.x_offset))
        .collect();
    assert_eq!(
        sprites,
        vec![(1, 0x250C, 0), (2, 0x2500, 0), (3, 0x2510, 0)]
    );
}

#[test]
fn runs_break_at_the_cursor_style_changes_and_unjoined_ligatures() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let mut shaper = Shaper::new(&[]);

    let row = cells("abcdef");
    let breaks = RunBreaks {
        cursor_column: Some(2),
        selection: None,
    };
    let spans: Vec<_> = shape_row(&mut grid, &mut shaper, &row, breaks)
        .into_iter()
        .map(|(first, columns, _)| (first, columns))
        .collect();
    assert_eq!(spans, vec![(0, 2), (2, 1), (3, 3)]);

    let mut styled = cells("abcd");
    styled[2].style.font = FontStyle::Bold;
    styled[3].style.font = FontStyle::Bold;
    let spans: Vec<_> = shape_row(&mut grid, &mut shaper, &styled, RunBreaks::default())
        .into_iter()
        .map(|(first, columns, _)| (first, columns))
        .collect();
    assert_eq!(spans, vec![(0, 2), (2, 2)]);

    let spans: Vec<_> = shape_row(&mut grid, &mut shaper, &cells("fist"), RunBreaks::default())
        .into_iter()
        .map(|(first, columns, _)| (first, columns))
        .collect();
    assert_eq!(spans, vec![(0, 1), (1, 2), (3, 1)]);
}

#[test]
fn a_run_shaped_again_at_another_column_moves_its_glyphs_with_it() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let mut shaper = Shaper::new(&[]);
    let first = shape_row(&mut grid, &mut shaper, &cells("ab"), RunBreaks::default());

    let mut shifted = cells("xyab");
    shifted[0].style.invisible = true;
    shifted[1].style.invisible = true;
    let again = shape_row(&mut grid, &mut shaper, &shifted, RunBreaks::default());

    let moved: Vec<_> = first[0]
        .2
        .iter()
        .map(|glyph| ShapedGlyph {
            column: glyph.column + 2,
            ..*glyph
        })
        .collect();
    assert_eq!(again, vec![(2, 2, moved)]);
}

#[test]
fn ligatures_follow_the_configured_font_features() {
    if !installed(JETBRAINS) {
        return;
    }
    let mut grid = grid(JETBRAINS, 12.0);
    let row = cells("a->b");
    let glyph_ids = |shaper: &mut Shaper, grid: &mut FontGrid| -> Vec<u32> {
        shape_row(grid, shaper, &row, RunBreaks::default())
            .into_iter()
            .flat_map(|(_, _, glyphs)| glyphs.into_iter().map(|glyph| glyph.glyph))
            .collect()
    };
    let font = grid
        .font_for_codepoint(u32::from('-'), FontStyle::Regular, None)
        .unwrap();
    let hyphen = grid.glyph_index(font, u32::from('-')).unwrap().unwrap();
    let greater = grid.glyph_index(font, u32::from('>')).unwrap().unwrap();

    let ligated = glyph_ids(&mut Shaper::new(&[]), &mut grid);
    assert_eq!(ligated.len(), 4, "one glyph per cell");
    assert_ne!(ligated[1..3], [hyphen, greater], "calt joins the arrow");

    let disabled = FontFeature::from(config::FontFeature {
        tag: FontFeatureTag::try_new(*b"calt").unwrap(),
        value: 0,
    });
    let plain = glyph_ids(&mut Shaper::new(&[disabled]), &mut grid);
    assert_eq!(plain[1..3], [hyphen, greater]);
}

#[test]
fn full_atlases_grow_then_evict_and_reject_oversized_glyphs() {
    if !installed(DEJAVU) {
        return;
    }
    let mut config = config(DEJAVU, 12.0);
    config.atlas_limits = AtlasLimits::new(16, 32).unwrap();
    let mut grid = FontGrid::new(&config).unwrap();

    let mut placements = Vec::new();
    for character in 'A'..='Z' {
        let rendered = grid
            .render_codepoint(
                u32::from(character),
                FontStyle::Regular,
                None,
                text_options(),
            )
            .unwrap()
            .unwrap();
        placements.push((grid.atlas_generation(AtlasKind::Grayscale), rendered.region));
        let atlas = grid.atlas(AtlasKind::Grayscale);
        assert!(atlas.size() <= 32);
        assert!(rendered.region.x + rendered.region.width < atlas.size());
        assert!(rendered.region.y + rendered.region.height < atlas.size());
    }
    assert_eq!(grid.atlas(AtlasKind::Grayscale).size(), 32);
    let generation = grid.atlas_generation(AtlasKind::Grayscale);
    assert!(generation > 0, "26 glyphs cannot share a 32-pixel atlas");
    let current = placements
        .iter()
        .filter(|(placed, _)| *placed == generation)
        .count();
    assert!(current < placements.len());

    config.atlas_limits = AtlasLimits::new(8, 8).unwrap();
    let mut tiny = FontGrid::new(&config).unwrap();
    let oversized = tiny.render_codepoint(u32::from('W'), FontStyle::Regular, None, text_options());
    assert!(matches!(oversized, Err(RenderGlyphError::TooLarge { .. })));
}

#[test]
fn nerd_font_icons_come_from_the_embedded_symbols_and_fill_their_cells() {
    if !installed(DEJAVU) {
        return;
    }
    let mut grid = grid(DEJAVU, 12.0);
    let home = 0xF015;
    let font = grid
        .font_for_codepoint(home, FontStyle::Regular, None)
        .unwrap();
    assert_eq!(grid.family(font).as_deref(), Some(SYMBOLS));
    let constraint = mimux_terminal_renderer::glyph::symbol::constraint_for_codepoint(home);
    let metrics = *grid.metrics();
    let mut render = |span| {
        grid.render_codepoint(
            home,
            FontStyle::Regular,
            None,
            GlyphRenderOptions {
                constraint,
                constraint_span: span,
            },
        )
        .unwrap()
        .unwrap()
    };
    let one = render(CellSpan::One);
    let two = render(CellSpan::Two);
    // Ghostty's proportional Symbols Nerd Font covers the cells an icon may use, so it grows into
    // a following blank cell, and alone it may overhang its cell by a pixel of rounding.
    assert!(two.region.width > one.region.width);
    for (rendered, cells) in [(one, 1), (two, 2)] {
        let right = rendered.offset_x + i32::try_from(rendered.region.width).unwrap();
        assert!(rendered.offset_x >= 0);
        assert!(right <= i32::try_from(cells * metrics.cell_width).unwrap() + 1);
        assert!(rendered.offset_y <= i32::try_from(metrics.cell_height).unwrap());
    }
}
