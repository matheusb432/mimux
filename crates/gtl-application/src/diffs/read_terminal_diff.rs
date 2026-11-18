use std::path::{Path, PathBuf};

use gtl_models::{
    diffs::{CommitIdAbbreviation, DiffTextId},
    failure::{DiffTextFailure, ErrorMeta, Failure, RepositoryFailure, ViewerFailure},
    git::{GitHead, GitHeadState, GitRevision},
    paths::{ProjectName, RepositoryRoot},
};
use gtl_parser::{
    DiffRowKind, ParseOptions, SyntaxLanguage,
    cancellation::ParseCancellation,
    index::{DiffRowLayout, ParsedDiffWindowRows},
};
use gtl_wire::{
    terminal_diff::{
        File, Row, RowKind, SnapshotBudget, SnapshotError, TerminalChanges, TerminalCheckout,
        TerminalCommits, TerminalDiff,
    },
    viewer::ViewerCodeSpan,
};

use super::{
    DiffTarget, compute_commit_patch, diff_computation, fetch_full_context_diff,
    source_lines::DiffSourceLines,
};
use crate::{
    ports::{DiffTextReader, GitClient, RepositoryPreferenceReader},
    viewer::{diff_view::viewer_file_status, project_commit, rows::project_syntax_class},
};

