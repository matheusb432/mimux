use std::time::Duration;

use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_models::failure::{Failure, ViewerFailure};
use gtl_wire::{
    proto, v1,
    viewer::{
        ViewerActiveState, ViewerActiveView, ViewerFileSummary,
        review_comments::{
            CreateViewerReviewComment, DeleteViewerReviewComment, EditViewerReviewComment,
            ExportViewerReview, ReviewCommentAnchor, ReviewCommentLines, ReviewCommentSide,
            ReviewCommentText, ViewerReviewCommentPlacement, ViewerReviewExport,
            ViewerReviewExportFormat,
        },
    },
};
use tonic::transport::Channel;

use super::{ServerHarness, TestResult, live_views::ready_shell};

type Client = v1::viewer_service_client::ViewerServiceClient<Channel>;

async fn active(client: &mut Client) -> TestResult<ViewerActiveView> {
    let shell = tokio::time::timeout(Duration::from_secs(10), ready_shell(client)).await??;
    let ViewerActiveState::Ready { view } = shell.active else {
        return Err("expected a ready diff".into());
    };
    Ok(*view)
}

fn file<'view>(view: &'view ViewerActiveView, path: &str) -> TestResult<&'view ViewerFileSummary> {
    Ok(view
        .files
        .iter()
        .find(|file| file.path.to_str() == Some(path))
        .ok_or("missing file")?)
}

fn new_lines(first: u32, last: u32) -> TestResult<ReviewCommentAnchor> {
    Ok(ReviewCommentAnchor {
        side: ReviewCommentSide::New,
        lines: ReviewCommentLines::try_new(first, last)?,
    })
}

fn text(value: &str) -> TestResult<ReviewCommentText> {
    Ok(ReviewCommentText::try_new(value.to_owned())?)
}

async fn export(
    client: &mut Client,
    view: &ViewerActiveView,
    format: ViewerReviewExportFormat,
) -> TestResult<ViewerReviewExport> {
    let response = client
        .export_viewer_review(proto::review_comments::encode_export_request(
            ExportViewerReview {
                identity: view.identity,
                format,
            },
        ))
        .await?
        .into_inner();
    Ok(proto::review_comments::decode_export_response(response)?)
}

