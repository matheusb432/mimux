//! One native terminal frame: rebuilding a 200×50 screen's cells from an engine frame and
//! drawing them with the OpenGL passes, on a headless context.

#[cfg(target_os = "linux")]
#[expect(
    clippy::expect_used,
    reason = "a missing benchmark font, context, or failed render must abort the measurement"
)]
mod linux {
    use std::{
        fmt::Write as _,
        hint::black_box,
        num::{NonZeroU16, NonZeroU32},
        time::{Duration, Instant},
    };

    use criterion::{BatchSize, Criterion};
    use glow::HasContext as _;
    use mimux_gui::{
        headless_gl::{HeadlessGl, OffscreenTarget},
        terminal_cells::{CursorView, rebuild_cells},
    };
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SurfaceLayout, TerminalEngine,
    };
    use mimux_terminal_renderer::{
        cells::{CellBuilder, CellSettings, TerminalCells},
        font::{FontGrid, FontGridConfig, FontSize},
        opengl::{
            CellFrame, CellRenderer, GLASS_PANES_MAX, ShaderClock, SurfaceGeometry, SurfacePadding,
        },
        shape::Shaper,
    };

    const FAMILY: &str = "DejaVu Sans Mono";
    const COLUMNS: u16 = 200;
    const ROWS: u16 = 50;
    const PADDING: u32 = 4;
    const SOURCE: &str = "fn render(frame: &mut Frame<'_>) -> Result<(), Error> { let total = cells.iter().map(|c| c.width as u64).sum::<u64>(); /* 0x1F => {} */ }";
    const VIEW: CursorView = CursorView {
        focused: true,
        blink_visible: true,
    };

    fn grid() -> FontGrid {
        let mut config = FontGridConfig::new(FontSize::new(12.0, 96, 96).expect("valid size"));
        config.regular.families = vec![FAMILY.to_owned()];
        FontGrid::new(&config).expect("the benchmark font grid loads")
    }

    fn builder() -> CellBuilder {
        CellBuilder::new(CellSettings::default(), Shaper::new(&[]))
    }

    /// Source text in eight-column runs of changing colors, with bold and underlined runs.
    fn stream(text: Text) -> Vec<u8> {
        let characters: Vec<char> = SOURCE.chars().collect();
        let rows: Vec<String> = (0..usize::from(ROWS))
            .map(|row| row_text(&characters, row, text))
            .collect();
        let mut stream = rows.join("\r\n");
        stream.push_str("\x1b[0m\x1b[25;100H");
        stream.into_bytes()
    }

    fn row_text(characters: &[char], row: usize, styling: Text) -> String {
        let mut text = String::new();
        for column in 0..usize::from(COLUMNS) {
            if styling == Text::Colored && column % 8 == 0 {
                let run = (row + column / 8) % 12;
                let attribute = match run {
                    0 => "1;",
                    5 => "4;",
                    _ => "",
                };
                let _ = write!(text, "\x1b[0;{attribute}3{}m", run % 8);
            }
            text.push(characters[(row * 7 + column) % characters.len()]);
        }
        text
    }

    struct Screen {
        engine: TerminalEngine,
        frame: RenderFrame,
        layout: SurfaceLayout,
    }

    /// Whether the screen's text changes colors every eight columns, as highlighted code does,
    /// or is one plain run per row.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Text {
        Colored,
        Plain,
    }

    fn screen(grid: &FontGrid, text: Text) -> Screen {
        let metrics = grid.metrics();
        let layout = SurfaceLayout {
            grid: GridSize::new(
                NonZeroU16::new(COLUMNS).expect("columns"),
                NonZeroU16::new(ROWS).expect("rows"),
            ),
            cell: CellPixelSize::new(
                NonZeroU32::new(metrics.cell_width).expect("cell width"),
                NonZeroU32::new(metrics.cell_height).expect("cell height"),
            ),
            padding: Padding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING,
            },
        };
        let mut engine = TerminalEngine::new(EngineOptions {
            layout,
            scrollback_bytes_max: 0,
        })
        .expect("the engine starts");
        engine.feed(&stream(text));
        let mut frame = RenderFrame::default();
        engine.update_frame(&mut frame).expect("the frame updates");
        Screen {
            engine,
            frame,
            layout,
        }
    }

    fn screen_frame(grid: &FontGrid, text: Text) -> RenderFrame {
        screen(grid, text).frame
    }

    fn surface(layout: SurfaceLayout) -> SurfaceGeometry {
        SurfaceGeometry {
            width: u32::from(COLUMNS) * layout.cell.width() + 2 * PADDING,
            height: u32::from(ROWS) * layout.cell.height() + 2 * PADDING,
            padding: SurfacePadding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING,
            },
        }
    }

    pub fn terminal_frame(criterion: &mut Criterion) {
        let mut grid = grid();
        let mut builder = builder();
        let screen = screen(&grid, Text::Colored);
        let plain = screen_frame(&grid, Text::Plain);
        let frame = &screen.frame;
        let warm = rebuild_cells(
            &mut TerminalCells::new(),
            &mut builder,
            &mut grid,
            frame,
            VIEW,
        );
        assert_eq!(warm.rows_rebuilt, usize::from(ROWS));

        criterion.bench_function("frame/rebuild/warm", |bench| {
            bench.iter_batched(
                TerminalCells::new,
                |mut cells| {
                    black_box(rebuild_cells(
                        &mut cells,
                        &mut builder,
                        &mut grid,
                        frame,
                        VIEW,
                    ))
                },
                BatchSize::SmallInput,
            );
        });
        criterion.bench_function("frame/rebuild/warm-plain", |bench| {
            bench.iter_batched(
                TerminalCells::new,
                |mut cells| {
                    black_box(rebuild_cells(
                        &mut cells,
                        &mut builder,
                        &mut grid,
                        &plain,
                        VIEW,
                    ))
                },
                BatchSize::SmallInput,
            );
        });
        criterion.bench_function("frame/rebuild/cold", |bench| {
            bench.iter_batched(
                || (self::grid(), self::builder(), TerminalCells::new()),
                |(mut grid, mut builder, mut cells)| {
                    black_box(rebuild_cells(
                        &mut cells,
                        &mut builder,
                        &mut grid,
                        frame,
                        VIEW,
                    ));
                    // Returned so the grid is dropped outside the measurement.
                    (grid, builder, cells)
                },
                BatchSize::LargeInput,
            );
        });
        typed_row(criterion, &mut grid, &mut builder, screen);

        let headless = match HeadlessGl::new() {
            Ok(headless) => headless,
            Err(error) => {
                eprintln!("skipping the draw cases: {error}");
                return;
            }
        };
        draw_cases(criterion, &headless, grid, builder);
    }

    /// A keystroke's frame: one character changes on the cursor's row. Each iteration types
    /// outside the measurement, so every measured rebuild has its row to rebuild.
    fn typed_row(
        criterion: &mut Criterion,
        grid: &mut FontGrid,
        builder: &mut CellBuilder,
        screen: Screen,
    ) {
        let mut typist = Typist {
            engine: screen.engine,
            frame: screen.frame,
            cells: TerminalCells::new(),
            typed: 0,
        };
        rebuild_cells(&mut typist.cells, builder, grid, &typist.frame, VIEW);
        typist.frame.clear_damage();
        criterion.bench_function("frame/rebuild/one-row", |bench| {
            bench.iter_custom(|iterations| {
                (0..iterations)
                    .map(|_| typist.measure_keystroke(builder, grid))
                    .sum()
            });
        });
    }

    struct Typist {
        engine: TerminalEngine,
        frame: RenderFrame,
        cells: TerminalCells,
        typed: u8,
    }

    impl Typist {
        /// Overwrites the cursor's cell and times rebuilding the cells for it.
        fn measure_keystroke(
            &mut self,
            builder: &mut CellBuilder,
            grid: &mut FontGrid,
        ) -> Duration {
            self.typed = (self.typed + 1) % 26;
            self.engine.feed(&[b'a' + self.typed, b'\x08']);
            self.engine
                .update_frame(&mut self.frame)
                .expect("the frame updates");
            let start = Instant::now();
            let summary = rebuild_cells(&mut self.cells, builder, grid, &self.frame, VIEW);
            let measured = start.elapsed();
            assert_eq!(summary.rows_rebuilt, 1);
            self.frame.clear_damage();
            measured
        }
    }

    fn draw_cases(
        criterion: &mut Criterion,
        headless: &HeadlessGl,
        mut grid: FontGrid,
        mut builder: CellBuilder,
    ) {
        let gl = headless.gl();
        // SAFETY: the headless context is current on this thread.
        let renderer_name = unsafe { gl.get_parameter_string(glow::RENDERER) };
        eprintln!("drawing with {renderer_name}");
        let screen = screen(&grid, Text::Colored);
        let surface = surface(screen.layout);
        let mut renderer = CellRenderer::new(gl).expect("the shaders compile");
        let target =
            OffscreenTarget::new(gl, surface.width, surface.height).expect("the target exists");
        target.bind(gl);
        let mut cells = TerminalCells::new();
        rebuild_cells(&mut cells, &mut builder, &mut grid, &screen.frame, VIEW);
        let mut draw = |cells: &TerminalCells, grid: &FontGrid, builder: &CellBuilder| {
            renderer
                .draw(
                    gl,
                    &CellFrame {
                        cells,
                        grid,
                        settings: builder.settings(),
                        surface,
                        glass: None,
                        glass_panes: [None; GLASS_PANES_MAX],
                        shader_clock: ShaderClock::Advance,
                    },
                )
                .expect("the frame draws");
            // SAFETY: the headless context is current on this thread.
            unsafe { gl.finish() };
        };
        draw(&cells, &grid, &builder);

        let mut clean = screen.frame.clone();
        clean.clear_damage();
        criterion.bench_function("frame/draw-unchanged", |bench| {
            bench.iter(|| {
                // A rebuild without damaged rows leaves the uploaded cells current.
                rebuild_cells(&mut cells, &mut builder, &mut grid, &clean, VIEW);
                draw(&cells, &grid, &builder);
            });
        });
        criterion.bench_function("frame/rebuild-and-draw/warm", |bench| {
            bench.iter_batched(
                TerminalCells::new,
                |mut cells| {
                    rebuild_cells(&mut cells, &mut builder, &mut grid, &screen.frame, VIEW);
                    draw(&cells, &grid, &builder);
                },
                BatchSize::SmallInput,
            );
        });
        criterion.bench_function("frame/rebuild-and-draw/cold", |bench| {
            bench.iter_batched(
                || (self::grid(), self::builder(), TerminalCells::new()),
                |(mut grid, mut builder, mut cells)| {
                    rebuild_cells(&mut cells, &mut builder, &mut grid, &screen.frame, VIEW);
                    draw(&cells, &grid, &builder);
                    (grid, builder, cells)
                },
                BatchSize::LargeInput,
            );
        });
        target.destroy(gl);
        renderer.destroy(gl);
    }

    pub fn config() -> Criterion {
        Criterion::default().measurement_time(Duration::from_secs(5))
    }
}

#[cfg(target_os = "linux")]
criterion::criterion_group! {
    name = benches;
    config = linux::config();
    targets = linux::terminal_frame
}

#[cfg(target_os = "linux")]
criterion::criterion_main!(benches);

#[cfg(not(target_os = "linux"))]
fn main() {}
