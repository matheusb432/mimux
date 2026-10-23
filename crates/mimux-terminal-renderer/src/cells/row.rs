//! Building one row's backgrounds and text instances, and the cursor instance.

use mimux_models::{ghostty::config::TerminalColor, rgb_color::RgbColor};

use super::{
    CellBackground, CellText, CursorUniforms,
    screen::{
        CursorShape, RowInput, ScreenColors, ScreenCursor, ScreenState, SgrAttributes, SgrStyle,
        UnderlineStyle,
    },
    settings::CellSettings,
};
use crate::{
    font::{AtlasKind, FontGrid, FontIndex, FontStyle, GlyphRenderOptions, RenderedGlyph},
    glyph::{
        constraint::CellSpan,
        symbol::{NeighborCell, constraint_for_codepoint, constraint_span, is_graphics_element},
    },
    shape::{self, CellWidth, RowCell, RunBreaks, ShapedGlyph, Shaper},
    sprite::{Sprite, SpriteCodepoint},
};

const FULL_BLOCK: char = '\u{2588}';
const OPAQUE: u8 = u8::MAX;

/// A shaped glyph and the face that renders it.
#[derive(Clone, Copy, Debug)]
pub(super) struct RowGlyph {
    font: FontIndex,
    glyph: ShapedGlyph,
}

pub(super) struct RowContext<'a> {
    pub(super) grid: &'a mut FontGrid,
    pub(super) shaper: &'a mut Shaper,
    pub(super) settings: &'a CellSettings,
    pub(super) colors: &'a ScreenColors,
    pub(super) glyphs: &'a mut Vec<RowGlyph>,
}

pub(super) struct RowTarget<'a> {
    pub(super) y: u16,
    pub(super) cursor_column: Option<u16>,
    pub(super) backgrounds: &'a mut [CellBackground],
    pub(super) foregrounds: &'a mut Vec<CellText>,
}

/// Whether a cell takes the selection colors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Selected {
    No,
    Yes,
}

/// Fills a cleared row: each cell's background, then its underline and overline, its glyphs,
/// and its strikethrough, in Ghostty's order so decorations layer the same way.
pub(super) fn build_row(context: &mut RowContext<'_>, row: &RowInput, target: &mut RowTarget<'_>) {
    let columns = target.backgrounds.len().min(row.cells.len());
    shape_row(context, row, target, columns);
    let mut next_glyph = 0;
    for (x, cell) in row.cells.iter().take(columns).enumerate() {
        let paint = CellPaint::new(context.settings, context.colors, row, x);
        target.backgrounds[x] = paint.background;
        if cell.style.has(SgrAttributes::INVISIBLE) {
            continue;
        }
        let position = [u16::try_from(x).unwrap_or(u16::MAX), target.y];
        if let Some(sprite) = underline_sprite(cell.style.underline) {
            let color = cell
                .style
                .underline_rgb(context.colors)
                .unwrap_or(paint.foreground);
            push_sprite(
                context.grid,
                target,
                sprite,
                position,
                with_alpha(color, paint.alpha),
            );
        }
        let foreground = with_alpha(paint.foreground, paint.alpha);
        if cell.style.has(SgrAttributes::OVERLINE) {
            push_sprite(context.grid, target, Sprite::Overline, position, foreground);
        }
        next_glyph = push_glyphs(context, row, target, x, foreground, next_glyph);
        if cell.style.has(SgrAttributes::STRIKETHROUGH) {
            push_sprite(
                context.grid,
                target,
                Sprite::Strikethrough,
                position,
                foreground,
            );
        }
    }
}

/// A cell's resolved colors.
struct CellPaint {
    background: CellBackground,
    foreground: RgbColor,
    /// Alpha of the text and decorations.
    alpha: u8,
}

impl CellPaint {
    fn new(settings: &CellSettings, colors: &ScreenColors, row: &RowInput, x: usize) -> Self {
        let cell = &row.cells[x];
        let style = &cell.style;
        let selection_column = match cell.width {
            CellWidth::SpacerTail => x.saturating_sub(1),
            CellWidth::Narrow | CellWidth::Wide | CellWidth::SpacerHead => x,
        };
        let selected = if row.is_selected(selection_column) {
            Selected::Yes
        } else {
            Selected::No
        };
        let explicit_background = style.background_rgb(colors).is_some();
        let background_alpha = if selected == Selected::Yes || style.has(SgrAttributes::INVERSE) {
            OPAQUE
        } else if explicit_background && settings.background_opacity_cells {
            settings.cell_background_alpha()
        } else if explicit_background {
            OPAQUE
        } else {
            0
        };
        let background = cell_background(
            settings,
            colors,
            style,
            selected,
            cell.base == Some(FULL_BLOCK),
        );
        Self {
            background: with_alpha(background.unwrap_or(colors.background), background_alpha),
            foreground: cell_foreground(settings, colors, style, selected),
            alpha: if style.has(SgrAttributes::FAINT) {
                settings.faint_alpha
            } else {
                OPAQUE
            },
        }
    }
}

