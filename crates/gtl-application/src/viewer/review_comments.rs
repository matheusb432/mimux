//! Line comments a reviewer leaves on a viewer comparison, and their place in its rows.

mod anchor;
pub mod create_viewer_review_comment;
pub mod delete_viewer_review_comment;
pub mod edit_viewer_review_comment;
pub mod export_viewer_review;
pub mod list_review_comments;
mod markdown;

use gtl_models::{
    diffs::{
        DiffReviewContentId, ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentId,
        ReviewCommentText,
    },
    paths::RepositoryRelativePath,
};
use gtl_wire::viewer::{
    ViewerDiffLayout,
    review_comments::{ViewerReviewComment, ViewerReviewCommentPlacement, ViewerRowSpan},
};
use serde::Serialize;

use crate::{
    diffs::{FileDiff, View, source_lines::DiffSourceLines},
    recipes::{Recipe, RecipeOp, RecipeSource},
};

pub const REVIEW_COMMENTS_PER_COMPARISON_MAX: u32 = 500;

/// The comparison whose comments a tab shows: a repository with its unpinned operation, or the
/// label of stored diff text. Pins and tab names never separate comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReviewComparison(String);

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ReviewComparisonKey<'recipe> {
    Repository { root: String, op: &'recipe RecipeOp },
    Text { label: &'recipe str },
}

impl ReviewComparison {
    /// Returns `None` when the recipe's operation cannot be encoded as a stable key.
    #[must_use]
    pub fn for_recipe(recipe: &Recipe) -> Option<Self> {
        let recipe = recipe.unpinned();
        let key = match &recipe.source {
            RecipeSource::LocalRepo { root, op } => ReviewComparisonKey::Repository {
                root: root.to_string_lossy().into_owned(),
                op,
            },
            RecipeSource::Text(text) => ReviewComparisonKey::Text {
                label: text.label.as_ref(),
            },
        };
        serde_json::to_string(&key).ok().map(Self)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub id: ReviewCommentId,
    pub path: RepositoryRelativePath,
    /// The file content the comment was written on.
    pub content_id: DiffReviewContentId,
    pub anchor: ReviewCommentAnchor,
    pub excerpt: ReviewCommentExcerpt,
    pub text: ReviewCommentText,
}

pub(crate) struct OrderedComments {
    /// Comments on the shown content, in thread-row order.
    pub(crate) current: Vec<(ReviewComment, CurrentPlacement)>,
    /// Comments on other content at the same path, in creation order.
    pub(crate) outdated: Vec<ReviewComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CurrentPlacement {
    pub(crate) thread_row: u32,
    pub(crate) covered_rows: Option<ViewerRowSpan>,
}

pub(crate) fn order_file_comments(
    view: &View,
    file: &FileDiff,
    lines: &DiffSourceLines,
    layout: ViewerDiffLayout,
    comments: impl IntoIterator<Item = ReviewComment>,
) -> OrderedComments {
    let content_id = crate::diffs::review::file_review(&view.origin.review_scope(), file)
        .reference
        .content_id;
    let mut rows = anchor::SideRows::default();
    let mut current = Vec::new();
    let mut outdated = Vec::new();
    for comment in comments {
        if comment.content_id == content_id {
            let placement = rows.get(lines, comment.anchor.side).place(comment.anchor);
            current.push((
                placement.order_key(),
                placement.in_layout(lines, layout),
                comment,
            ));
        } else {
            outdated.push(comment);
        }
    }
    current.sort_by_key(|(order, _, comment)| (*order, comment.id));
    outdated.sort_by_key(|comment| comment.id);
    OrderedComments {
        current: current
            .into_iter()
            .map(|(_, placement, comment)| (comment, placement))
            .collect(),
        outdated,
    }
}

impl OrderedComments {
    pub(crate) fn into_viewer_comments(self) -> Vec<ViewerReviewComment> {
        let current = self
            .current
            .into_iter()
            .map(|(comment, placement)| ViewerReviewComment {
                id: comment.id,
                anchor: comment.anchor,
                text: comment.text,
                placement: ViewerReviewCommentPlacement::Current {
                    thread_row: placement.thread_row,
                    covered_rows: placement.covered_rows,
                },
            });
        let outdated = self
            .outdated
            .into_iter()
            .map(|comment| ViewerReviewComment {
                id: comment.id,
                anchor: comment.anchor,
                text: comment.text,
                placement: ViewerReviewCommentPlacement::Outdated {
                    excerpt: comment.excerpt,
                },
            });
        current.chain(outdated).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        recipes::{RecipeTarget, TextRecipeSource},
        utils,
    };

    #[test]
    fn comparisons_ignore_pins_and_names_but_separate_operations_and_repositories() {
        let unpushed = |pinned| {
            utils::viewer::recipe(RecipeOp::Diff {
                target: RecipeTarget::Unpushed { pinned },
            })
        };
        let mut named = unpushed(Some(utils::pinned_range("a", "b")));
        named.name = Some(utils::project_name("review"));
        let comparison = ReviewComparison::for_recipe(&unpushed(None)).unwrap();
        assert_eq!(
            ReviewComparison::for_recipe(&named),
            Some(comparison.clone())
        );
        let merge = utils::viewer::recipe(RecipeOp::MergeDiff {
            base: None,
            pinned: None,
        });
        assert_ne!(
            ReviewComparison::for_recipe(&merge),
            Some(comparison.clone())
        );
        let mut moved = unpushed(None);
        utils::viewer::set_root(
            &mut moved,
            utils::repository_root("//fixture.invalid/repositories/repos/other"),
        );
        assert_ne!(ReviewComparison::for_recipe(&moved), Some(comparison));
    }

    #[test]
    fn text_comparisons_follow_their_label_across_stored_texts() {
        let text = |id: &str| Recipe {
            source: RecipeSource::Text(TextRecipeSource {
                id: id.repeat(64).parse().unwrap(),
                label: utils::project_name("owner/repo main...feature"),
            }),
            name: None,
        };
        assert_eq!(
            ReviewComparison::for_recipe(&text("a")),
            ReviewComparison::for_recipe(&text("b"))
        );
    }
}