pub enum ReadTerminalDiff {
    Repository {
        cwd: PathBuf,
        target: DiffTarget,
        changes: TerminalChanges,
    },
    Text {
        id: DiffTextId,
        label: ProjectName,
    },
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ReadTerminalDiffError {
    #[error(transparent)]
    #[meta(transparent)]
    Comparison(#[from] crate::projects::comparison::ComparisonError),
    #[error(transparent)]
    #[meta(failure = ViewerFailure::RangeTooLarge)]
    Snapshot(#[from] SnapshotError),
    #[error("diff text {0} is no longer stored")]
    #[meta(failure = DiffTextFailure::Missing)]
    TextMissing(DiffTextId),
    #[error(transparent)]
    #[meta(failure)]
    InvalidText(#[from] DiffTextFailure),
    #[error(transparent)]
    #[meta(failure)]
    Repository(#[from] RepositoryFailure),
    #[error("repository changed while capturing full context")]
    #[meta(failure = Failure::Changed)]
    Changed,
    #[error("checkout changed while capturing the diff")]
    #[meta(failure = Failure::Changed)]
    CheckoutChanged,
    #[error("Selection is too large to copy (64 KiB maximum); select a smaller range")]
    #[meta(failure = ViewerFailure::ResponseTooLarge)]
    SelectionTooLarge,
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub fn execute(
    request: &ReadTerminalDiff,
    git: &impl GitClient,
    preferences: &impl RepositoryPreferenceReader,
    texts: &impl DiffTextReader,
) -> Result<TerminalDiff, ReadTerminalDiffError> {
    let Comparison {
        view,
        title,
        notes,
        checkout,
        commits,
    } = capture(request, git, preferences, texts, true)?;
    let mut budget = SnapshotBudget::default();
    budget.add_header(&title, &notes)?;
    budget.add_checkout(checkout.as_ref())?;
    for commit in commits.list() {
        budget.add_commit(commit)?;
    }
    let mut files = Vec::new();
    for file in view.files {
        let path = file.path.to_string_lossy().into_owned();
        budget.add_file(&path)?;
        let compact = project_rows(&file.lines, file.path.as_path(), &mut budget)?;
        let full = file
            .full_lines
            .as_ref()
            .map(|source| project_rows(source, file.path.as_path(), &mut budget))
            .transpose()?
            .unwrap_or_default();
        if !full.is_empty() && !changed_rows(&compact).eq(changed_rows(&full)) {
            return Err(ReadTerminalDiffError::Changed);
        }
        files.push(File {
            path,
            status: viewer_file_status(file.status()),
            added: file.added.value(),
            removed: file.removed.value(),
            compact,
            full,
        });
    }
    Ok(TerminalDiff::try_new(
        title, notes, checkout, commits, files,
    )?)
}

pub(super) fn capture(
    request: &ReadTerminalDiff,
    git: &impl GitClient,
    preferences: &impl RepositoryPreferenceReader,
    texts: &impl DiffTextReader,
    full: bool,
) -> Result<Comparison, ReadTerminalDiffError> {
    Ok(match request {
        ReadTerminalDiff::Repository {
            cwd,
            target,
            changes,
        } => read_repository(cwd, target, changes, git, preferences, full)?,
        ReadTerminalDiff::Text { id, label } => {
            let text = texts
                .diff_text(id)?
                .ok_or_else(|| ReadTerminalDiffError::TextMissing(id.clone()))?;
            let view = super::text_diff::view(
                &text,
                label.clone(),
                &gtl_models::diffs::ExtensionFilter::default(),
            )?;
            Comparison {
                title: format!("{label} · {} file(s)", view.files.len()),
                view,
                notes: Vec::new(),
                checkout: None,
                commits: TerminalCommits::default(),
            }
        }
    })
}

pub(super) struct Comparison {
    pub view: super::View,
    pub title: String,
    pub notes: Vec<String>,
    pub checkout: Option<TerminalCheckout>,
    pub commits: TerminalCommits,
}

fn read_repository(
    cwd: &Path,
    target: &DiffTarget,
    changes: &TerminalChanges,
    git: &impl GitClient,
    preferences: &impl RepositoryPreferenceReader,
    full: bool,
) -> Result<Comparison, ReadTerminalDiffError> {
    gtl_stage_trace::mark!("capture.start");
    let root = git
        .discover_top(cwd)?
        .ok_or_else(|| RepositoryFailure::NotARepository {
            path: cwd.to_path_buf(),
        })?;
    let head = git.head_state(&root)?;
    let filter = preferences.extension_filter(&root)?;
    gtl_stage_trace::mark!("capture.head.read");
    let computed = diff_computation::build(git, &root, target, &filter, preferences, None)?;
    gtl_stage_trace::mark!("capture.compact.built");
    let mut notes = notes_text(computed.notes);
    let listed = computed.view.commits.iter().map(project_commit).collect();
    let (shown, view, summary) = match changes {
        TerminalChanges::Comparison => {
            (TerminalChanges::Comparison, computed.view, computed.summary)
        }
        TerminalChanges::Commit(id) => {
            let abbreviated = id.abbreviated(CommitIdAbbreviation::TenCharacters);
            if let Some(commit) = computed.view.commits.iter().find(|commit| &commit.id == id) {
                (
                    TerminalChanges::Commit(id.clone()),
                    compute_commit_patch::commit_view(&root, commit, &filter, git)?,
                    format!("commit {abbreviated}"),
                )
            } else {
                notes.push(format!(
                    "Commit {abbreviated} is no longer in this comparison"
                ));
                (TerminalChanges::Comparison, computed.view, computed.summary)
            }
        }
        TerminalChanges::Uncommitted => {
            let uncommitted = diff_computation::build(
                git,
                &root,
                &DiffTarget::Base(GitRevision::head()),
                &filter,
                preferences,
                None,
            )?;
            notes = notes_text(uncommitted.notes);
            (
                TerminalChanges::Uncommitted,
                uncommitted.view,
                "uncommitted changes".to_owned(),
            )
        }
    };
    let commits = TerminalCommits::try_new(listed, shown)?;
    let view = fetch_full_context_diff::load_for_density(
        view,
        if full {
            gtl_models::viewer::DiffDensity::Full
        } else {
            gtl_models::viewer::DiffDensity::Compact
        },
        git,
    )?;
    gtl_stage_trace::mark!("capture.density.loaded");
    let title = match view.origin.repository() {
        Some(repository) => format!("{} · {} · {summary}", repository.name, repository.branch),
        None => format!("{} · {summary}", view.origin.name()),
    };
    if git.head_state(&root)? != head {
        return Err(ReadTerminalDiffError::CheckoutChanged);
    }
    gtl_stage_trace::mark!("capture.end");
    Ok(Comparison {
        view,
        title,
        notes,
        checkout: checkout(root, head),
        commits,
    })
}

fn notes_text(notes: Vec<crate::shared::notes::Note>) -> Vec<String> {
    notes.into_iter().map(|note| note.text).collect()
}

pub(super) fn checkout(repository: RepositoryRoot, head: GitHeadState) -> Option<TerminalCheckout> {
    match head {
        GitHeadState::Commit {
            head: GitHead::Branch(branch),
            ..
        } => Some(TerminalCheckout { repository, branch }),
        GitHeadState::Commit {
            head: GitHead::Detached,
            ..
        }
        | GitHeadState::Unborn { .. } => None,
    }
}

fn changed_rows(rows: &[Row]) -> impl Iterator<Item = (&RowKind, &str)> {
    rows.iter()
        .filter(|row| matches!(row.kind, RowKind::Added | RowKind::Removed))
        .map(|row| (&row.kind, row.text.as_str()))
}

fn project_rows(
    source: &DiffSourceLines,
    path: &Path,
    budget: &mut SnapshotBudget,
) -> Result<Vec<Row>, ReadTerminalDiffError> {
    let index = source.index();
    let mut parser = index.window_parser(ParseOptions::default(), SyntaxLanguage::from_path(path));
    let cancellation = ParseCancellation::default();
    let mut rows = Vec::new();
    let length = index.len(DiffRowLayout::Unified);
    for start in (0..length).step_by(128) {
        let parsed = parser
            .parse_range(
                |position| source.line(position),
                start..(start + 128).min(length),
                DiffRowLayout::Unified,
                &cancellation,
            )
            .map_err(anyhow::Error::new)?;
        let ParsedDiffWindowRows::Unified(lines) = parsed.rows else {
            return Err(anyhow::anyhow!("terminal parser returned split rows").into());
        };
        for line in lines {
            let row = project_row(&line);
            budget.add_row(&row)?;
            rows.push(row);
        }
    }
    Ok(rows)
}

pub(super) fn project_row(line: &gtl_parser::DiffRow) -> Row {
    let kind = match line.kind() {
        DiffRowKind::Meta => RowKind::Meta,
        DiffRowKind::Hunk => RowKind::Hunk,
        DiffRowKind::Context => RowKind::Context,
        DiffRowKind::Added => RowKind::Added,
        DiffRowKind::Removed => RowKind::Removed,
    };
    let text = match kind {
        RowKind::Meta | RowKind::Hunk => line.text(),
        RowKind::Context | RowKind::Added | RowKind::Removed => line.body(),
    };
    Row {
        kind,
        text: text.to_owned(),
        old_line_number: line
            .old_line_number()
            .map(gtl_parser::SourceLineNumber::into_inner),
        new_line_number: line
            .new_line_number()
            .map(gtl_parser::SourceLineNumber::into_inner),
        syntax: line
            .semantic_spans()
            .iter()
            .filter(|span| {
                matches!(kind, RowKind::Context | RowKind::Added | RowKind::Removed)
                    && span.byte_start() < span.byte_end()
            })
            .map(|span| ViewerCodeSpan {
                byte_start: span.byte_start(),
                byte_end: span.byte_end(),
                syntax_class: span.syntax_class().map(project_syntax_class),
                changed: false,
            })
            .collect(),
    }
}
