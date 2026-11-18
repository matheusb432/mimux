//! The bridge from a tab's engine frame to the renderer: rebuilds the renderer's cells from the
//! frame's changed rows and maps the configuration onto the engine's defaults.
//!
//! The terminal window and the screenshot oracle share it, so both draw a frame the same way.

use mimux_models::{
    ghostty::config::{CursorStyle, GhosttyConfig},
    rgb_color::RgbColor,
};
use mimux_terminal_engine::{
    CellColor, CellStyle, CellWidth, CursorShape, FrameCursor, FrameImages, ImageLayer,
    RenderFrame, Rgb, StyleFlags, TerminalDefaults, UnderlineStyle,
};
use mimux_terminal_renderer::{
    cells::{
        self, CellBuilder, CellPosition, RebuildSummary, ScreenColors, ScreenCursor, ScreenState,
        SgrAttributes, SgrStyle, TerminalCells,
    },
    font::FontGrid,
    images::{self, TerminalImages},
    shape,
};

/// How the surface shows its cursor this frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CursorView {
    /// Whether the surface has keyboard focus; an unfocused cursor draws hollow.
    pub focused: bool,
    /// The blink phase from the caller's timer; `false` hides a blinking cursor.
    pub blink_visible: bool,
}

/// Rebuilds the rows of `frame` damaged since its damage was last cleared, or every row when
/// the renderer needs it, and takes the images it shows. The caller clears the frame's damage
/// afterwards, in the same lock that guarded this read.
pub fn rebuild_cells(
    cells: &mut TerminalCells,
    builder: &mut CellBuilder,
    grid: &mut FontGrid,
    frame: &RenderFrame,
    view: CursorView,
) -> RebuildSummary {
    cells.set_images(terminal_images(frame.images()));
    let colors = screen_colors(frame);
    let screen = ScreenState {
        columns: frame.columns(),
        rows: u16::try_from(frame.rows().len()).unwrap_or(u16::MAX),
        colors: &colors,
        cursor: screen_cursor(frame),
        fully_damaged: frame.is_fully_damaged(),
        focused: view.focused,
        cursor_blink_visible: view.blink_visible,
    };
    cells.rebuild(builder, grid, &screen, frame.damaged_rows(), |y, input| {
        let Some(row) = frame.rows().get(usize::from(y)) else {
            return;
        };
        for cell in row.cells() {
            input.push_cell(
                row.cell_text(cell),
                cell_width(cell.width()),
                sgr_style(cell.style()),
            );
        }
        input.select_columns(row.selected_columns());
    })
}

/// The engine defaults `config` selects: its colors, palette, and cursor style.
#[must_use]
pub fn terminal_defaults(config: &GhosttyConfig) -> TerminalDefaults {
    let mut palette = Box::new([None; 256]);
    for (index, color) in config.palette.iter() {
        palette[usize::from(index)] = Some(engine_rgb(color));
    }
    TerminalDefaults {
        foreground: engine_rgb(config.foreground),
        background: engine_rgb(config.background),
        cursor_color: match config.cursor_color {
            Some(mimux_models::ghostty::config::TerminalColor::Rgb(color)) => {
                Some(engine_rgb(color))
            }
            Some(_) | None => None,
        },
        palette,
        cursor_shape: match config.cursor_style {
            CursorStyle::Block => CursorShape::Block,
            CursorStyle::Bar => CursorShape::Bar,
            CursorStyle::Underline => CursorShape::Underline,
            CursorStyle::BlockHollow => CursorShape::BlockHollow,
        },
        // Ghostty blinks unless the configuration says otherwise.
        cursor_blinking: config.cursor_style_blink.unwrap_or(true),
        image_storage_bytes_max: config.image_storage_limit.bytes(),
        clipboard_write_bytes_max: config.clipboard_write_limit.bytes_max(),
    }
}

