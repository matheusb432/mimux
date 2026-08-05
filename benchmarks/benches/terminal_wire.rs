use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_wire::terminal::{
    TerminalServerMessage, decode_terminal_server_message, encode_terminal_server_message,
};

fn terminal_wire(c: &mut Criterion) {
    let mode = TerminalServerMessage::Mode { attach: false };
    c.bench_function(BenchmarkCase::WireMode.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_server_message(black_box(&mode))));
    });

    let cwd = TerminalServerMessage::Cwd {
        label: "~/projects/benchmark-terminal/working-directory".repeat(5),
    };
    let Ok(encoded_cwd) = encode_terminal_server_message(&cwd) else {
        eprintln!("{} could not encode its fixture", BenchmarkCase::WireCwd256);
        return;
    };
    eprintln!(
        "{} output_bytes={}",
        BenchmarkCase::WireCwd256,
        encoded_cwd.len()
    );
    c.bench_function(BenchmarkCase::WireCwd256.as_str(), |b| {
        b.iter(|| black_box(decode_terminal_server_message(black_box(&encoded_cwd))));
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(Benchmark::Wire.sample_size());
    targets = terminal_wire
}
criterion_main!(benches);
