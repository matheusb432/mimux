use std::time::Duration;

use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_wire::{
    diff_review::SetDiffFileReviewed,
    proto, v1,
    viewer::{ViewerActiveState, ViewerActiveView},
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

#[tokio::test(flavor = "multi_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one journey checks shared versions through refresh and server restart"
)]
async fn diff_reviews_keep_exact_versions_across_refresh_and_restart() -> TestResult {
    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(std::fs::canonicalize(directory.path())?.join("repo"));
    repository.write("a.rs", "first\n");
    repository.write("b.rs", "first\n");
    repository.write("binary.bin", b"\0first");
    repository.commit_all("base");
    repository.git(&["switch", "-qc", "feature"]);
    repository.write("a.rs", "reviewed a\n");
    repository.write("b.rs", "reviewed b\n");
    repository.write("binary.bin", b"\0reviewed");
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
    let initial = active(&mut client).await?;
    assert_eq!(initial.files.len(), 3);
    let tab_id = initial.identity.tab_id;
    for file in &initial.files {
        let reference = file
            .review
            .as_ref()
            .ok_or("missing viewer review reference")?
            .reference
            .clone();
        let request = proto::diff_review::encode_set(&SetDiffFileReviewed {
            file: reference,
            reviewed: true,
        });
        client.set_diff_file_reviewed(request.clone()).await?;
        client.set_diff_file_reviewed(request).await?;
    }
    assert!(
        active(&mut client)
            .await?
            .files
            .iter()
            .all(|file| file.review.as_ref().is_some_and(|review| review.reviewed))
    );
    repository.commit_all("reviewed changes");
    repository.git(&[
        "commit",
        "--amend",
        "--allow-empty",
        "-qm",
        "amended message",
    ]);
    client
        .refresh_viewer_tab(v1::RefreshViewerTabRequest {
            tab_id: tab_id.into(),
        })
        .await?;
    assert!(
        active(&mut client)
            .await?
            .files
            .iter()
            .all(|file| file.review.as_ref().is_some_and(|review| review.reviewed))
    );
    repository.write("a.rs", "edited a\n");
    repository.write("binary.bin", b"\0changed!");
    client
        .refresh_viewer_tab(v1::RefreshViewerTabRequest {
            tab_id: tab_id.into(),
        })
        .await?;
    let refreshed = active(&mut client).await?;
    for file in &refreshed.files {
        assert_eq!(
            file.review
                .as_ref()
                .ok_or("missing viewer review")?
                .reviewed,
            file.path.to_str() == Some("b.rs")
        );
    }
    let review = refreshed
        .files
        .iter()
        .find(|file| file.path.to_str() == Some("a.rs"))
        .and_then(|file| file.review.as_ref())
        .ok_or("missing a.rs review")?;
    client
        .set_diff_file_reviewed(proto::diff_review::encode_set(&SetDiffFileReviewed {
            file: review.reference.clone(),
            reviewed: true,
        }))
        .await?;
    let marked = active(&mut client).await?;
    assert!(
        marked
            .files
            .iter()
            .find(|file| file.path.to_str() == Some("a.rs"))
            .and_then(|file| file.review.as_ref())
            .is_some_and(|review| review.reviewed)
    );
    assert_eq!(
        client
            .set_diff_file_reviewed(v1::SetDiffFileReviewedRequest {
                file: None,
                reviewed: Some(true)
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    server.stop().await?;
    let restarted = ServerHarness::start(&data, Some(data.join("settings.toml"))).await?;
    let mut client = Client::new(restarted.native_channel());
    let restored = active(&mut client).await?;
    assert_eq!(
        restored
            .files
            .iter()
            .map(|file| &file.review)
            .collect::<Vec<_>>(),
        marked
            .files
            .iter()
            .map(|file| &file.review)
            .collect::<Vec<_>>()
    );
    restarted.stop().await?;
    Ok(())
}
