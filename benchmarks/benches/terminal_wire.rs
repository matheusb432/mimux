use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_models::SessionName;
use mimux_wire::terminal::{
    TerminalRejection, TerminalServerMessage, decode_terminal_server_message,
    encode_terminal_server_message,
};

fn terminal_wire(c: &mut Criterion) {
    let heartbeat = TerminalServerMessage::Heartbeat;
    c.bench_function(BenchmarkCase::WireHeartbeat.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_server_message(black_box(&heartbeat))));
    });

    let Ok(session_name) = SessionName::try_new("benchmark-terminal") else {
        eprintln!("could not construct the terminal wire benchmark session name");
        return;
    };
    let rejection = TerminalServerMessage::Rejected {
        error: TerminalRejection::SessionNotFound { session_name },
    };
    let Ok(encoded_rejection) = encode_terminal_server_message(&rejection) else {
        eprintln!(
            "{} could not encode its fixture",
            BenchmarkCase::WireSessionNotFound
        );
        return;
    };
    eprintln!(
        "{} output_bytes={}",
        BenchmarkCase::WireSessionNotFound,
        encoded_rejection.len()
    );
    c.bench_function(BenchmarkCase::WireSessionNotFound.as_str(), |b| {
        b.iter(|| {
            black_box(decode_terminal_server_message(black_box(
                &encoded_rejection,
            )))
        });
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(Benchmark::Wire.sample_size());
    targets = terminal_wire
}
criterion_main!(benches);
