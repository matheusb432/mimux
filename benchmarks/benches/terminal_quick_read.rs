use std::{hint::black_box, path::Path};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_application::terminal::quick_read::TerminalQuickReadIngestor;
use mimux_models::ViewableFileExtensions;

const PATH_FREE_CASE: &str = "path-free/4k";
const ANSI_PATH_CASE: &str = "ansi-path/single-chunk";

const PATH_FREE_BYTES: usize = 4 * 1024;

const PATH_FREE_PATTERN: &[u8] = b"build complete\r\n\x1b[32mok\x1b[0m\r\n";
const ANSI_PATH_OUTPUT: &[u8] = b"\
\x1b[32medited\x1b[0m \
/home/developer/projects/mimux/crates/mimux-application/src/terminal/quick_read.rs:36\r\n";

fn repeated_bytes(pattern: &[u8], byte_count: usize) -> Vec<u8> {
    let mut bytes = pattern.repeat(byte_count.div_ceil(pattern.len()));
    bytes.truncate(byte_count);
    bytes
}

fn candidate_count(chunks: &[&[u8]]) -> usize {
    let mut ingestor = TerminalQuickReadIngestor::new();
    chunks
        .iter()
        .map(|bytes| ingestor.ingest(bytes).len())
        .sum()
}

fn bench_single_chunk(c: &mut Criterion, name: &str, bytes: &[u8]) {
    c.bench_function(name, |b| {
        b.iter_batched(
            TerminalQuickReadIngestor::new,
            |mut ingestor| ingestor.ingest(black_box(bytes)),
            BatchSize::SmallInput,
        );
    });
}

#[expect(
    clippy::expect_used,
    reason = "an invalid benchmark fixture must abort the measurement"
)]
fn terminal_quick_read(c: &mut Criterion) {
    let path_free = repeated_bytes(PATH_FREE_PATTERN, PATH_FREE_BYTES);

    assert_eq!(candidate_count(&[&path_free]), 0);
    assert_eq!(candidate_count(&[ANSI_PATH_OUTPUT]), 1);

    bench_single_chunk(c, PATH_FREE_CASE, &path_free);
    bench_single_chunk(c, ANSI_PATH_CASE, ANSI_PATH_OUTPUT);

    let extensions = ViewableFileExtensions::try_new(
        (0..31)
            .map(|index| format!("ext{index}"))
            .chain(["d.ts".to_owned()])
            .collect(),
    )
    .expect("the extension-matching fixture is valid");
    for (name, path, expected) in [
        (
            "extensions/32-match",
            Path::new("/workspace/types/COMPONENT.D.TS"),
            true,
        ),
        (
            "extensions/32-miss",
            Path::new("/workspace/notes/agent-note.md"),
            false,
        ),
    ] {
        assert_eq!(extensions.matches_path(path), expected);
        c.bench_function(name, |b| {
            b.iter(|| extensions.matches_path(black_box(path)));
        });
    }
}

criterion_group!(benches, terminal_quick_read);
criterion_main!(benches);
