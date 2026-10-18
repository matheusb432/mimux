//! Terminal title and notification normalization through their production model constructors.

use std::{hint::black_box, time::Duration};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use mimux_models::terminal_activity::{TerminalNotification, TerminalTitle};

fn terminal_activity(criterion: &mut Criterion) {
    let oversized = "word ".repeat(4_096);
    for (name, raw, expected) in [
        ("title/normalize/short", "Fix bug", "Fix bug"),
        (
            "title/normalize/unicode-controls",
            " \u{2733}\tFix\u{7}  ação\n ",
            "\u{2733} Fix ação",
        ),
    ] {
        assert_eq!(
            TerminalTitle::from_text(raw).as_ref().map(AsRef::as_ref),
            Some(expected)
        );
        criterion.bench_function(name, |bench| {
            bench.iter(|| black_box(TerminalTitle::from_text(black_box(raw))));
        });
    }
    let normalized = TerminalTitle::from_text(&oversized);
    assert_eq!(
        normalized
            .as_ref()
            .map(|title| title.as_ref().chars().count()),
        Some(128)
    );
    assert!(
        normalized
            .as_ref()
            .is_some_and(|title| title.as_ref().ends_with('\u{2026}'))
    );
    criterion.bench_function("title/normalize/oversized", |bench| {
        bench.iter(|| black_box(TerminalTitle::from_text(black_box(&oversized))));
    });

    for (name, text, valid) in [
        ("title/decode/short", "Fix bug".to_owned(), true),
        ("title/decode/unicode-limit", "α".repeat(128), true),
        ("title/decode/oversized", "x".repeat(8_192), false),
    ] {
        assert_eq!(TerminalTitle::try_new(text.clone()).is_ok(), valid);
        criterion.bench_function(name, |bench| {
            bench.iter_batched(
                || text.clone(),
                |value| black_box(TerminalTitle::try_new(black_box(value))),
                BatchSize::SmallInput,
            );
        });
    }
    let notification = TerminalNotification::from_text("Build", &oversized);
    assert!(
        notification
            .as_ref()
            .is_some_and(|notification| notification.to_string().starts_with("Build: word"))
    );
    criterion.bench_function("notification/normalize/oversized", |bench| {
        bench.iter(|| {
            black_box(TerminalNotification::from_text(
                "Build",
                black_box(&oversized),
            ))
        });
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    targets = terminal_activity
}
criterion_main!(benches);
