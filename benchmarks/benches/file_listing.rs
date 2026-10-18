//! Warm directory pages through the production filesystem adapter and listing operation.

use std::{hint::black_box, time::Duration};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_application::files::list_directory::{
    self, AbsoluteDirectoryPath, DirectoryPage, DirectoryTarget, ListDirectory,
};
use mimux_infra::{
    app_db::SqliteAppDb,
    db,
    fs::{GitIgnoreFileVisibility, LocalFileSystem},
};

const PAGE_SIZE: u32 = 200;

#[expect(
    clippy::expect_used,
    reason = "a failed fixture or production listing must abort the measurement"
)]
fn file_listing(criterion: &mut Criterion) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime");
    let _runtime_context = runtime.enter();
    let page_size = usize::try_from(PAGE_SIZE).expect("benchmark page size");
    let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);
    for entry_count in [2_000, 10_000] {
        let database_directory = tempfile::tempdir().expect("benchmark database directory");
        let pool = runtime
            .block_on(db::build_runtime_pool(
                &database_directory.path().join("mimux.db"),
            ))
            .expect("benchmark database");
        let database = SqliteAppDb::new(pool.clone());
        let directory = tempfile::tempdir().expect("benchmark directory");
        let names = (0..entry_count)
            .map(|index| format!("file-{index:05}.txt"))
            .collect::<Vec<_>>();
        for name in &names {
            std::fs::write(directory.path().join(name), b"x").expect("benchmark file");
        }
        let path = AbsoluteDirectoryPath::try_new(directory.path().to_string_lossy().into_owned())
            .expect("benchmark absolute path");
        let request = |token: Option<&str>| ListDirectory {
            target: DirectoryTarget::AbsolutePath(path.clone()),
            page: DirectoryPage::try_new(PAGE_SIZE, token).expect("benchmark page"),
            show_hidden_files: false,
        };
        let mut token = None;
        for start in (0..entry_count).step_by(page_size) {
            let output = runtime
                .block_on(list_directory::execute(
                    request(token.as_deref()),
                    &LocalFileSystem,
                    &visibility,
                    &database,
                ))
                .expect("benchmark page listing");
            assert_eq!(
                output
                    .entries
                    .iter()
                    .map(|entry| &entry.name)
                    .collect::<Vec<_>>(),
                names[start..start + page_size].iter().collect::<Vec<_>>()
            );
            assert_eq!(
                output.next_page_token.is_some(),
                start + page_size < entry_count
            );
            let page = match start {
                0 => Some("first"),
                start if start == entry_count / 2 => Some("middle"),
                start if start + page_size == entry_count => Some("last"),
                _ => None,
            };
            if let Some(page) = page {
                bench_page(
                    criterion,
                    &format!("listing/{entry_count}/{page}"),
                    &runtime,
                    &database,
                    &visibility,
                    || request(token.as_deref()),
                );
            }
            token = output.next_page_token;
        }
        runtime
            .block_on(database.shutdown())
            .expect("benchmark database shutdown");
        runtime.block_on(pool.close());
    }
}

#[expect(
    clippy::expect_used,
    reason = "a failed production listing must abort the measurement"
)]
fn bench_page(
    criterion: &mut Criterion,
    name: &str,
    runtime: &tokio::runtime::Runtime,
    database: &SqliteAppDb,
    visibility: &GitIgnoreFileVisibility<LocalFileSystem>,
    request: impl Fn() -> ListDirectory,
) {
    criterion.bench_function(name, |bench| {
        bench.iter_batched(
            &request,
            |query| {
                black_box(
                    runtime
                        .block_on(list_directory::execute(
                            query,
                            &LocalFileSystem,
                            visibility,
                            database,
                        ))
                        .expect("benchmark listing"),
                )
            },
            BatchSize::SmallInput,
        );
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = file_listing
}
criterion_main!(benches);
