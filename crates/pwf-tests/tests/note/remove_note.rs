use futures::future::BoxFuture;
use pwf_application::{
    note::{remove_note, remove_note::RemoveNoteError},
    ports::confirmation::{ConfirmationClient, ConfirmationClientError},
};
use pwf_models::{
    note::{NoteId, NoteTitle},
    project::{ProjectId, ProjectName},
};
use pwf_wire::{
    confirmation::RemoveNoteConfirmation,
    note::{RemoveNote, RemovedNoteOutcome},
};

use crate::support::{InMemoryStore, InMemoryStoreFailure, insert_project, project_note};

#[derive(Debug, thiserror::Error)]
#[error("sentinel store failure")]
struct SentinelStoreError;

struct TestConfirmation {
    accepted: bool,
    recorded: Vec<RemoveNoteConfirmation>,
}

impl TestConfirmation {
    fn accepting() -> Self {
        Self {
            accepted: true,
            recorded: Vec::new(),
        }
    }

    fn declining() -> Self {
        Self {
            accepted: false,
            recorded: Vec::new(),
        }
    }
}

impl ConfirmationClient for TestConfirmation {
    type Confirmation = RemoveNoteConfirmation;

    fn confirm(
        &mut self,
        confirmation: RemoveNoteConfirmation,
    ) -> BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        self.recorded.push(confirmation);
        let accepted = self.accepted;
        Box::pin(std::future::ready(Ok(accepted)))
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn full_prefixless_and_bare_identifiers_resolve(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    for identifier in [
        "FOO-NOTE-0007",
        concat!("foo", "-note-0007"),
        "note-0007",
        "7",
    ] {
        let store = InMemoryStore::default()
            .with_project_notes("foo", vec![project_note(7, "remember milk")]);
        let mut confirmation = TestConfirmation::accepting();

        let removed = remove_note::execute(
            RemoveNote {
                project_id: "FOO".parse().unwrap(),
                selector: identifier.parse().unwrap(),
            },
            &store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
            &mut confirmation,
        )
        .await
        .unwrap();

        assert!(matches!(
            removed,
            RemovedNoteOutcome::Removed(ref note) if note.id.as_ref() == "FOO-NOTE-0007"
        ));
        assert_eq!(
            confirmation.recorded,
            vec![RemoveNoteConfirmation {
                note_identifier: NoteId::try_new("FOO-NOTE-0007").unwrap(),
                project: ProjectName::try_new("foo").unwrap(),
                title: NoteTitle::try_new("remember milk").unwrap(),
            }]
        );
        assert_eq!(
            store.project_notes("foo"),
            Vec::<pwf_models::note::ProjectNote>::new()
        );
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn missing_note_wins_over_adapter_delete_failure(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default().with_failure(InMemoryStoreFailure::DeleteProjectNote);
    let mut confirmation = TestConfirmation::accepting();

    let error = remove_note::execute(
        RemoveNote {
            project_id: "foo".parse().unwrap(),
            selector: "1".parse().unwrap(),
        },
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &mut confirmation,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        RemoveNoteError::NoSuchNote {
            ref id,
            ref project,
        } if id.as_ref() == "FOO-NOTE-0001" && project.as_ref() == "foo"
    ));
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn identifier_from_another_project_is_rejected(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let store = InMemoryStore::default();
    let mut confirmation = TestConfirmation::accepting();

    let error = remove_note::execute(
        RemoveNote {
            project_id: "foo".parse().unwrap(),
            selector: "BAR-NOTE-0001".parse().unwrap(),
        },
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &mut confirmation,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        RemoveNoteError::ProjectMismatch {
            ref selector,
            ref project_id,
        } if selector.to_string() == "BAR-NOTE-0001"
            && project_id == &ProjectId::try_new("FOO").unwrap()
    ));
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn decline_preserves_the_note(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let store =
        InMemoryStore::default().with_project_notes("foo", vec![project_note(7, "remember milk")]);
    let mut confirmation = TestConfirmation::declining();

    let outcome = remove_note::execute(
        RemoveNote {
            project_id: "foo".parse().unwrap(),
            selector: "7".parse().unwrap(),
        },
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &mut confirmation,
    )
    .await
    .unwrap();

    assert!(matches!(outcome, RemovedNoteOutcome::Aborted { .. }));
    assert_eq!(
        store.project_notes("foo"),
        vec![project_note(7, "remember milk")]
    );
}

#[test]
fn store_error_preserves_display_and_root_cause() {
    let error = RemoveNoteError::Store(anyhow::Error::new(SentinelStoreError));

    assert_eq!(error.to_string(), "sentinel store failure");
    let source = match error {
        RemoveNoteError::Store(source) => Some(source),
        _ => None,
    };
    assert!(source.is_some());
    let source = source.unwrap();
    assert!(source.downcast_ref::<SentinelStoreError>().is_some());
    assert_eq!(source.root_cause().to_string(), "sentinel store failure");
}
