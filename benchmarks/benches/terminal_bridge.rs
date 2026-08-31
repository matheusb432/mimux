use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_server::stream::benchmark_support::{BridgeCore, BridgeInput};
use mimux_wire::terminal::TerminalData;

const FRAME_BYTES_4K: usize = 4 * 1024;
const FRAME_COUNT_32: usize = 32;

fn payload(byte_count: usize) -> Vec<u8> {
    (0..byte_count)
        .map(|index| match index % 32 {
            0 => 0x1b,
            1 => b'[',
            2 => b'3',
            3 => b'8',
            4 => b';',
            5 => b'5',
            _ => b'x',
        })
        .collect()
}

fn terminal_data(bytes: Vec<u8>) -> TerminalData {
    match TerminalData::try_new(bytes) {
        Ok(data) => data,
        Err(error) => {
            eprintln!("terminal-bridge benchmark setup failed: {error}");
            std::process::exit(2);
        }
    }
}

fn consume_frames((mut core, frames): (BridgeCore, Vec<TerminalData>)) {
    for data in frames {
        core.handle_input(BridgeInput::FromPty(0, data));
        black_box(core.poll_output());
    }
}

fn terminal_bridge(c: &mut Criterion) {
    let one_frame = terminal_data(payload(FRAME_BYTES_4K));
    c.bench_function(BenchmarkCase::BridgePtyOutput4k.as_str(), |b| {
        b.iter_batched(
            || (BridgeCore::new(0), one_frame.clone()),
            |(mut core, data)| {
                core.handle_input(BridgeInput::FromPty(0, data));
                black_box(core.poll_output())
            },
            BatchSize::SmallInput,
        );
    });

    let batch = (0..FRAME_COUNT_32)
        .map(|_| one_frame.clone())
        .collect::<Vec<_>>();
    c.bench_function(BenchmarkCase::BridgePtyOutput32x4k.as_str(), |b| {
        b.iter_batched(
            || (BridgeCore::new(0), batch.clone()),
            consume_frames,
            BatchSize::SmallInput,
        );
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(Benchmark::Bridge.sample_size());
    targets = terminal_bridge
}
criterion_main!(benches);
