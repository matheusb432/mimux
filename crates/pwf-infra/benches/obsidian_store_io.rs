use std::{hint::black_box, time::Duration};

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};

#[path = "obsidian_support/fixture.rs"]
mod fixture;
#[path = "obsidian_support/snapshot_workload.rs"]
mod snapshot_workload;
#[path = "obsidian_support/startup_import_workload.rs"]
mod startup_import_workload;
#[path = "obsidian_support/store_fixture.rs"]
mod store_fixture;
#[path = "obsidian_support/store_workload.rs"]
mod store_workload;
#[path = "obsidian_support/watched_index_workload.rs"]
mod watched_index_workload;

use fixture::{DocumentSize, manifest};
use store_workload::{InsertWorkload, ReadWorkload, UpdateWorkload};

const SAMPLE_SIZE: usize = 20;

fn obsidian_store_io(criterion: &mut Criterion) {
    startup_import_workload::benchmark(criterion);
    store_workload::validate();
    eprintln!(
        "obsidian-store-io fixture_schema={}",
        manifest().schema_version
    );

    let mut read_group = criterion.benchmark_group("obsidian-store-io/read-task");
    for size in [DocumentSize::Small, DocumentSize::Large] {
        let workload = ReadWorkload::single(size);
        read_group.throughput(Throughput::Bytes(workload.expected_body.len() as u64));
        read_group.bench_with_input(
            BenchmarkId::from_parameter(size.name()),
            &size,
            |bencher, _| {
                bencher.iter_batched(|| (), |()| black_box(workload.get()), BatchSize::SmallInput);
            },
        );
    }
    read_group.finish();

    let workload = ReadWorkload::many();
    let mut list_group = criterion.benchmark_group("obsidian-store-io/list-tasks");
    list_group.throughput(Throughput::Elements(manifest().list_task_count as u64));
    list_group.bench_function("64-small", |bencher| {
        bencher.iter_batched(
            || (),
            |()| black_box(workload.list()),
            BatchSize::LargeInput,
        );
    });
    list_group.finish();

    let mut update_group = criterion.benchmark_group("obsidian-store-io/update-task");
    for size in [DocumentSize::Small, DocumentSize::Large] {
        update_group.throughput(Throughput::Bytes(fixture::document_body(size).len() as u64));
        update_group.bench_with_input(
            BenchmarkId::from_parameter(size.name()),
            &size,
            |bencher, size| {
                bencher.iter_batched_ref(
                    || UpdateWorkload::new(*size),
                    |workload| black_box(workload.update()),
                    BatchSize::LargeInput,
                );
            },
        );
    }
    update_group.finish();

    let mut insert_group = criterion.benchmark_group("obsidian-store-io/insert-task");
    for size in [DocumentSize::Small, DocumentSize::Large] {
        insert_group.throughput(Throughput::Bytes(fixture::document_body(size).len() as u64));
        insert_group.bench_with_input(
            BenchmarkId::from_parameter(size.name()),
            &size,
            |bencher, size| {
                bencher.iter_batched_ref(
                    || InsertWorkload::new(*size),
                    |workload| black_box(workload.insert()),
                    BatchSize::LargeInput,
                );
            },
        );
    }
    insert_group.finish();

    let workload = snapshot_workload::SnapshotWorkload::new();
    fixture::require(workload.refresh(), "priming snapshot refresh");
    workload.validate();
    let mut snapshot_group =
        criterion.benchmark_group("obsidian-store-io/refresh-project-snapshot");
    snapshot_group.throughput(Throughput::Elements(snapshot_workload::TASK_COUNT as u64));
    snapshot_group.bench_function("1000-tasks-100-notes", |bencher| {
        bencher.iter(|| {
            fixture::require(black_box(workload.refresh()), "refreshing project snapshot");
        });
    });
    snapshot_group.finish();
    workload.validate();

    let mut workload = watched_index_workload::WatchedIndexWorkload::new();
    let mut watched_group = criterion.benchmark_group("obsidian-store-io/watched-summaries");
    watched_group
        .sampling_mode(criterion::SamplingMode::Flat)
        .warm_up_time(Duration::from_millis(250))
        .measurement_time(Duration::from_secs(1))
        .throughput(Throughput::Elements(2048));
    watched_group.bench_function("one-edited-64-projects-2048-tasks", |bencher| {
        bencher.iter_custom(|iterations| {
            let mut elapsed = Duration::ZERO;
            for _ in 0..iterations {
                workload.edit_and_settle();
                let start = std::time::Instant::now();
                let summaries = black_box(workload.list());
                elapsed += start.elapsed();
                workload.validate(&summaries);
            }
            elapsed
        });
    });
    watched_group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(SAMPLE_SIZE)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2));
    targets = obsidian_store_io
}
criterion_main!(benches);
