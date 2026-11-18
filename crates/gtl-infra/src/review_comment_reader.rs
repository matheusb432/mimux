use gtl_application::{
    ports::ReviewCommentReader,
    viewer::review_comments::{
        ReviewComment, ReviewComparison,
        list_review_comments::{self, ListReviewComments},
    },
};
use gtl_models::paths::RepositoryRelativePath;

use crate::app_state::SqliteAppState;

impl ReviewCommentReader for SqliteAppState {
    fn review_comments(
        &self,
        comparison: &ReviewComparison,
        paths: &[RepositoryRelativePath],
    ) -> anyhow::Result<Vec<ReviewComment>> {
        self.block_on(async {
            Ok(list_review_comments::execute(
                &ListReviewComments { comparison, paths },
                &mut *self.connection().await?,
            )
            .await?)
        })
    }
}