/// The frame's placements and the pixels they draw, sharing the frame's pixels.
fn terminal_images(frame: &FrameImages) -> TerminalImages {
    let placements: Vec<_> = frame
        .placements()
        .iter()
        .map(|placement| images::ImagePlacement {
            image: placement.image.get(),
            layer: match placement.layer {
                ImageLayer::BelowBackground => images::ImageLayer::BelowBackground,
                ImageLayer::BelowText => images::ImageLayer::BelowText,
                ImageLayer::AboveText => images::ImageLayer::AboveText,
            },
            cell: [placement.column, placement.row],
            cell_offset: placement.cell_offset,
            size: placement.size,
            source: placement.source,
        })
        .collect();
    let pixels = frame
        .placements()
        .iter()
        .filter_map(|placement| {
            let pixels = frame.pixels(placement.image)?;
            Some((
                placement.image.get(),
                images::ImagePixels {
                    generation: pixels.generation(),
                    width: pixels.width(),
                    height: pixels.height(),
                    rgba: std::sync::Arc::clone(pixels.rgba()),
                },
            ))
        })
        .collect();
    TerminalImages { placements, pixels }
}

fn screen_colors(frame: &RenderFrame) -> ScreenColors {
    ScreenColors {
        foreground: rgb(frame.foreground()),
        background: rgb(frame.background()),
        palette: frame.palette().map(rgb),
    }
}

fn screen_cursor(frame: &RenderFrame) -> ScreenCursor {
    let FrameCursor {
        position,
        visible,
        blinking,
        shape: cursor_shape,
        color,
    } = frame.cursor();
    let cell = position.and_then(|position| {
        frame
            .rows()
            .get(usize::from(position.row))?
            .cells()
            .get(usize::from(position.column))
            .copied()
    });
    ScreenCursor {
        position: position.map(|position| CellPosition {
            column: position.column,
            row: position.row,
        }),
        visible,
        blinking,
        shape: match cursor_shape {
            CursorShape::Block => cells::CursorShape::Block,
            CursorShape::BlockHollow => cells::CursorShape::BlockHollow,
            CursorShape::Bar => cells::CursorShape::Bar,
            CursorShape::Underline => cells::CursorShape::Underline,
        },
        color: color.map(rgb),
        cell_style: cell.map_or_default(|cell| sgr_style(cell.style())),
        cell_width: cell.map_or(shape::CellWidth::Narrow, |cell| cell_width(cell.width())),
    }
}

fn sgr_style(style: CellStyle) -> SgrStyle {
    let attributes = [
        (StyleFlags::BOLD, SgrAttributes::BOLD),
        (StyleFlags::ITALIC, SgrAttributes::ITALIC),
        (StyleFlags::FAINT, SgrAttributes::FAINT),
        (StyleFlags::INVERSE, SgrAttributes::INVERSE),
        (StyleFlags::INVISIBLE, SgrAttributes::INVISIBLE),
        (StyleFlags::STRIKETHROUGH, SgrAttributes::STRIKETHROUGH),
        (StyleFlags::OVERLINE, SgrAttributes::OVERLINE),
    ]
    .into_iter()
    .filter(|(flag, _)| style.flags.contains(*flag))
    .fold(SgrAttributes::empty(), |attributes, (_, attribute)| {
        attributes | attribute
    });
    SgrStyle {
        foreground: cell_color(style.foreground),
        background: cell_color(style.background),
        underline_color: cell_color(style.underline_color),
        underline: match style.underline {
            UnderlineStyle::None => cells::UnderlineStyle::None,
            UnderlineStyle::Single => cells::UnderlineStyle::Single,
            UnderlineStyle::Double => cells::UnderlineStyle::Double,
            UnderlineStyle::Curly => cells::UnderlineStyle::Curly,
            UnderlineStyle::Dotted => cells::UnderlineStyle::Dotted,
            UnderlineStyle::Dashed => cells::UnderlineStyle::Dashed,
        },
        attributes,
    }
}