fn push_sprite(
    grid: &mut FontGrid,
    target: &mut RowTarget<'_>,
    sprite: Sprite,
    position: [u16; 2],
    color: [u8; 4],
) {
    target.foregrounds.extend(sprite_instance(
        grid,
        sprite,
        CellSpan::One,
        position,
        color,
    ));
}

/// Adds the shaped glyphs drawn from cell `x`, starting the search at `next`; returns where
/// the next cell's search starts.
fn push_glyphs(
    context: &mut RowContext<'_>,
    row: &RowInput,
    target: &mut RowTarget<'_>,
    x: usize,
    color: [u8; 4],
    mut next: usize,
) -> usize {
    let cell = &row.cells[x];
    let codepoint = cell.base.map_or(0, u32::from);
    let grid_columns = target.backgrounds.len();
    let options = GlyphRenderOptions {
        constraint: constraint_for_codepoint(codepoint),
        constraint_span: constraint_span(
            codepoint,
            cell.width == CellWidth::Wide,
            neighbor(row, x.checked_sub(1)),
            neighbor(row, Some(x + 1).filter(|column| *column < grid_columns)),
        ),
    };
    let position = [u16::try_from(x).unwrap_or(u16::MAX), target.y];
    while context
        .glyphs
        .get(next)
        .is_some_and(|glyph| glyph.glyph.column < x)
    {
        next += 1;
    }
    while let Some(glyph) = context
        .glyphs
        .get(next)
        .filter(|glyph| glyph.glyph.column == x)
        .copied()
    {
        next += 1;
        let rendered = if glyph.font == FontIndex::SPRITE {
            let Some(codepoint) = SpriteCodepoint::new(glyph.glyph.glyph) else {
                continue;
            };
            let span = if cell.width == CellWidth::Wide {
                CellSpan::Two
            } else {
                CellSpan::One
            };
            context
                .grid
                .render_sprite(Sprite::Codepoint(codepoint), span)
        } else {
            context
                .grid
                .render_glyph(glyph.font, glyph.glyph.glyph, options)
        };
        match rendered {
            Ok(rendered) => target.foregrounds.extend(glyph_instance(
                &rendered,
                glyph.glyph,
                position,
                color,
                is_graphics_element(codepoint),
            )),
            Err(error) => {
                tracing::warn!(%error, row = target.y, column = x, "rendering a glyph failed");
            }
        }
    }
    next
}

/// Shapes every run of the row into `context.glyphs`.
fn shape_row(context: &mut RowContext<'_>, row: &RowInput, target: &RowTarget<'_>, columns: usize) {
    context.glyphs.clear();
    let cells: Vec<RowCell<'_>> = row
        .cells
        .iter()
        .take(columns)
        .map(|cell| RowCell {
            base: cell.base,
            extra: row.extra(cell),
            width: cell.width,
            style: shape::CellStyle {
                font: FontStyle::from_attributes(
                    cell.style.has(SgrAttributes::BOLD),
                    cell.style.has(SgrAttributes::ITALIC),
                ),
                invisible: cell.style.has(SgrAttributes::INVISIBLE),
                appearance_key: appearance_key(&cell.style),
            },
        })
        .collect();
    let breaks = RunBreaks {
        cursor_column: target.cursor_column.map(usize::from),
        selection: row
            .selection
            .map(|(first, last)| (usize::from(first), usize::from(last))),
    };
    let mut runs = context.shaper.runs(&cells, breaks);
    loop {
        match runs.next(context.grid) {
            Ok(Some(run)) => {
                let font = run.font;
                context
                    .glyphs
                    .extend(run.glyphs.iter().map(|glyph| RowGlyph {
                        font,
                        glyph: *glyph,
                    }));
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, row = target.y, "shaping a terminal row failed");
                break;
            }
        }
    }
}

/// Equal for styles that may share a shaping run: everything but the background, as Ghostty
/// compares styles when splitting runs.
fn appearance_key(style: &SgrStyle) -> u64 {
    fn color_bits(color: super::CellColor) -> u64 {
        match color {
            super::CellColor::Default => 0,
            super::CellColor::Palette(index) => 1 << 24 | u64::from(index),
            super::CellColor::Rgb(color) => {
                let [red, green, blue] = color.components();
                2 << 24 | u64::from(red) << 16 | u64::from(green) << 8 | u64::from(blue)
            }
        }
    }
    let underline = match style.underline {
        UnderlineStyle::None => 0,
        UnderlineStyle::Single => 1,
        UnderlineStyle::Double => 2,
        UnderlineStyle::Curly => 3,
        UnderlineStyle::Dotted => 4,
        UnderlineStyle::Dashed => 5,
    };
    color_bits(style.foreground)
        | color_bits(style.underline_color) << 26
        | underline << 52
        | u64::from(style.attributes.bits()) << 56
}

