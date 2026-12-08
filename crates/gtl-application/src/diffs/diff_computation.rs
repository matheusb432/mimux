use gtl_models::{
    diffs::{AppliedExtensionFilter, CommitIdAbbreviation, DiffViewTitle, ExtensionFilter},
    git::{GitDiffSpec, GitRange, GitRevision},
    paths::RepositoryRoot,
    timestamps::MachineTimestamp,
};

use crate::{
    diffs::{
        DiffTarget, PinnedRange, RepositoryOrigin, View, ViewOrigin,
        assemble::{DiffData, assemble},
        extension_filter_note,
        range::DiffRanges,
        range_view::RangeView,
        view::sort_files_tree_order,
    },
    ports::GitClient,
    shared::notes::Note,
};

pub(super) struct DiffComputation {
    pub(super) view: View,
    pub(super) summary: String,
    pub(super) notes: Vec<Note>,
}

pub(super) struct ResolvedTarget {
    pub(super) base_ref: GitRevision,
    pub(super) io_ranges: DiffRanges,
    view_ranges: DiffRanges,
    title: DiffViewTitle,
    pub(super) fallback_to_branch: bool,
}

impl ResolvedTarget {
    fn pinned(pin: &PinnedRange, base_ref: GitRevision, title: DiffViewTitle) -> Self {
        Self {
            base_ref,
            io_ranges: DiffRanges::exact(pin.to_git_range()),
            view_ranges: DiffRanges::exact(pin.to_display_range()),
            title,
            fallback_to_branch: false,
        }
    }

    fn same_ranges(
        base_ref: GitRevision,
        ranges: DiffRanges,
        title: DiffViewTitle,
        fallback_to_branch: bool,
    ) -> Self {
        Self {
            base_ref,
            io_ranges: ranges.clone(),
            view_ranges: ranges,
            title,
            fallback_to_branch,
        }
    }
}

pub(super) fn build(
    git: &impl GitClient,
    top: &RepositoryRoot,
    target: &DiffTarget,
    filter: &ExtensionFilter,
    comparisons: &impl crate::ports::ProjectComparisonReader,
    changes_since: Option<&MachineTimestamp>,
) -> Result<DiffComputation, crate::projects::comparison::ComparisonError> {
    let mut notes = Vec::new();
    let branch = git.current_branch(top)?;
    let repo_name = top.project_name();

    let ResolvedTarget {
        base_ref,
        io_ranges,
        view_ranges,
        title,
        fallback_to_branch,
    } = resolve_target_ranges(git, top, target, &mut notes, comparisons)?;
    let range_view = RangeView::new(&view_ranges.diff, title);

    let DiffData {
        spec,
        commits,
        mut files,
        hidden_paths,
        full_context,
    } = assemble(
        git,
        top,
        &io_ranges.diff,
        io_ranges.log.as_ref(),
        filter,
        changes_since,
    )?;
    sort_files_tree_order(&mut files);

    let view = View {
        file_filter: crate::diffs::file_filter::DiffFileFilter::new(spec, filter.clone()),
        origin: ViewOrigin::Repository(RepositoryOrigin {
            name: repo_name.clone(),
            root: top.clone(),
            branch,
            upstream: base_ref.clone(),
        }),
        title: range_view.title,
        cmd: range_view.cmd,
        foot: range_view.foot,
        commits,
        files,
        full_context,
        extension_filter: AppliedExtensionFilter::from_hidden(filter, hidden_paths),
    };
    notes.extend(extension_filter_note::note(&view));

    let summary = summary(target, &base_ref, fallback_to_branch, view.commits.len());
    Ok(DiffComputation {
        view,
        summary,
        notes,
    })
}

/// Describes what the comparison shows, as its title states it.
pub(super) fn summary(
    target: &DiffTarget,
    base_ref: &GitRevision,
    fallback_to_branch: bool,
    commit_count: usize,
) -> String {
    match target {
        DiffTarget::Range { .. } | DiffTarget::Commit(_) => base_ref.to_string(),
        DiffTarget::Base(_) => format!("{base_ref}..working"),
        DiffTarget::Merge { .. } => format!("to merge into {base_ref}"),
        DiffTarget::Unpushed { .. } if fallback_to_branch => {
            format!("branch changes against {base_ref}")
        }
        DiffTarget::Unpushed { .. } => format!("{commit_count} unpushed commit(s)"),
        DiffTarget::Last { count, .. } => format!("last {count} commit(s)"),
    }
}

