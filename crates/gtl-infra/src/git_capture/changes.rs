//! Reads changed paths and line counts from `--raw --numstat -z` output without diff text.

use std::{
    collections::{HashMap, HashSet},
    iter::Peekable,
    path::PathBuf,
    str::Split,
};

use anyhow::Context as _;
use gtl_application::ports::{GitCommitChanges, GitFileChange, GitFileChangeKind, GitLineChanges};
use gtl_models::{diffs::DiffLineCount, paths::RepositoryRelativePath};

type Tokens<'raw> = Peekable<Split<'raw, char>>;

const COMMIT_RECORD_START: char = '\x1e';

pub(super) fn parse_diff(raw: &str) -> anyhow::Result<Vec<GitFileChange>> {
    let mut tokens = raw.split('\0').peekable();
    let files = parse_files(&mut tokens)?;
    anyhow::ensure!(
        tokens.all(str::is_empty),
        "Git diff statistics have unexpected trailing output"
    );
    Ok(files)
}

/// Parses records that start with `%x1e%H%x1f%s%x1f%b%x1f%aI%x1f%P`.
pub(super) fn parse_log(raw: &str) -> anyhow::Result<Vec<GitCommitChanges>> {
    let mut tokens = raw.split('\0').peekable();
    let mut commits = Vec::new();
    while let Some(token) = tokens.next() {
        let token = token.trim_start_matches('\n');
        if token.is_empty() {
            continue;
        }
        let record = token
            .strip_prefix(COMMIT_RECORD_START)
            .context("Git log statistics do not start with a commit record")?;
        let commit = super::parse_commit_record(record.trim())?;
        let files = parse_files(&mut tokens)?;
        commits.push(GitCommitChanges { commit, files });
    }
    Ok(commits)
}

/// Reads one diff's raw entries, then its numstat entries, joined by path.
fn parse_files(tokens: &mut Tokens<'_>) -> anyhow::Result<Vec<GitFileChange>> {
    let mut entries = Vec::new();
    while let Some(header) = tokens.next_if(|token| token.trim_start_matches('\n').starts_with(':'))
    {
        let status = header
            .rsplit(' ')
            .next()
            .and_then(|status| status.chars().next())
            .context("Git raw diff entry is missing its status")?;
        let first = next_path(tokens)?;
        entries.push(match status {
            'A' => (first, GitFileChangeKind::Added),
            'D' => (first, GitFileChangeKind::Deleted),
            'R' => (
                next_path(tokens)?,
                GitFileChangeKind::Renamed { from: first },
            ),
            'C' => (
                next_path(tokens)?,
                GitFileChangeKind::Copied { from: first },
            ),
            _ => (first, GitFileChangeKind::Modified),
        });
    }
    let mut counts = HashMap::new();
    while let Some(entry) =
        tokens.next_if(|token| !token.is_empty() && !token.starts_with(COMMIT_RECORD_START))
    {
        let mut fields = entry.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            anyhow::bail!("Git numstat entry is malformed");
        };
        let path = if path.is_empty() {
            next_path(tokens)?;
            next_path(tokens)?
        } else {
            parse_path(path)?
        };
        let lines = match (added, removed) {
            ("-", "-") => GitLineChanges::Binary,
            _ => GitLineChanges::Text {
                added: DiffLineCount::new(added.parse().context("Git numstat count is invalid")?),
                removed: DiffLineCount::new(
                    removed.parse().context("Git numstat count is invalid")?,
                ),
            },
        };
        counts.insert(path, lines);
    }
    let mut seen = HashSet::with_capacity(entries.len());
    let mut files = Vec::with_capacity(entries.len());
    for (path, kind) in entries {
        // Unmerged paths can repeat in raw output; the first entry names the change.
        if !seen.insert(path.clone()) {
            continue;
        }
        let lines = counts.remove(&path).unwrap_or(GitLineChanges::Text {
            added: DiffLineCount::default(),
            removed: DiffLineCount::default(),
        });
        files.push(GitFileChange { path, kind, lines });
    }
    Ok(files)
}

fn next_path(tokens: &mut Tokens<'_>) -> anyhow::Result<RepositoryRelativePath> {
    parse_path(tokens.next().context("Git diff entry is missing a path")?)
}

