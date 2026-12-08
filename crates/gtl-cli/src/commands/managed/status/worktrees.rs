use std::path::Path;

use gtl_models::{
    git::{AheadBehind, CommitCount},
    paths::RepositoryRoot,
    repository::{
        status::StatusChanges,
        worktree_status::{
            BaseDivergence, PrimaryComparison, UpstreamDivergence, WorktreeBase, WorktreeStatus,
            WorktreeStatuses,
        },
    },
};
use gtl_wire::{proto::worktree_status::decode_statuses, v1};

use super::StatusColorPalette;
use crate::{
    commands::managed::{ManagedOptions, ManagedRun},
    failure::CommandFailure,
    server_client::ServerClient,
};

const COLUMN_GAP: &str = "  ";

pub(crate) fn run_status_worktrees(
    directory: &Path,
    options: &ManagedOptions,
) -> ManagedRun<WorktreeStatus> {
    let result = (|| {
        let response =
            ServerClient::connect()?.get_worktree_statuses(v1::GetWorktreeStatusesRequest {
                repository_path: directory.to_string_lossy().into_owned(),
            })?;
        let statuses = decode_statuses(response)?;
        let stdout = format_statuses(&statuses, options)?;
        Ok::<_, anyhow::Error>(ManagedRun {
            exit: crate::ExitCode::Ok,
            results: statuses.into_parts().1,
            stdout,
            stderr: String::new(),
        })
    })();
    result.unwrap_or_else(|error| {
        ManagedRun::failed(&CommandFailure::from_error(&error), Some("status"))
    })
}

fn format_statuses(
    statuses: &WorktreeStatuses,
    options: &ManagedOptions,
) -> anyhow::Result<String> {
    if options.output.is_json() {
        return serde_json::to_string_pretty(statuses).map_err(Into::into);
    }
    let palette = options
        .output
        .color_enabled()
        .then(StatusColorPalette::from_embedded_toml)
        .transpose()?;
    Ok(format_table(statuses, palette.as_ref()))
}

fn format_table(statuses: &WorktreeStatuses, palette: Option<&StatusColorPalette>) -> String {
    let rows = statuses
        .worktrees()
        .iter()
        .map(|status| {
            (
                base_badge(status.base),
                upstream_badge(&status.upstream, status.changes),
                status.path.project_name().to_string(),
                status.branch_label(),
            )
        })
        .collect::<Vec<_>>();
    let base_width = column_width("Base", rows.iter().map(|row| row.0.width()));
    let upstream_width = column_width("Upstream", rows.iter().map(|row| row.1.width()));
    let name_width = column_width("Worktree", rows.iter().map(|row| row.2.chars().count()));
    let mut lines = vec![
        header(statuses),
        format!(
            "{}{COLUMN_GAP}{}{COLUMN_GAP}{}{COLUMN_GAP}Branch",
            pad("Base", base_width),
            pad("Upstream", upstream_width),
            pad("Worktree", name_width),
        ),
    ];
    lines.extend(rows.iter().map(|(base, upstream, name, branch)| {
        format!(
            "{}{}{COLUMN_GAP}{}{}{COLUMN_GAP}{}{COLUMN_GAP}{branch}",
            base.render(palette),
            " ".repeat(base_width - base.width()),
            upstream.render(palette),
            " ".repeat(upstream_width - upstream.width()),
            pad(name, name_width),
        )
    }));
    lines.join("\n")
}

fn header(statuses: &WorktreeStatuses) -> String {
    let compared = |primary: &RepositoryRoot| {
        let primary = primary.project_name();
        match statuses.primary_comparison() {
            PrimaryComparison::Unregistered => format!("{primary} has no comparison branch"),
            PrimaryComparison::Branch(branch) => format!("{primary} is compared with {branch}"),
            PrimaryComparison::Missing(branch) => {
                format!("{primary}'s comparison branch {branch} is missing")
            }
        }
    };
    match statuses.base() {
        WorktreeBase::Branch { primary, branch } => format!(
            "Base: {branch}, checked out in {}; {}",
            primary.project_name(),
            compared(primary)
        ),
        WorktreeBase::Detached { primary, commit } => {
            let short = commit.as_ref().get(..7).unwrap_or(commit.as_ref());
            format!(
                "Base: {}'s detached HEAD at {short}; {}",
                primary.project_name(),
                compared(primary)
            )
        }
        WorktreeBase::Comparison { reference } => {
            format!("Base: {reference} (no primary checkout)")
        }
        WorktreeBase::MissingComparison { branch } => {
            format!("Base: none, comparison branch {branch} is missing (no primary checkout)")
        }
    }
}

fn column_width(title: &str, widths: impl Iterator<Item = usize>) -> usize {
    widths.chain([title.chars().count()]).max().unwrap_or(0)
}

fn pad(text: &str, width: usize) -> String {
    format!(
        "{text}{}",
        " ".repeat(width.saturating_sub(text.chars().count()))
    )
}