#[tokio::test(flavor = "multi_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one journey follows a comment through edits, outdating, export, and restart"
)]
async fn review_comments_follow_their_comparison_through_changes_exports_and_restart() -> TestResult
{
    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(std::fs::canonicalize(directory.path())?.join("repo"));
    repository.write("lexer.rs", "one\ntwo\nthree\nfour\nfive\n");
    repository.commit_all("base");
    repository.git(&["switch", "-qc", "feature"]);
    repository.write("lexer.rs", "one\nTWO\nthree\nfour\nFIVE\n");
    let data = directory.path().join("data");
    let database = SqliteAppState::open_for_test(&data).await?;
    let mut recipe = super::working_tree_recipe(repository.root());
    if let gtl_application::recipes::RecipeSource::LocalRepo { op, .. } = &mut recipe.source {
        *op = gtl_application::recipes::RecipeOp::Diff {
            target: gtl_application::recipes::RecipeTarget::Base {
                rev: gtl_models::git::GitRevision::main(),
            },
        };
    }
    super::seed_live_tabs(&database, [recipe]).await?;
    let server = ServerHarness::start(&data, Some(data.join("settings.toml"))).await?;
    let mut client = Client::new(server.native_channel());
    let view = active(&mut client).await?;
    let lexer = file(&view, "lexer.rs")?;
    let create = |anchor, value: &str| -> TestResult<v1::CreateViewerReviewCommentRequest> {
        Ok(proto::review_comments::encode_create_request(
            CreateViewerReviewComment {
                identity: view.identity,
                file: lexer.id.clone(),
                anchor,
                text: text(value)?,
            },
        ))
    };
    let created = client
        .create_viewer_review_comment(create(new_lines(2, 2)?, "Keep `two` lowercase.")?)
        .await?
        .into_inner();
    let rejected = client
        .create_viewer_review_comment(create(new_lines(2, 40)?, "Out of the hunk")?)
        .await
        .unwrap_err();
    assert_eq!(rejected.code(), tonic::Code::InvalidArgument);
    assert!(matches!(
        proto::failure::decode_status(&rejected),
        proto::failure::StatusFailure::Decoded(Failure::Viewer(
            ViewerFailure::ReviewCommentAnchorInvalid
        ))
    ));

    let view = active(&mut client).await?;
    let comments = &file(&view, "lexer.rs")?.review_comments;
    assert_eq!(comments.len(), 1);
    assert_eq!(i64::from(comments[0].id), created.id);
    let ViewerReviewCommentPlacement::Current {
        thread_row,
        covered_rows: Some(covered),
    } = comments[0].placement
    else {
        return Err("expected a current comment covering its line".into());
    };
    assert_eq!((covered.first(), covered.last()), (thread_row, thread_row));
    let ViewerReviewExport::Markdown(markdown) =
        export(&mut client, &view, ViewerReviewExportFormat::Markdown).await?
    else {
        return Err("expected Markdown".into());
    };
    assert!(markdown.starts_with("# Review: "));
    assert!(markdown.contains(
        "\n## lexer.rs\n\n### lexer.rs:2 (new)\n\n```diff\n+TWO\n```\n\nKeep `two` lowercase.\n"
    ));

    client
        .edit_viewer_review_comment(proto::review_comments::encode_edit_request(
            EditViewerReviewComment {
                id: comments[0].id,
                text: text("Rename `TWO`.")?,
            },
        ))
        .await?;
    repository.write("lexer.rs", "one\nTwo\nthree\nfour\nFIVE\n");
    client
        .refresh_viewer_tab(v1::RefreshViewerTabRequest {
            tab_id: view.identity.tab_id.into(),
        })
        .await?;
    let view = loop {
        let view = active(&mut client).await?;
        if file(&view, "lexer.rs")?
            .review_comments
            .iter()
            .any(|comment| {
                matches!(
                    comment.placement,
                    ViewerReviewCommentPlacement::Outdated { .. }
                )
            })
        {
            break view;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let comment = &file(&view, "lexer.rs")?.review_comments[0];
    assert_eq!(comment.text.as_str(), "Rename `TWO`.");
    let ViewerReviewCommentPlacement::Outdated { excerpt } = &comment.placement else {
        return Err("expected an outdated comment".into());
    };
    assert_eq!(excerpt.rows(), ["+TWO"]);
    let ViewerReviewExport::Artifact(artifact) =
        export(&mut client, &view, ViewerReviewExportFormat::Artifact).await?
    else {
        return Err("expected an artifact".into());
    };
    let html = std::fs::read_to_string(artifact.as_path())?;
    assert!(
        artifact
            .as_path()
            .starts_with(data.join("artifacts").join("reviews"))
    );
    assert!(html.contains("class=\"outdated-comments\"") && html.contains("Rename `TWO`."));

    let delete =
        proto::review_comments::encode_delete_request(DeleteViewerReviewComment { id: comment.id });
    client.delete_viewer_review_comment(delete).await?;
    client.delete_viewer_review_comment(delete).await?;
    let view = active(&mut client).await?;
    assert_eq!(file(&view, "lexer.rs")?.review_comments.len(), 0);
    let missing = client
        .edit_viewer_review_comment(v1::EditViewerReviewCommentRequest {
            id: comment.id.into(),
            text: "again".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);

    let lexer = file(&view, "lexer.rs")?;
    client
        .create_viewer_review_comment(proto::review_comments::encode_create_request(
            CreateViewerReviewComment {
                identity: view.identity,
                file: lexer.id.clone(),
                anchor: ReviewCommentAnchor {
                    side: ReviewCommentSide::Old,
                    lines: ReviewCommentLines::try_new(5, 5)?,
                },
                text: text("Restore `five`.")?,
            },
        ))
        .await?;
    server.stop().await?;
    let restarted = ServerHarness::start(&data, Some(data.join("settings.toml"))).await?;
    let mut client = Client::new(restarted.native_channel());
    let restored = active(&mut client).await?;
    let comments = &file(&restored, "lexer.rs")?.review_comments;
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].text.as_str(), "Restore `five`.");
    assert!(matches!(
        comments[0].placement,
        ViewerReviewCommentPlacement::Current { .. }
    ));
    restarted.stop().await?;
    Ok(())
}
