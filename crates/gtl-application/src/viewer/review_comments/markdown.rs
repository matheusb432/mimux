use std::fmt::Write as _;

use gtl_models::{
    paths::RepositoryRelativePath,
    recipes::{RecipeLabel, RecipeLabelChanges, RecipeLabelHead},
};

use super::ReviewComment;

const FENCE_BACKTICKS_MIN: usize = 3;

/// One file's comments in export order: current comments, then outdated ones.
pub(super) struct MarkdownFile<'file> {
    pub(super) path: &'file RepositoryRelativePath,
    pub(super) current: Vec<&'file ReviewComment>,
    pub(super) outdated: Vec<&'file ReviewComment>,
}

/// Renders `# Review: <comparison>`, then `## <path>` per file and one `### <path>:<lines>
/// (<side>)` section per comment with its fenced `diff` excerpt and verbatim text.
pub(super) fn render(comparison: &str, files: &[MarkdownFile<'_>]) -> String {
    let mut markdown = format!("# Review: {comparison}\n");
    for file in files {
        let path = file.path.to_string_lossy();
        let _ = write!(markdown, "\n## {path}\n");
        let comments = file
            .current
            .iter()
            .map(|comment| (*comment, false))
            .chain(file.outdated.iter().map(|comment| (*comment, true)));
        for (comment, outdated) in comments {
            let _ = write!(
                markdown,
                "\n### {path}:{} ({}){}\n\n",
                comment.anchor.lines,
                comment.anchor.side,
                if outdated { " — outdated" } else { "" }
            );
            let rows = comment.excerpt.rows();
            let fence = "`".repeat(fence_length(rows));
            let _ = writeln!(markdown, "{fence}diff");
            for row in rows {
                let _ = writeln!(markdown, "{row}");
            }
            let _ = write!(markdown, "{fence}\n\n{}\n", comment.text.trim_end());
        }
    }
    markdown
}

/// Names a comparison in English, as `base...head` when it compares two revisions.
pub(super) fn comparison_title(label: &RecipeLabel) -> String {
    match label {
        RecipeLabel::Named { name } => name.to_string(),
        RecipeLabel::Repository { repository } => repository.to_string(),
        RecipeLabel::Compared { base, head, .. } => match head {
            RecipeLabelHead::Revision { revision } => format!("{base}...{revision}"),
            RecipeLabelHead::WorkingTree => format!("{base}...working tree"),
        },
        RecipeLabel::Changes { changes, .. } => match changes {
            RecipeLabelChanges::Unpushed | RecipeLabelChanges::UnpushedCommits { .. } => {
                "unpushed commits".to_owned()
            }
            RecipeLabelChanges::WorkingTree { base } => format!("{base}...working tree"),
            RecipeLabelChanges::Commit { rev } => format!("commit {rev}"),
            RecipeLabelChanges::Range { range } => range.to_string(),
            RecipeLabelChanges::MergeInto { base } => format!("merge into {base}"),
            RecipeLabelChanges::Merge { branch, upstream } => format!("{branch} into {upstream}"),
            RecipeLabelChanges::LastCommits { count } => format!("last {count} commits"),
        },
    }
}

/// A fence longer than any backtick run in the excerpt, so excerpt rows never close it.
fn fence_length(rows: &[String]) -> usize {
    let longest_run = rows
        .iter()
        .flat_map(|row| row.split(|character| character != '`'))
        .map(str::len)
        .max()
        .unwrap_or(0);
    (longest_run + 1).max(FENCE_BACKTICKS_MIN)
}

#[cfg(test)]
mod tests {
    use gtl_models::diffs::{
        DiffReviewContentId, ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentId,
        ReviewCommentLines, ReviewCommentSide, ReviewCommentText,
    };

    use super::*;
    use crate::utils;

    fn comment(
        id: i64,
        side: ReviewCommentSide,
        (first, last): (u32, u32),
        excerpt: &[&str],
        text: &str,
    ) -> ReviewComment {
        ReviewComment {
            id: ReviewCommentId::try_new(id).unwrap(),
            path: utils::repository_relative_path("src/lexer.rs"),
            content_id: DiffReviewContentId::from_digest([0; 32]),
            anchor: ReviewCommentAnchor {
                side,
                lines: ReviewCommentLines::try_new(first, last).unwrap(),
            },
            excerpt: ReviewCommentExcerpt::from_rows(excerpt),
            text: ReviewCommentText::try_new(text.to_owned()).unwrap(),
        }
    }

    #[test]
    fn markdown_lists_current_then_outdated_comments_with_their_excerpts() {
        let path = utils::repository_relative_path("src/lexer.rs");
        let removed = comment(
            1,
            ReviewCommentSide::Old,
            (38, 38),
            &["-    let token = scan()?;"],
            "Delete the `From` impl\nif nothing else uses it.\n\n",
        );
        let range = comment(
            2,
            ReviewCommentSide::New,
            (40, 41),
            &[" if token.is_eof() {", "+    return Err(Eof);"],
            "Keep `Ok(Eof)`.",
        );
        let outdated = comment(
            3,
            ReviewCommentSide::New,
            (14, 14),
            &["+    UnexpectedEof,"],
            "Name this `Eof`.",
        );
        let markdown = render(
            "main...feature/lexer-errors",
            &[MarkdownFile {
                path: &path,
                current: vec![&removed, &range],
                outdated: vec![&outdated],
            }],
        );
        assert_eq!(
            markdown,
            "# Review: main...feature/lexer-errors\n\
             \n## src/lexer.rs\n\
             \n### src/lexer.rs:38 (old)\n\n```diff\n-    let token = scan()?;\n```\n\n\
             Delete the `From` impl\nif nothing else uses it.\n\
             \n### src/lexer.rs:40-41 (new)\n\n```diff\n if token.is_eof() {\n+    return Err(Eof);\n```\n\n\
             Keep `Ok(Eof)`.\n\
             \n### src/lexer.rs:14 (new) — outdated\n\n```diff\n+    UnexpectedEof,\n```\n\n\
             Name this `Eof`.\n"
        );
    }

    #[test]
    fn comparison_titles_name_both_revisions_or_the_working_tree() {
        let compared = |head| RecipeLabel::Compared {
            repository: utils::project_name("parser-kit"),
            base: utils::git_revision("main"),
            head,
        };
        assert_eq!(
            comparison_title(&compared(RecipeLabelHead::Revision {
                revision: utils::git_revision("feature/lexer-errors"),
            })),
            "main...feature/lexer-errors"
        );
        assert_eq!(
            comparison_title(&compared(RecipeLabelHead::WorkingTree)),
            "main...working tree"
        );
    }

    #[test]
    fn excerpt_fences_outgrow_backtick_runs_in_the_rows() {
        assert_eq!(fence_length(&[" plain".to_owned()]), 3);
        assert_eq!(fence_length(&[" ```rust".to_owned(), "+``".to_owned()]), 4);
    }
}
