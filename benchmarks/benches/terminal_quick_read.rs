use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_application::terminal::quick_read::{
    TerminalQuickReadIngestor, benchmark_support::TMUX_POPUP_WRAPPED_PATH,
};

const PATH_FREE_CASE: &str = "path-free/4k";
const ANSI_PATH_CASE: &str = "ansi-path/single-chunk";
const TMUX_POPUP_CASE: &str = "tmux-popup/wrapped-path";
const INCREMENTAL_CASE: &str = "tmux-popup/32-chunks";

const PATH_FREE_BYTES: usize = 4 * 1024;
const INCREMENTAL_CHUNKS: usize = 32;
const INCREMENTAL_REPETITIONS: usize = 31;

const PATH_FREE_PATTERN: &[u8] = b"build complete\r\n\x1b[32mok\x1b[0m\r\n";
const ANSI_PATH_OUTPUT: &[u8] = b"\
\x1b[32medited\x1b[0m \
/home/developer/projects/mimux/crates/mimux-application/src/terminal/quick_read.rs:36\r\n";

fn repeated_bytes(pattern: &[u8], byte_count: usize) -> Vec<u8> {
    let mut bytes = pattern.repeat(byte_count.div_ceil(pattern.len()));
    bytes.truncate(byte_count);
    bytes
}

fn split_evenly<const N: usize>(bytes: &[u8]) -> [&[u8]; N] {
    std::array::from_fn(|index| {
        let start = index * bytes.len() / N;
        let end = (index + 1) * bytes.len() / N;
        &bytes[start..end]
    })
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

fn terminal_quick_read(c: &mut Criterion) {
    let path_free = repeated_bytes(PATH_FREE_PATTERN, PATH_FREE_BYTES);
    let incremental = TMUX_POPUP_WRAPPED_PATH.repeat(INCREMENTAL_REPETITIONS);
    let incremental_chunks = split_evenly::<INCREMENTAL_CHUNKS>(&incremental);

    assert_eq!(candidate_count(&[&path_free]), 0);
    assert_eq!(candidate_count(&[ANSI_PATH_OUTPUT]), 1);
    assert_eq!(candidate_count(&[TMUX_POPUP_WRAPPED_PATH]), 1);
    assert_eq!(
        candidate_count(&incremental_chunks),
        INCREMENTAL_REPETITIONS
    );

    bench_single_chunk(c, PATH_FREE_CASE, &path_free);
    bench_single_chunk(c, ANSI_PATH_CASE, ANSI_PATH_OUTPUT);
    bench_single_chunk(c, TMUX_POPUP_CASE, TMUX_POPUP_WRAPPED_PATH);

    c.bench_function(INCREMENTAL_CASE, |b| {
        b.iter_batched(
            TerminalQuickReadIngestor::new,
            |mut ingestor| incremental_chunks.map(|bytes| ingestor.ingest(black_box(bytes))),
            BatchSize::SmallInput,
        );
    });
}

criterion_group!(benches, terminal_quick_read);
criterion_main!(benches);