fn neighbor(row: &RowInput, column: Option<usize>) -> NeighborCell {
    match column.map(|column| row.cells.get(column)) {
        None => NeighborCell::Edge,
        Some(None | Some(super::screen::InputCell { base: None, .. })) => NeighborCell::Empty,
        Some(Some(cell)) => NeighborCell::Codepoint(cell.base.map_or(0, u32::from)),
    }
}

/// The cell's background color before alpha; `None` keeps the surface color.
fn cell_background(
    settings: &CellSettings,
    colors: &ScreenColors,
    style: &SgrStyle,
    selected: Selected,
    covering: bool,
) -> Option<RgbColor> {
    let inverse = style.has(SgrAttributes::INVERSE);
    let background = style.background_rgb(colors);
    let foreground = style.foreground_rgb(colors);
    match selected {
        Selected::Yes => match settings.selection_background {
            Some(TerminalColor::Rgb(color)) => Some(color),
            Some(TerminalColor::CellForeground) => {
                if inverse {
                    background
                } else {
                    Some(foreground)
                }
            }
            Some(TerminalColor::CellBackground) => {
                if inverse {
                    Some(foreground)
                } else {
                    background
                }
            }
            None => Some(colors.foreground),
        },
        // A full block covers the cell, so its color fills the background too, which keeps
        // padding extension seamless.
        Selected::No if inverse != covering => Some(foreground),
        Selected::No => background,
    }
}

fn cell_foreground(
    settings: &CellSettings,
    colors: &ScreenColors,
    style: &SgrStyle,
    selected: Selected,
) -> RgbColor {
    let inverse = style.has(SgrAttributes::INVERSE);
    let background = style.background_rgb(colors).unwrap_or(colors.background);
    let foreground = style.foreground_rgb(colors);
    match selected {
        Selected::Yes => match settings.selection_foreground {
            Some(TerminalColor::Rgb(color)) => color,
            Some(TerminalColor::CellForeground) => {
                if inverse {
                    background
                } else {
                    foreground
                }
            }
            Some(TerminalColor::CellBackground) => {
                if inverse {
                    foreground
                } else {
                    background
                }
            }
            None => colors.background,
        },
        Selected::No if inverse => background,
        Selected::No => foreground,
    }
}

fn underline_sprite(style: UnderlineStyle) -> Option<Sprite> {
    match style {
        UnderlineStyle::None => None,
        UnderlineStyle::Single => Some(Sprite::Underline),
        UnderlineStyle::Double => Some(Sprite::UnderlineDouble),
        UnderlineStyle::Curly => Some(Sprite::UnderlineCurly),
        UnderlineStyle::Dotted => Some(Sprite::UnderlineDotted),
        UnderlineStyle::Dashed => Some(Sprite::UnderlineDashed),
    }
}

pub(super) fn sprite_instance(
    grid: &mut FontGrid,
    sprite: Sprite,
    span: CellSpan,
    grid_position: [u16; 2],
    color: [u8; 4],
) -> Option<CellText> {
    match grid.render_sprite(sprite, span) {
        Ok(rendered) => Some(CellText {
            glyph_position: [rendered.region.x, rendered.region.y],
            glyph_size: [rendered.region.width, rendered.region.height],
            bearings: [bearing(rendered.offset_x), bearing(rendered.offset_y)],
            grid_position,
            color,
            atlas: CellText::ATLAS_GRAYSCALE,
            flags: 0,
            padding: [0; 2],
        }),
        Err(error) => {
            tracing::warn!(%error, ?sprite, "rendering a sprite failed");
            None
        }
    }
}

/// A glyph's instance; `None` for glyphs that draw nothing.
fn glyph_instance(
    rendered: &RenderedGlyph,
    glyph: ShapedGlyph,
    grid_position: [u16; 2],
    color: [u8; 4],
    graphics_element: bool,
) -> Option<CellText> {
    if rendered.region.width == 0 || rendered.region.height == 0 {
        return None;
    }
    Some(CellText {
        glyph_position: [rendered.region.x, rendered.region.y],
        glyph_size: [rendered.region.width, rendered.region.height],
        bearings: [
            bearing(rendered.offset_x.saturating_add(glyph.x_offset)),
            bearing(rendered.offset_y.saturating_add(glyph.y_offset)),
        ],
        grid_position,
        color,
        atlas: match rendered.atlas {
            AtlasKind::Grayscale => CellText::ATLAS_GRAYSCALE,
            AtlasKind::Color => CellText::ATLAS_COLOR,
        },
        flags: if graphics_element {
            CellText::NO_MIN_CONTRAST
        } else {
            0
        },
        padding: [0; 2],
    })
}

