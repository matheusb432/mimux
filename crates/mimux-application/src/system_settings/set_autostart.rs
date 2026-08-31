use anyhow::Context as _;
use sqlx::{Connection as _, SqliteConnection};
use thiserror::Error;

use crate::ports::{AutostartManager, AutostartManagerError};

#[derive(Clone, Copy, Debug)]
pub struct SetAutostart {
    pub enabled: bool,
}

#[derive(Debug, Error)]
pub enum SetAutostartError {
    #[error("native autostart is unavailable")]
    Unavailable(#[source] AutostartManagerError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
    #[error(
        "saving autostart failed and restoring the previous native state also failed: \
         persistence: {persistence}; restore: {restore}"
    )]
    Inconsistent {
        persistence: anyhow::Error,
        restore: AutostartManagerError,
    },
}

/// Applies native autostart and commits the matching global setting as one serialized operation.
#[cqrsy::command]
pub async fn execute(
    command: SetAutostart,
    connection: &mut SqliteConnection,
    manager: &impl AutostartManager,
) -> Result<(), SetAutostartError> {
    let mut transaction = connection
        .begin_with("BEGIN IMMEDIATE")
        .await
        .context("serializing the autostart setting change")?;
    let previous: bool = sqlx::query_scalar!(
        r#"
        SELECT autostart_enabled AS "autostart_enabled: bool"
        FROM system_settings
        WHERE system_settings_id = 1
        "#,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading the current autostart setting")?
    .context("global system settings row is missing")?;

    manager
        .set_enabled(command.enabled)
        .await
        .map_err(set_autostart_error)?;

    let save = sqlx::query!(
        r#"
        UPDATE system_settings
        SET autostart_enabled = ?1
        WHERE system_settings_id = 1
        "#,
        command.enabled,
    )
    .execute(&mut *transaction)
    .await
    .context("saving the autostart setting")
    .and_then(|result| {
        (result.rows_affected() == 1)
            .then_some(())
            .context("global system settings row is missing")
    });
    if let Err(error) = save {
        return Err(restore_after_persistence_failure(manager, previous, error).await);
    }
    if let Err(error) = transaction
        .commit()
        .await
        .context("committing the autostart setting")
    {
        return Err(restore_after_persistence_failure(manager, previous, error).await);
    }
    Ok(())
}

fn set_autostart_error(error: AutostartManagerError) -> SetAutostartError {
    match error {
        error @ AutostartManagerError::Unavailable(_) => SetAutostartError::Unavailable(error),
        AutostartManagerError::Unexpected(source) => SetAutostartError::Unexpected(
            source.context("changing native autostart unexpectedly failed"),
        ),
    }
}

async fn restore_after_persistence_failure(
    manager: &impl AutostartManager,
    previous: bool,
    persistence: anyhow::Error,
) -> SetAutostartError {
    match manager.set_enabled(previous).await {
        Ok(()) => SetAutostartError::Unexpected(persistence),
        Err(restore) => SetAutostartError::Inconsistent {
            persistence,
            restore,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::system_settings::set_autostart;

    #[derive(Clone, Default)]
    struct RecordingAutostartManager {
        changes: Arc<Mutex<Vec<bool>>>,
    }

    impl AutostartManager for RecordingAutostartManager {
        fn set_enabled(
            &self,
            enabled: bool,
        ) -> impl Future<Output = Result<(), AutostartManagerError>> {
            self.changes.lock().unwrap().push(enabled);
            std::future::ready(Ok(()))
        }
    }

    struct UnexpectedAutostartManager;

    impl AutostartManager for UnexpectedAutostartManager {
        fn set_enabled(
            &self,
            _enabled: bool,
        ) -> impl Future<Output = Result<(), AutostartManagerError>> {
            std::future::ready(Err(AutostartManagerError::Unexpected(anyhow::anyhow!(
                "failed"
            ))))
        }
    }

    async fn settings_connection() -> SqliteConnection {
        let mut connection = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE system_settings (\
                system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),\
                terminal_shell_lifecycle TEXT NOT NULL,\
                autostart_enabled INTEGER NOT NULL CHECK (autostart_enabled IN (0, 1))\
            ) STRICT",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO system_settings (\
                system_settings_id, terminal_shell_lifecycle, autostart_enabled\
            ) VALUES (1, 'shell', 0)",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        connection
    }

    #[tokio::test]
    async fn applies_native_autostart_and_persists_the_same_state() {
        let mut connection = settings_connection().await;
        let manager = RecordingAutostartManager::default();

        set_autostart::execute(SetAutostart { enabled: true }, &mut connection, &manager)
            .await
            .unwrap();

        let enabled: bool = sqlx::query_scalar(
            "SELECT autostart_enabled FROM system_settings WHERE system_settings_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert!(enabled);
        assert_eq!(*manager.changes.lock().unwrap(), [true]);
    }

    #[tokio::test]
    async fn restores_native_autostart_when_persistence_fails() {
        let mut connection = settings_connection().await;
        sqlx::query(
            "CREATE TRIGGER reject_autostart_update \
             BEFORE UPDATE OF autostart_enabled ON system_settings \
             BEGIN SELECT RAISE(ABORT, 'rejected'); END",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        let manager = RecordingAutostartManager::default();

        let error =
            set_autostart::execute(SetAutostart { enabled: true }, &mut connection, &manager)
                .await
                .unwrap_err();

        assert!(matches!(error, SetAutostartError::Unexpected(_)));
        assert_eq!(*manager.changes.lock().unwrap(), [true, false]);
    }

    #[tokio::test]
    async fn keeps_unexpected_native_failures_internal() {
        let mut connection = settings_connection().await;

        let error = set_autostart::execute(
            SetAutostart { enabled: true },
            &mut connection,
            &UnexpectedAutostartManager,
        )
        .await
        .unwrap_err();

        assert!(matches!(error, SetAutostartError::Unexpected(_)));
    }
}