fn cell_color(color: CellColor) -> cells::CellColor {
    match color {
        CellColor::Default => cells::CellColor::Default,
        CellColor::Palette(index) => cells::CellColor::Palette(index),
        CellColor::Rgb(color) => cells::CellColor::Rgb(rgb(color)),
    }
}

fn cell_width(width: CellWidth) -> shape::CellWidth {
    match width {
        CellWidth::Narrow => shape::CellWidth::Narrow,
        CellWidth::Wide => shape::CellWidth::Wide,
        CellWidth::SpacerTail => shape::CellWidth::SpacerTail,
        CellWidth::SpacerHead => shape::CellWidth::SpacerHead,
    }
}

fn rgb(color: Rgb) -> RgbColor {
    RgbColor::from_rgb(color.red, color.green, color.blue)
}

fn engine_rgb(color: RgbColor) -> Rgb {
    let [red, green, blue] = color.components();
    Rgb { red, green, blue }
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU16, NonZeroU32};

    use mimux_models::ghostty::config::TerminalColor;
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout, TerminalEngine,
    };
    use mimux_terminal_renderer::{
        cells::CellSettings,
        font::{FontGridConfig, FontSize},
        shape::Shaper,
    };

    use super::*;

    #[test]
    fn rebuilds_only_the_rows_the_engine_damaged() {
        let size = FontSize::new(12.0, 96, 96).unwrap();
        let mut grid = match FontGrid::new(&FontGridConfig::new(size)) {
            Ok(grid) => grid,
            Err(error) => {
                eprintln!("skipping: no font for the cell rebuild: {error}");
                return;
            }
        };
        let mut engine = TerminalEngine::new(EngineOptions {
            layout: SurfaceLayout {
                grid: GridSize::new(NonZeroU16::new(10).unwrap(), NonZeroU16::new(3).unwrap()),
                cell: CellPixelSize::new(
                    NonZeroU32::new(10).unwrap(),
                    NonZeroU32::new(20).unwrap(),
                ),
                padding: Padding::default(),
            },
            scrollback_bytes_max: 0,
        })
        .unwrap();
        let mut builder = CellBuilder::new(CellSettings::default(), Shaper::new(&[]));
        let mut cells = TerminalCells::new();
        let mut frame = RenderFrame::default();
        let view = CursorView {
            focused: true,
            blink_visible: true,
        };
        engine.feed(b"one\r\ntwo\r\n");
        engine.update_frame(&mut frame).unwrap();

        let first = rebuild_cells(&mut cells, &mut builder, &mut grid, &frame, view);
        assert!(first.full);
        assert_eq!(first.rows_rebuilt, 3);
        frame.clear_damage();

        engine.feed(b"\x1b[1;1HONE\x1b[3;1H");
        engine.update_frame(&mut frame).unwrap();
        let second = rebuild_cells(&mut cells, &mut builder, &mut grid, &frame, view);
        assert!(!second.full);
        // The edited row and the cursor's row, but not the untouched middle row.
        assert_eq!(frame.damaged_rows().collect::<Vec<_>>(), [0, 2]);
        assert_eq!(second.rows_rebuilt, 2);
    }

    #[test]
    fn only_a_fixed_cursor_color_becomes_the_engine_default() {
        let fixed = RgbColor::from_rgb(0xe8, 0xc0, 0x6a);
        let mut config = GhosttyConfig {
            cursor_color: Some(TerminalColor::Rgb(fixed)),
            ..GhosttyConfig::default()
        };
        let defaults = terminal_defaults(&config);
        assert_eq!(defaults.cursor_color, Some(engine_rgb(fixed)));
        assert!(defaults.cursor_blinking);

        config.cursor_color = Some(TerminalColor::CellForeground);
        config.cursor_style_blink = Some(false);
        let defaults = terminal_defaults(&config);
        assert_eq!(defaults.cursor_color, None);
        assert!(!defaults.cursor_blinking);
    }
}
