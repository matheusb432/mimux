use gtl_models::paths::RepositoryRelativePath;

use crate::viewer::review_comments::{ReviewComment, ReviewComparison};

/// Reads the comments a comparison holds for the file paths a view shows.
pub trait ReviewCommentReader {
    fn review_comments(
        &self,
        comparison: &ReviewComparison,
        paths: &[RepositoryRelativePath],
    ) -> anyhow::Result<Vec<ReviewComment>>;
}

#[cfg(test)]
impl ReviewCommentReader for Vec<(ReviewComparison, ReviewComment)> {
    fn review_comments(
        &self,
        comparison: &ReviewComparison,
        paths: &[RepositoryRelativePath],
    ) -> anyhow::Result<Vec<ReviewComment>> {
        Ok(self
            .iter()
            .filter(|(stored, comment)| stored == comparison && paths.contains(&comment.path))
            .map(|(_, comment)| comment.clone())
            .collect())
    }
}

/// Review-mark fixtures hold no comments.
#[cfg(test)]
impl<S: std::hash::BuildHasher> ReviewCommentReader
    for std::collections::HashSet<gtl_models::diffs::DiffFileReviewReference, S>
{
    fn review_comments(
        &self,
        _: &ReviewComparison,
        _: &[RepositoryRelativePath],
    ) -> anyhow::Result<Vec<ReviewComment>> {
        Ok(Vec::new())
    }
}