fn parse_path(path: &str) -> anyhow::Result<RepositoryRelativePath> {
    RepositoryRelativePath::try_new(PathBuf::from(path))
        .with_context(|| format!("Git reported an invalid path {path:?}"))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    const ZERO: &str = "0000000000000000000000000000000000000000";
    const BLOB: &str = "1111111111111111111111111111111111111111";

    fn path(value: &str) -> RepositoryRelativePath {
        RepositoryRelativePath::try_new(value.into()).unwrap()
    }

    /// Comparing paths pairwise takes minutes at this size in a test build.
    const PATHS_MANY: usize = 40_000;
    const PATHS_MANY_PARSE_MAX: std::time::Duration = std::time::Duration::from_secs(20);

    fn text(added: u64, removed: u64) -> GitLineChanges {
        GitLineChanges::Text {
            added: DiffLineCount::new(added),
            removed: DiffLineCount::new(removed),
        }
    }

    #[test]
    fn joins_raw_statuses_with_numstat_counts_including_renames_and_binaries() {
        let raw = format!(
            ":100644 100644 {BLOB} {BLOB} R066\0old name.txt\0new\tname.txt\0\
             :000000 100644 {ZERO} {BLOB} A\0image.png\0\
             :100644 100644 {BLOB} {BLOB} M\0src/lib.rs\0\
             1\t0\t\0old name.txt\0new\tname.txt\0-\t-\timage.png\04\t2\tsrc/lib.rs\0"
        );
        assert_eq!(
            parse_diff(&raw).unwrap(),
            [
                GitFileChange {
                    path: path("new\tname.txt"),
                    kind: GitFileChangeKind::Renamed {
                        from: path("old name.txt"),
                    },
                    lines: text(1, 0),
                },
                GitFileChange {
                    path: path("image.png"),
                    kind: GitFileChangeKind::Added,
                    lines: GitLineChanges::Binary,
                },
                GitFileChange {
                    path: path("src/lib.rs"),
                    kind: GitFileChangeKind::Modified,
                    lines: text(4, 2),
                },
            ]
        );
        assert_eq!(parse_diff("").unwrap(), []);
    }

    #[test]
    fn reads_commit_records_with_and_without_changes() {
        let first = "a".repeat(40);
        let second = "b".repeat(40);
        let raw = format!(
            "\x1e{first}\x1fsecond\x1fbody\n\x1f2026-06-08T13:45:00-03:00\x1f{second}\0\
             \n:100644 000000 {BLOB} {ZERO} D\0gone.rs\0\
             0\t3\tgone.rs\0\
             \x1e{second}\x1fempty\x1f\x1f2026-06-07T13:45:00-03:00\x1f\0"
        );
        let commits = parse_log(&raw).unwrap();
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].commit.id.as_ref(), first);
        assert_eq!(commits[0].commit.body, "body\n");
        assert_eq!(
            commits[0].files,
            [GitFileChange {
                path: path("gone.rs"),
                kind: GitFileChangeKind::Deleted,
                lines: text(0, 3),
            }]
        );
        assert_eq!(commits[1].commit.subject, "empty");
        assert_eq!(commits[1].files, []);
    }

    #[test]
    fn keeps_raw_order_and_the_first_entry_of_a_repeated_path() {
        let raw = format!(
            ":100644 100644 {BLOB} {BLOB} M\0z.rs\0\
             :000000 100644 {ZERO} {BLOB} U\0conflict.rs\0\
             :100644 000000 {BLOB} {ZERO} D\0gone.rs\0\
             :000000 100644 {ZERO} {BLOB} A\0conflict.rs\0\
             :100644 000000 {BLOB} {ZERO} D\0z.rs\0\
             :000000 100644 {ZERO} {BLOB} A\0a.rs\0\
             1\t2\tz.rs\03\t4\tconflict.rs\05\t6\tgone.rs\07\t8\ta.rs\0"
        );
        assert_eq!(
            parse_diff(&raw).unwrap(),
            [
                GitFileChange {
                    path: path("z.rs"),
                    kind: GitFileChangeKind::Modified,
                    lines: text(1, 2),
                },
                GitFileChange {
                    path: path("conflict.rs"),
                    kind: GitFileChangeKind::Modified,
                    lines: text(3, 4),
                },
                GitFileChange {
                    path: path("gone.rs"),
                    kind: GitFileChangeKind::Deleted,
                    lines: text(5, 6),
                },
                GitFileChange {
                    path: path("a.rs"),
                    kind: GitFileChangeKind::Added,
                    lines: text(7, 8),
                },
            ]
        );
    }

    #[test]
    fn parses_many_paths_without_comparing_them_pairwise() {
        let mut raw = String::new();
        for file in 0..PATHS_MANY {
            write!(
                raw,
                ":000000 100644 {ZERO} {BLOB} A\0src/file_{file:06}.rs\0"
            )
            .unwrap();
        }
        for file in 0..PATHS_MANY {
            write!(raw, "1\t0\tsrc/file_{file:06}.rs\0").unwrap();
        }
        let started = std::time::Instant::now();
        let files = parse_diff(&raw).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(files.len(), PATHS_MANY);
        assert_eq!(files[PATHS_MANY - 1].path, path("src/file_039999.rs"));
        assert!(elapsed < PATHS_MANY_PARSE_MAX, "took {elapsed:?}");
    }

    #[test]
    fn rejects_malformed_output() {
        for raw in [
            "garbage\0",
            &format!(":100644 100644 {BLOB} {BLOB} M\0"),
            "x\ty\tpath\0",
            "1\t2\0",
        ] {
            assert!(parse_diff(raw).is_err(), "{raw:?}");
        }
        assert!(parse_log("not a record\0").is_err());
    }
}