enum Token {
    Ahead(CommitCount),
    Behind(CommitCount),
    Check,
    /// Uncommitted-change markers such as `!?`, written against the token before them.
    Markers(&'static str),
    Text(String),
}

struct Badge(Vec<Token>);

impl Badge {
    fn width(&self) -> usize {
        self.render(None).chars().count()
    }

    fn render(&self, palette: Option<&StatusColorPalette>) -> String {
        let mut inner = String::new();
        for (index, token) in self.0.iter().enumerate() {
            if index > 0 && !matches!(token, Token::Markers(_)) {
                inner.push(' ');
            }
            match (token, palette) {
                (Token::Ahead(count), Some(palette)) => {
                    inner.push_str(&palette.ahead_arrow.paint("⇡"));
                    inner.push_str(&count.to_string());
                }
                (Token::Ahead(count), None) => {
                    inner.push('⇡');
                    inner.push_str(&count.to_string());
                }
                (Token::Behind(count), _) => {
                    inner.push('⇣');
                    inner.push_str(&count.to_string());
                }
                (Token::Check, Some(palette)) => inner.push_str(&palette.checkmark.paint("✓")),
                (Token::Check, None) => inner.push('✓'),
                (Token::Markers(markers), Some(palette)) => {
                    inner.push_str(&palette.change_markers.paint(markers));
                }
                (Token::Markers(markers), None) => inner.push_str(markers),
                (Token::Text(text), _) => inner.push_str(text),
            }
        }
        match palette {
            Some(palette) => format!(
                "\x1b[1m{}{inner}{}\x1b[0m",
                palette.brackets.paint("["),
                palette.brackets.paint("]")
            ),
            None => format!("[{inner}]"),
        }
    }
}

fn counts_tokens(counts: AheadBehind) -> Vec<Token> {
    let zero = CommitCount::default();
    let mut tokens = Vec::new();
    if counts.ahead != zero {
        tokens.push(Token::Ahead(counts.ahead));
    }
    if counts.behind != zero {
        tokens.push(Token::Behind(counts.behind));
    }
    tokens
}

fn base_badge(base: BaseDivergence) -> Badge {
    Badge(match base {
        BaseDivergence::Counted(counts) if counts == AheadBehind::default() => vec![Token::Check],
        BaseDivergence::Counted(counts) => counts_tokens(counts),
        BaseDivergence::NoBase => vec![Token::Text("—".to_owned())],
        BaseDivergence::Unavailable => vec![Token::Text("unavailable".to_owned())],
    })
}

/// The upstream counts and the uncommitted-change markers, as `gtl s` writes them for a
/// repository.
fn upstream_badge(upstream: &UpstreamDivergence, changes: StatusChanges) -> Badge {
    let local = |label: &str, local_only: CommitCount| {
        if local_only == CommitCount::default() {
            label.to_owned()
        } else {
            format!("{label}, {local_only} local")
        }
    };
    let mut tokens = match upstream {
        UpstreamDivergence::Tracked { counts, .. } => counts_tokens(*counts),
        UpstreamDivergence::Gone { local_only, .. } => {
            vec![Token::Text(local("gone", *local_only))]
        }
        UpstreamDivergence::NoUpstream { local_only } => {
            vec![Token::Text(local("no upstream", *local_only))]
        }
        UpstreamDivergence::Unavailable => vec![Token::Text("unavailable".to_owned())],
    };
    match changes {
        StatusChanges::Clean => {}
        StatusChanges::Changed { .. } => tokens.push(Token::Markers(changes.symbols())),
        StatusChanges::Unavailable => tokens.push(Token::Text("status-unavailable".to_owned())),
    }
    if tokens.is_empty() {
        tokens.push(Token::Check);
    }
    Badge(tokens)
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::{BranchName, GitHead, GitRefName, RemoteName},
        paths::RepositoryRoot,
        projects::comparison::ComparisonRef,
        repository::{PathCount, worktree_status::UpstreamBranch},
    };

    use super::*;

    fn root(name: &str) -> RepositoryRoot {
        RepositoryRoot::try_new(format!("//fixture.invalid/work/{name}").into()).unwrap()
    }

