use std::{collections::BTreeSet, hint::black_box, time::Duration};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_application::files::{
    FileEntryKind,
    list_directory::AbsoluteDirectoryPath,
    search_files::{
        self, SEARCH_FILES_RESULTS_MAX, SearchFiles, SearchFilesDepth, SearchFilesIncompleteReason,
        SearchFilesScope,
    },
};
use mimux_infra::{
    db,
    fs::{GitIgnoreFileVisibility, LocalFileSystem},
};
use mimux_models::FileSearchQuery;

#[expect(
    clippy::expect_used,
    reason = "a failed fixture or production search must abort the measurement"
)]
fn file_search(criterion: &mut Criterion) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("benchmark runtime");
    let _runtime_context = runtime.enter();
    let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);
    let database_directory = tempfile::tempdir().expect("benchmark database directory");
    let pool = runtime
        .block_on(db::build_runtime_pool(
            &database_directory.path().join("mimux.db"),
        ))
        .expect("benchmark database");

    for file_count in [2_000, 10_000] {
        let directory = tempfile::tempdir().expect("benchmark directory");
        let folders = ["source", "notes", "assets", "data"];
        for folder in folders {
            std::fs::create_dir(directory.path().join(folder)).expect("benchmark folder");
        }
        for index in 0..file_count {
            std::fs::write(
                directory
                    .path()
                    .join(folders[index % folders.len()])
                    .join(format!("entry-{index:05}.rs")),
                b"x",
            )
            .expect("benchmark file");
        }
        let path = AbsoluteDirectoryPath::try_new(directory.path().to_string_lossy().into_owned())
            .expect("benchmark absolute path");
        for (case, query_text, expected_folder) in [
            ("name", "entry", Some(("assets", 2))),
            ("path", "source entry", Some(("source", 0))),
            ("miss", "unmatched", None),
        ] {
            let query = FileSearchQuery::try_new(query_text.to_owned()).expect("benchmark query");
            let request = || SearchFiles {
                scope: SearchFilesScope::AbsolutePath(path.clone()),
                query: query.clone(),
                depth: SearchFilesDepth::Recursive,
                show_hidden_files: false,
            };
            let output = runtime
                .block_on(search_files::execute(
                    request(),
                    &LocalFileSystem,
                    &visibility,
                    &pool,
                ))
                .expect("benchmark search");
            let expected_paths = expected_folder.map_or_else(Vec::new, |(folder, first)| {
                (first..file_count)
                    .step_by(folders.len())
                    .take(SEARCH_FILES_RESULTS_MAX)
                    .map(|index| format!("{folder}/entry-{index:05}.rs"))
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                output
                    .entries
                    .iter()
                    .map(|entry| &entry.relative_path)
                    .collect::<Vec<_>>(),
                expected_paths.iter().collect::<Vec<_>>()
            );
            assert!(
                output
                    .entries
                    .iter()
                    .all(|entry| entry.kind == FileEntryKind::File)
            );
            assert_eq!(
                output.incomplete_reasons,
                if expected_folder.is_some() {
                    [SearchFilesIncompleteReason::ResultLimit].into()
                } else {
                    BTreeSet::new()
                }
            );
            let search = |request| {
                black_box(
                    runtime
                        .block_on(search_files::execute(
                            request,
                            &LocalFileSystem,
                            &visibility,
                            &pool,
                        ))
                        .expect("benchmark search"),
                )
            };
            criterion.bench_function(&format!("search/{file_count}/{case}"), |bench| {
                bench.iter_batched(request, search, BatchSize::SmallInput);
            });
        }
    }
    runtime.block_on(pool.close());
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = file_search
}
criterion_main!(benches);