pub(super) fn bearing(offset: i32) -> i16 {
    i16::try_from(offset).unwrap_or(if offset < 0 { i16::MIN } else { i16::MAX })
}

fn with_alpha(color: RgbColor, alpha: u8) -> [u8; 4] {
    let [red, green, blue] = color.components();
    [red, green, blue, alpha]
}

/// Ghostty's heuristic against extending a row into the padding: a cell with the default
/// background, or a Powerline glyph that must end exactly at the cell edge.
pub(super) fn never_extends_background(row: &RowInput, colors: &ScreenColors) -> bool {
    row.cells.iter().any(|cell| {
        let powerline = cell.base.is_some_and(
            |base| matches!(u32::from(base), 0xE0B0..=0xE0C8 | 0xE0CA | 0xE0CC..=0xE0D2 | 0xE0D4),
        );
        powerline
            || cell
                .style
                .background_rgb(colors)
                .is_none_or(|background| background == colors.background)
    })
}

/// The cursor's instance and, for a block cursor, the values the text shader reads.
pub(super) struct CursorBuild {
    pub(super) instance: CellText,
    pub(super) uniforms: Option<CursorUniforms>,
}

/// The cursor shape to draw, or `None` when the cursor is hidden: off-screen, hidden by the
/// program, or in the hidden blink phase. An unfocused surface always shows a hollow block.
pub(super) fn cursor_shape(screen: &ScreenState<'_>) -> Option<CursorShape> {
    let cursor = &screen.cursor;
    cursor.position?;
    if !cursor.visible {
        return None;
    }
    if !screen.focused {
        return Some(CursorShape::BlockHollow);
    }
    if cursor.blinking && !screen.cursor_blink_visible {
        return None;
    }
    Some(cursor.shape)
}

pub(super) fn build_cursor(
    settings: &CellSettings,
    grid: &mut FontGrid,
    screen: &ScreenState<'_>,
) -> Option<CursorBuild> {
    let cursor = &screen.cursor;
    let position = cursor
        .position
        .filter(|position| position.column < screen.columns && position.row < screen.rows)?;
    let shape = cursor_shape(screen)?;
    let colors = screen.colors;
    let color = cursor
        .color
        .or_else(|| follow_cell(settings.cursor_color, cursor, colors))
        .unwrap_or(colors.foreground);
    let (wide, column) = match cursor.cell_width {
        CellWidth::SpacerTail => (true, position.column.saturating_sub(1)),
        CellWidth::Wide => (true, position.column),
        CellWidth::Narrow | CellWidth::SpacerHead => (false, position.column),
    };
    let alpha = if screen.focused {
        settings.cursor_alpha
    } else {
        OPAQUE
    };
    let sprite = match shape {
        CursorShape::Block => Sprite::CursorRect,
        CursorShape::BlockHollow => Sprite::CursorHollowRect,
        CursorShape::Bar => Sprite::CursorBar,
        CursorShape::Underline => Sprite::CursorUnderline,
    };
    let span = if wide { CellSpan::Two } else { CellSpan::One };
    let mut instance = sprite_instance(
        grid,
        sprite,
        span,
        [column, position.row],
        with_alpha(color, alpha),
    )?;
    instance.flags = CellText::IS_CURSOR_GLYPH;
    let uniforms = (shape == CursorShape::Block).then(|| CursorUniforms {
        position: [column, position.row],
        color: with_alpha(
            follow_cell(settings.cursor_text, cursor, colors).unwrap_or(colors.background),
            OPAQUE,
        ),
        wide,
    });
    Some(CursorBuild { instance, uniforms })
}

/// A configured cursor color, resolving colors that follow the cell under the cursor.
fn follow_cell(
    color: Option<TerminalColor>,
    cursor: &ScreenCursor,
    colors: &ScreenColors,
) -> Option<RgbColor> {
    let style = &cursor.cell_style;
    let inverse = style.has(SgrAttributes::INVERSE);
    let foreground = style.foreground_rgb(colors);
    let background = style.background_rgb(colors).unwrap_or(colors.background);
    match color? {
        TerminalColor::Rgb(color) => Some(color),
        TerminalColor::CellForeground => Some(if inverse { background } else { foreground }),
        TerminalColor::CellBackground => Some(if inverse { foreground } else { background }),
    }
}