pub(super) fn resolve_target_ranges(
    git: &impl GitClient,
    top: &RepositoryRoot,
    target: &DiffTarget,
    notes: &mut Vec<Note>,
    comparisons: &impl crate::ports::ProjectComparisonReader,
) -> Result<ResolvedTarget, crate::projects::comparison::ComparisonError> {
    let resolved = match target {
        DiffTarget::Range {
            pinned: Some(pin), ..
        }
        | DiffTarget::Last {
            pinned: Some(pin), ..
        } => ResolvedTarget::pinned(
            pin,
            GitRevision::from(&pin.to_display_range()),
            DiffViewTitle::Diff,
        ),
        DiffTarget::Range {
            range,
            pinned: None,
        } => {
            verify_exact_range(git, top, range)?;
            ResolvedTarget::same_ranges(
                GitRevision::from(range),
                DiffRanges::exact(range.clone()),
                DiffViewTitle::Diff,
                false,
            )
        }
        DiffTarget::Base(base)
            if *base == GitRevision::head() && !git.revision_exists(top, base)? =>
        {
            ResolvedTarget::same_ranges(
                base.clone(),
                DiffRanges::working_tree(base),
                DiffViewTitle::Diff,
                false,
            )
        }
        DiffTarget::Base(base) => {
            git.verify_commit(top, base)?;
            let short = git.resolve_commit_id(top, base)?;
            let short =
                GitRevision::abbreviated_commit(&short, CommitIdAbbreviation::TenCharacters);
            ResolvedTarget {
                base_ref: short.clone(),
                io_ranges: DiffRanges::working_tree(base),
                view_ranges: DiffRanges::working_tree(&short),
                title: DiffViewTitle::Diff,
                fallback_to_branch: false,
            }
        }
        DiffTarget::Commit(rev) => resolve_commit_range(git, top, rev)?,
        DiffTarget::Merge {
            base,
            pinned: Some(pin),
        } => ResolvedTarget::pinned(pin, base.clone(), DiffViewTitle::MergeDiff),
        DiffTarget::Merge { base, pinned: None } => {
            git.verify_commit(top, base)?;
            ResolvedTarget::same_ranges(
                base.clone(),
                DiffRanges::merge(base),
                DiffViewTitle::MergeDiff,
                false,
            )
        }
        DiffTarget::Unpushed { pinned: Some(pin) } => {
            ResolvedTarget::pinned(pin, pin.to_display_base(), DiffViewTitle::Diff)
        }
        DiffTarget::Unpushed { pinned: None } => {
            let comparison = crate::projects::comparison::resolve(top, git, comparisons)?;
            let base = comparison.reference();
            let (ranges, fallback) = match comparison {
                crate::projects::comparison::ResolvedComparison::Upstream { .. } => {
                    (DiffRanges::unpushed(&base), false)
                }
                crate::projects::comparison::ResolvedComparison::Branch { .. } => {
                    notes.push(Note::info(format!(
                        "no upstream; comparing branch changes against {}",
                        comparison.name()
                    )));
                    (DiffRanges::merge(&base), true)
                }
            };
            ResolvedTarget::same_ranges(base, ranges, DiffViewTitle::Diff, fallback)
        }

        DiffTarget::Last {
            count,
            pinned: None,
        } => {
            let range = GitRange::head_commits(*count);
            verify_exact_range(git, top, &range)?;
            ResolvedTarget::same_ranges(
                GitRevision::from(&range),
                DiffRanges::exact(range),
                DiffViewTitle::Diff,
                false,
            )
        }
    };
    Ok(resolved)
}

fn resolve_commit_range(
    git: &impl GitClient,
    top: &RepositoryRoot,
    rev: &GitRevision,
) -> anyhow::Result<ResolvedTarget> {
    let id = git.resolve_commit_id(top, rev)?;
    let log_range = GitRange::single_commit(&id);
    let commit = git
        .log_commits(top, &log_range)?
        .into_iter()
        .find(|commit| commit.id == id)
        .ok_or_else(|| anyhow::anyhow!("commit metadata is unavailable"))?;
    let (parent, parent_short) = match commit.parents.first() {
        Some(parent) => (
            GitRevision::from(parent),
            GitRevision::abbreviated_commit(parent, CommitIdAbbreviation::TenCharacters),
        ),
        None => (
            GitRevision::try_new(super::EMPTY_TREE_ID)?,
            GitRevision::try_new(super::EMPTY_TREE_ABBREVIATED_ID)?,
        ),
    };
    let rev_short = GitRevision::abbreviated_commit(&id, CommitIdAbbreviation::TenCharacters);
    let view_range = GitRange::two_dot(&parent_short, &rev_short);
    Ok(ResolvedTarget {
        base_ref: GitRevision::from(&view_range),
        io_ranges: DiffRanges {
            diff: GitDiffSpec::Range(GitRange::two_dot(&parent, &GitRevision::from(&id))),
            log: Some(log_range),
        },
        view_ranges: DiffRanges::exact(view_range),
        title: DiffViewTitle::Diff,
        fallback_to_branch: false,
    })
}

fn verify_exact_range(
    git: &impl GitClient,
    top: &RepositoryRoot,
    range: &GitRange,
) -> anyhow::Result<()> {
    let Some((start, end)) = range.as_ref().split_once("..") else {
        anyhow::bail!("range must use <start>..<end>");
    };
    if start.trim().is_empty() || end.trim().is_empty() {
        anyhow::bail!("range must use <start>..<end>");
    }
    let start = GitRevision::try_new(start.to_owned())?;
    let end = GitRevision::try_new(end.to_owned())?;
    git.verify_commit(top, &start)?;
    git.verify_commit(top, &end)?;
    Ok(())
}
