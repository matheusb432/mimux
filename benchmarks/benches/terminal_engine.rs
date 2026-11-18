//! Parsing invented terminal output through the engine and copying its damage into a frame;
//! `terminal_frame` measures drawing a frame.
//!
//! The `synchronized-output` group feeds output a multiplexer wraps in synchronized output (mode
//! 2026), as tmux attached with `-T sync` does, so most holds begin and end inside one chunk.

#[cfg(target_os = "linux")]
#[expect(
    clippy::expect_used,
    reason = "a failed engine or frame update must abort the measurement"
)]
mod linux {
    use std::{
        fmt::Write as _,
        hint::black_box,
        num::{NonZeroU16, NonZeroU32},
        time::Duration,
    };

    use criterion::{Criterion, Throughput};
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SurfaceLayout, TerminalEngine,
    };
    use mimux_terminal_oracle::stream::{StreamKind, throughput_stream};
    use mimux_wire::terminal::TERMINAL_DATA_BYTES_MAX;

    const STREAM_BYTES: usize = 1 << 20;
    const COLUMNS: u16 = 80;
    const ROWS: u16 = 24;
    /// Ghostty's default `scrollback-limit`, which mimux-gui also keeps.
    const SCROLLBACK_BYTES_MAX: usize = 10_000_000;

    fn engine() -> TerminalEngine {
        let nonzero = |value: u16| NonZeroU16::new(value).expect("grid sides are positive");
        TerminalEngine::new(EngineOptions {
            layout: SurfaceLayout {
                grid: GridSize::new(nonzero(COLUMNS), nonzero(ROWS)),
                cell: CellPixelSize::new(
                    NonZeroU32::new(10).expect("positive"),
                    NonZeroU32::new(19).expect("positive"),
                ),
                padding: Padding::default(),
            },
            scrollback_bytes_max: SCROLLBACK_BYTES_MAX,
        })
        .expect("the engine starts")
    }

    /// Feeds the stream in the largest chunks a terminal stream carries and copies the damage
    /// after each, as mimux-gui's terminal thread does when every chunk reaches a frame.
    fn consume(engine: &mut TerminalEngine, frame: &mut RenderFrame, stream: &[u8]) {
        for chunk in stream.chunks(TERMINAL_DATA_BYTES_MAX) {
            black_box(engine.feed(chunk));
            black_box(engine.update_frame(frame).expect("the frame updates"));
        }
    }

    pub fn terminal_engine(criterion: &mut Criterion) {
        let mut group = criterion.benchmark_group("parse-and-frame");
        for kind in StreamKind::ALL {
            let stream = throughput_stream(kind, STREAM_BYTES);
            // Criterion's warm-up fills the scrollback, so cases measure its steady state.
            let mut engine = engine();
            let mut frame = RenderFrame::default();
            group.throughput(Throughput::Bytes(
                u64::try_from(stream.len()).expect("the stream length fits"),
            ));
            group.bench_function(kind.name(), |bench| {
                bench.iter(|| consume(&mut engine, &mut frame, &stream));
            });
        }
        group.finish();
    }

    /// What each synchronized update redraws.
    #[derive(Clone, Copy)]
    enum SynchronizedShape {
        /// Moves the cursor and rewrites a few cells, as a status line or a typed key does.
        SmallUpdate,
        /// Scrolls the whole screen by a line, which dirties every row.
        FullScreenScroll,
    }

    impl SynchronizedShape {
        const ALL: [Self; 2] = [Self::SmallUpdate, Self::FullScreenScroll];

        const fn name(self) -> &'static str {
            match self {
                Self::SmallUpdate => "small-updates",
                Self::FullScreenScroll => "full-screen-scroll",
            }
        }

        fn write_update(self, update: usize, stream: &mut String) -> std::fmt::Result {
            let row = update % usize::from(ROWS) + 1;
            let column = update * 7 % usize::from(COLUMNS - 4) + 1;
            stream.push_str("\x1b[?2026h");
            match self {
                Self::SmallUpdate => write!(stream, "\x1b[{row};{column}H{:04}", update % 10_000)?,
                Self::FullScreenScroll => write!(
                    stream,
                    "\x1b[{ROWS};1H\n{update:>8} scrolled line of a pane redrawn by its multiplexer \x1b[{row};{column}H"
                )?,
            }
            stream.push_str("\x1b[?2026l");
            Ok(())
        }
    }

    /// Builds at least `bytes_min` bytes of `shape` updates on the alternate screen, where a
    /// multiplexer draws; returns the stream and how many updates it holds.
    fn synchronized_stream(shape: SynchronizedShape, bytes_min: usize) -> (Vec<u8>, usize) {
        let mut stream = String::with_capacity(bytes_min + 256);
        let mut updates = 0;
        while stream.len() < bytes_min {
            // Writing to a String cannot fail.
            let _ = shape.write_update(updates, &mut stream);
            updates += 1;
        }
        (stream.into_bytes(), updates)
    }

    pub fn synchronized_output(criterion: &mut Criterion) {
        let mut group = criterion.benchmark_group("synchronized-output");
        for shape in SynchronizedShape::ALL {
            let (stream, updates) = synchronized_stream(shape, STREAM_BYTES);
            let mut engine = engine();
            black_box(engine.feed(b"\x1b[?1049h"));
            let mut frame = RenderFrame::default();
            group.throughput(Throughput::Elements(
                u64::try_from(updates).expect("the update count fits"),
            ));
            group.bench_function(shape.name(), |bench| {
                bench.iter(|| consume(&mut engine, &mut frame, &stream));
            });
        }
        group.finish();
    }

    pub fn config() -> Criterion {
        Criterion::default().measurement_time(Duration::from_secs(5))
    }
}

#[cfg(target_os = "linux")]
criterion::criterion_group! {
    name = benches;
    config = linux::config();
    targets = linux::terminal_engine, linux::synchronized_output
}

#[cfg(target_os = "linux")]
criterion::criterion_main!(benches);

#[cfg(not(target_os = "linux"))]
fn main() {}
