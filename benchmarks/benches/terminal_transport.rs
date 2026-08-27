use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_transport::client::{ConnCore, ConnEffect, ConnInput};
use mimux_wire::terminal::HEARTBEAT_PERIOD_MS;

fn drain(core: &mut ConnCore) {
    while !matches!(core.poll_effect(), ConnEffect::Deadline(_)) {}
}

fn connected_core() -> ConnCore {
    let mut core = ConnCore::new(0, 7);
    core.handle_input(ConnInput::Connect(0));
    drain(&mut core);
    core.handle_input(ConnInput::SocketOpen(0));
    drain(&mut core);
    core.handle_input(ConnInput::HandshakeAccepted(0));
    drain(&mut core);
    core
}

fn terminal_transport(c: &mut Criterion) {
    c.bench_function(BenchmarkCase::TransportReconnectCycle.as_str(), |b| {
        b.iter_batched(
            connected_core,
            |mut core| {
                core.handle_input(ConnInput::SocketClosed(100));
                drain(&mut core);
                core.handle_input(ConnInput::Timeout(700));
                drain(&mut core);
                core.handle_input(ConnInput::SocketOpen(700));
                drain(&mut core);
                core.handle_input(ConnInput::HandshakeAccepted(700));
                black_box(core.state())
            },
            BatchSize::SmallInput,
        );
    });

    c.bench_function(BenchmarkCase::TransportHeartbeatCycle.as_str(), |b| {
        b.iter_batched(
            connected_core,
            |mut core| {
                core.handle_input(ConnInput::Timeout(HEARTBEAT_PERIOD_MS));
                let effect = core.poll_effect();
                black_box((effect, core.state()))
            },
            BatchSize::SmallInput,
        );
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(Benchmark::Transport.sample_size());
    targets = terminal_transport
}
criterion_main!(benches);
