//! Shaping and rasterizing a full terminal screen through the native renderer's font grid.

#[cfg(target_os = "linux")]
#[expect(
    clippy::expect_used,
    reason = "a missing benchmark font or a failed render must abort the measurement"
)]
mod linux {
    use std::{hint::black_box, time::Duration};

    use criterion::{BatchSize, Criterion};
    use mimux_models::ghostty::{FontFamily, config::GhosttyConfig};
    use mimux_terminal_renderer::{
        font::{ContentScale, FontGrid, FontGridConfig, FontIndex, GlyphRenderOptions},
        glyph::{constraint::CellSpan, symbol::constraint_for_codepoint},
        shape::{RowCell, RunBreaks, ShapedGlyph, Shaper},
    };

    const FAMILY: &str = "DejaVu Sans Mono";
    const COLUMNS: usize = 200;
    const ROWS: usize = 50;
    const SOURCE: &str = "fn render(frame: &mut Frame<'_>) -> Result<(), Error> { let total = cells.iter().map(|c| c.width as u64).sum::<u64>(); /* 0x1F => {} */ }";

    fn screen() -> Vec<Vec<RowCell<'static>>> {
        let characters: Vec<char> = SOURCE.chars().collect();
        (0..ROWS)
            .map(|row| {
                (0..COLUMNS)
                    .map(|column| RowCell {
                        base: Some(characters[(row * 7 + column) % characters.len()]),
                        ..RowCell::default()
                    })
                    .collect()
            })
            .collect()
    }

    /// The grid for a Ghostty configuration naming only the family, at 12 points and 96 DPI.
    fn grid() -> FontGrid {
        let mut ghostty = GhosttyConfig::default();
        ghostty.font_family.regular =
            vec![FontFamily::try_new(FAMILY.to_owned()).expect("valid family")];
        let config = FontGridConfig::from_ghostty_config(&ghostty, ContentScale::UNSCALED)
            .expect("valid size");
        FontGrid::new(&config).expect("the benchmark font grid loads")
    }

    /// Shapes every row and places every glyph, returning the glyph count.
    fn draw(grid: &mut FontGrid, shaper: &mut Shaper, screen: &[Vec<RowCell<'_>>]) -> usize {
        let mut glyphs = 0;
        for row in screen {
            let mut runs = shaper.runs(row, RunBreaks::default());
            while let Some(run) = runs.next(grid).expect("rows shape") {
                glyphs += place(grid, row, run.font, run.glyphs);
            }
        }
        glyphs
    }

    fn place(
        grid: &mut FontGrid,
        row: &[RowCell<'_>],
        font: FontIndex,
        glyphs: &[ShapedGlyph],
    ) -> usize {
        for glyph in glyphs {
            let codepoint = row[glyph.column].base.map_or(0x20, u32::from);
            let options = GlyphRenderOptions {
                constraint: constraint_for_codepoint(codepoint),
                constraint_span: CellSpan::One,
            };
            black_box(
                grid.render_glyph(font, glyph.glyph, options)
                    .expect("glyphs render"),
            );
        }
        glyphs.len()
    }

    pub fn terminal_glyphs(criterion: &mut Criterion) {
        let screen = screen();
        let mut warm = grid();
        let mut shaper = Shaper::new(&[]);
        let glyphs = draw(&mut warm, &mut shaper, &screen);
        assert_eq!(glyphs, COLUMNS * ROWS);

        criterion.bench_function("screen/shape-and-place/warm", |bench| {
            bench.iter(|| black_box(draw(&mut warm, &mut shaper, &screen)));
        });
        criterion.bench_function("screen/shape-and-rasterize/cold", |bench| {
            bench.iter_batched(
                || (grid(), Shaper::new(&[])),
                |(mut grid, mut shaper)| black_box(draw(&mut grid, &mut shaper, &screen)),
                BatchSize::LargeInput,
            );
        });
    }

    pub fn config() -> Criterion {
        Criterion::default().measurement_time(Duration::from_secs(5))
    }
}

#[cfg(target_os = "linux")]
criterion::criterion_group! {
    name = benches;
    config = linux::config();
    targets = linux::terminal_glyphs
}

#[cfg(target_os = "linux")]
criterion::criterion_main!(benches);

#[cfg(not(target_os = "linux"))]
fn main() {}