    fn counts(ahead: u64, behind: u64) -> AheadBehind {
        AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        }
    }

    fn tracked(ahead: u64, behind: u64) -> UpstreamDivergence {
        UpstreamDivergence::Tracked {
            upstream: UpstreamBranch {
                remote: Some(RemoteName::origin()),
                name: GitRefName::try_new("origin/branch").unwrap(),
            },
            counts: counts(ahead, behind),
        }
    }

    fn status(
        name: &str,
        branch: &str,
        base: BaseDivergence,
        upstream: UpstreamDivergence,
        changes: StatusChanges,
    ) -> WorktreeStatus {
        WorktreeStatus {
            path: root(name),
            head: Some(GitHead::Branch(BranchName::try_new(branch).unwrap())),
            base,
            upstream,
            changes,
        }
    }

    fn statuses(base: WorktreeBase, comparison: PrimaryComparison) -> WorktreeStatuses {
        let dirty = StatusChanges::from_counts(PathCount::new(1), PathCount::new(2));
        WorktreeStatuses::new(
            base,
            comparison,
            vec![
                status(
                    "stacked",
                    "feat/stacked",
                    BaseDivergence::Counted(counts(22, 0)),
                    tracked(0, 0),
                    StatusChanges::Clean,
                ),
                status(
                    "hotfixes",
                    "hotfix/perf",
                    BaseDivergence::Counted(counts(0, 138)),
                    tracked(12, 0),
                    dirty,
                ),
                status(
                    "local",
                    "feat/local",
                    BaseDivergence::Counted(counts(25, 38)),
                    UpstreamDivergence::NoUpstream {
                        local_only: CommitCount::new(6),
                    },
                    StatusChanges::Clean,
                ),
                status(
                    "acme",
                    "feat/base",
                    BaseDivergence::Counted(counts(49, 0)),
                    tracked(0, 0),
                    StatusChanges::Clean,
                ),
                status(
                    "merged",
                    "feat/merged",
                    BaseDivergence::Unavailable,
                    UpstreamDivergence::Gone {
                        upstream: UpstreamBranch {
                            remote: Some(RemoteName::origin()),
                            name: GitRefName::try_new("origin/feat/merged").unwrap(),
                        },
                        local_only: CommitCount::new(0),
                    },
                    StatusChanges::Unavailable,
                ),
            ],
        )
    }

    #[test]
    fn table_aligns_base_and_upstream_columns_under_a_header_naming_the_base() {
        let base = WorktreeBase::Branch {
            primary: root("acme"),
            branch: BranchName::try_new("feat/base").unwrap(),
        };
        assert_eq!(
            format_table(
                &statuses(
                    base,
                    PrimaryComparison::Branch(ComparisonRef::Local(BranchName::main()))
                ),
                None
            ),
            [
                "Base: feat/base, checked out in acme; acme is compared with main",
                "Base           Upstream                   Worktree  Branch",
                "[⇡49]          [✓]                        acme      feat/base",
                "[⇣138]         [⇡12!?]                    hotfixes  hotfix/perf",
                "[⇡25 ⇣38]      [no upstream, 6 local]     local     feat/local",
                "[unavailable]  [gone status-unavailable]  merged    feat/merged",
                "[⇡22]          [✓]                        stacked   feat/stacked",
            ]
            .join("\n")
        );
    }

    #[test]
    fn header_names_a_detached_primary_and_a_missing_primary_or_comparison() {
        let primary = || WorktreeBase::Branch {
            primary: root("acme"),
            branch: BranchName::try_new("feat/base").unwrap(),
        };
        assert_eq!(
            header(&statuses(
                primary(),
                PrimaryComparison::Missing(BranchName::main())
            )),
            "Base: feat/base, checked out in acme; acme's comparison branch main is missing"
        );
        let detached = WorktreeBase::Detached {
            primary: root("acme"),
            commit: gtl_models::diffs::CommitId::try_new(
                "bf388168aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            )
            .unwrap(),
        };
        assert_eq!(
            header(&statuses(detached, PrimaryComparison::Unregistered)),
            "Base: acme's detached HEAD at bf38816; acme has no comparison branch"
        );
        let origin_main = || ComparisonRef::RemoteTracking {
            remote: RemoteName::origin(),
            branch: BranchName::main(),
        };
        assert_eq!(
            header(&statuses(
                primary(),
                PrimaryComparison::Branch(origin_main())
            )),
            "Base: feat/base, checked out in acme; acme is compared with origin/main"
        );
        let bare = WorktreeBase::Comparison {
            reference: origin_main(),
        };
        assert_eq!(
            header(&statuses(bare, PrimaryComparison::Unregistered)),
            "Base: origin/main (no primary checkout)"
        );
        let bare_without_comparison = WorktreeBase::MissingComparison {
            branch: BranchName::main(),
        };
        assert_eq!(
            header(&statuses(
                bare_without_comparison,
                PrimaryComparison::Unregistered
            )),
            "Base: none, comparison branch main is missing (no primary checkout)"
        );
    }

    #[test]
    fn colors_arrows_checkmarks_markers_and_brackets_without_changing_widths() {
        let palette = StatusColorPalette::from_embedded_toml().unwrap();
        let badge = upstream_badge(
            &tracked(1, 2),
            StatusChanges::from_counts(PathCount::new(1), PathCount::new(0)),
        );
        let painted = badge.render(Some(&palette));
        assert!(painted.starts_with("\x1b[1m"));
        assert!(painted.contains("⇡\x1b[39m1 ⇣2"));
        assert!(painted.contains("m!\x1b[39m"));
        assert_eq!(badge.width(), "[⇡1 ⇣2!]".chars().count());
        assert!(
            base_badge(BaseDivergence::Counted(AheadBehind::default()))
                .render(Some(&palette))
                .contains("✓\x1b[39m")
        );
    }
}
