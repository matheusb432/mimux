//! SQLite history of task changes and the request results that caused them.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
};

use anyhow::Context as _;
use pwf_application::ports::task_change_log::{
    NewTaskRequest, TaskChangeLog, TaskChangeLogError, TaskChangeSnapshot,
};
use pwf_models::{
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};
use pwf_wire::{
    change::{
        BoxName, ChangeRecordedAt, ChangeSeq, NewTaskChange, RecordedTaskRequest,
        RequestFingerprint, RequestId, TaskChange, TaskChangeBounds, TaskChangeKind,
        TaskChangeOrigin,
    },
    task::TaskMutationSummary,
};
use sqlx::SqlitePool;

/// SQLite `strftime` modifier selecting how long changes and request results stay retained.
const RETENTION_MODIFIER: &str = "-7 days";
const RETAINED_CHANGES_MAX: i64 = 100_000;

/// Shares the process pool; callers serialize appends.
#[derive(Clone)]
pub struct SqliteTaskChangeLog {
    pool: SqlitePool,
}

impl SqliteTaskChangeLog {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

struct ChangeRow {
    seq: i64,
    task_id: String,
    kind: String,
    status: Option<String>,
    revision: Option<String>,
    origin: String,
    box_name: Option<String>,
    request_id: Option<String>,
    recorded_at: String,
}

fn change_from_row(row: ChangeRow) -> anyhow::Result<TaskChange> {
    let origin = match row.origin.as_str() {
        "request" => TaskChangeOrigin::Request {
            box_name: row.box_name.map(BoxName::try_new).transpose()?,
            request_id: row.request_id.map(RequestId::try_new).transpose()?,
        },
        "file" => TaskChangeOrigin::File,
        other => anyhow::bail!("unknown change origin {other:?}"),
    };
    Ok(TaskChange {
        seq: change_seq(row.seq)?,
        recorded_at: ChangeRecordedAt::try_new(row.recorded_at)?,
        task_id: TaskId::try_new(row.task_id)?,
        kind: TaskChangeKind::try_from(row.kind.as_str())?,
        status: row
            .status
            .map(|status| status.parse::<TaskStatus>())
            .transpose()?,
        revision: row.revision.map(ContentRevision::try_new).transpose()?,
        origin,
    })
}

fn change_seq(value: i64) -> anyhow::Result<ChangeSeq> {
    Ok(ChangeSeq::new(
        u64::try_from(value).context("change sequence is negative")?,
    ))
}

fn stored_seq(value: ChangeSeq) -> anyhow::Result<i64> {
    i64::try_from(value.get()).context("change sequence exceeds the stored range")
}

fn log_error(context: &'static str) -> impl FnOnce(anyhow::Error) -> TaskChangeLogError {
    move |source| TaskChangeLogError(source.context(context))
}

impl TaskChangeLog for SqliteTaskChangeLog {
    async fn find_request(
        &self,
        id: &RequestId,
    ) -> Result<Option<RecordedTaskRequest>, TaskChangeLogError> {
        let id = id.as_ref();
        let row = sqlx::query!(
            r#"SELECT fingerprint AS "fingerprint!", task_id AS "task_id!",
                task_title AS "task_title!", task_status AS "task_status!"
            FROM tasks_task_requests
            WHERE request_id = ?
                AND recorded_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?)"#,
            id,
            RETENTION_MODIFIER,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(anyhow::Error::new)
        .map_err(log_error("reading a request result"))?;
        row.map(|row| {
            Ok(RecordedTaskRequest {
                fingerprint: RequestFingerprint::try_new(row.fingerprint)?,
                task: TaskMutationSummary {
                    id: TaskId::try_new(row.task_id)?,
                    title: row.task_title,
                    status: row.task_status.parse()?,
                },
            })
        })
        .transpose()
        .map_err(log_error("decoding a stored request result"))
    }

    async fn record(
        &self,
        change: NewTaskChange,
        request: Option<NewTaskRequest>,
    ) -> Result<TaskChange, TaskChangeLogError> {
        record(&self.pool, change, request)
            .await
            .map_err(log_error("recording a task change"))
    }

    async fn latest_change(&self, id: &TaskId) -> Result<Option<TaskChange>, TaskChangeLogError> {
        let id = id.as_ref();
        sqlx::query_as!(
            ChangeRow,
            r#"SELECT seq AS "seq!", task_id AS "task_id!", kind AS "kind!", status, revision,
                origin AS "origin!", box_name, request_id, recorded_at AS "recorded_at!"
            FROM tasks_task_changes
            WHERE task_id = ?
            ORDER BY seq DESC
            LIMIT 1"#,
            id,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(anyhow::Error::new)
        .and_then(|row| row.map(change_from_row).transpose())
        .map_err(log_error("reading a task's latest change"))
    }

    async fn latest_changes(
        &self,
        ids: &BTreeSet<TaskId>,
    ) -> Result<BTreeMap<TaskId, TaskChange>, TaskChangeLogError> {
        let read = async {
            if ids.is_empty() {
                return Ok(BTreeMap::new());
            }
            let ids = serde_json::to_string(&ids.iter().map(TaskId::as_ref).collect::<Vec<_>>())?;
            let rows = sqlx::query_as!(
                ChangeRow,
                r#"SELECT changes.seq AS "seq!", changes.task_id AS "task_id!",
                    changes.kind AS "kind!", changes.status, changes.revision,
                    changes.origin AS "origin!", changes.box_name, changes.request_id,
                    changes.recorded_at AS "recorded_at!"
                FROM json_each(?) AS requested
                JOIN tasks_task_changes AS changes ON changes.seq = (
                    SELECT seq FROM tasks_task_changes WHERE task_id = requested.value
                    ORDER BY seq DESC LIMIT 1
                )"#,
                ids,
            )
            .fetch_all(&self.pool)
            .await?;
            let mut latest = BTreeMap::new();
            for row in rows {
                let change = change_from_row(row)?;
                latest.insert(change.task_id.clone(), change);
            }
            anyhow::Ok(latest)
        };
        read.await
            .map_err(log_error("reading tasks' latest changes"))
    }

    async fn read_page(
        &self,
        after: Option<ChangeSeq>,
        limit: NonZeroUsize,
    ) -> Result<TaskChangeSnapshot, TaskChangeLogError> {
        let read = async {
            let mut transaction = self.pool.begin().await?;
            let first: Option<i64> = sqlx::query_scalar!("SELECT MIN(seq) FROM tasks_task_changes")
                .fetch_one(&mut *transaction)
                .await?;
            // SQLx cannot describe the internal sequence table; its single column is an integer.
            let head: Option<i64> = sqlx::query_scalar(
                "SELECT seq FROM sqlite_sequence WHERE name = 'tasks_task_changes'",
            )
            .fetch_optional(&mut *transaction)
            .await?;
            let bounds = TaskChangeBounds {
                first: first.map(change_seq).transpose()?,
                head: head.map_or(Ok(ChangeSeq::BEFORE_FIRST), change_seq)?,
            };
            // Future cursors, including those beyond SQLite's range, reach application validation.
            let after = stored_seq(after.unwrap_or(bounds.head).min(bounds.head))?;
            let limit = i64::try_from(limit.get()).context("change page limit is too large")?;
            let changes = sqlx::query_as!(
                ChangeRow,
                r#"SELECT seq AS "seq!", task_id AS "task_id!", kind AS "kind!", status,
                    revision, origin AS "origin!", box_name, request_id,
                    recorded_at AS "recorded_at!"
                FROM tasks_task_changes
                WHERE seq > ?
                ORDER BY seq
                LIMIT ?"#,
                after,
                limit,
            )
            .fetch_all(&mut *transaction)
            .await?
            .into_iter()
            .map(change_from_row)
            .collect::<anyhow::Result<Vec<_>>>()?;
            transaction.commit().await?;
            anyhow::Ok(TaskChangeSnapshot { bounds, changes })
        };
        read.await.map_err(log_error("reading task changes"))
    }
}

async fn record(
    pool: &SqlitePool,
    change: NewTaskChange,
    request: Option<NewTaskRequest>,
) -> anyhow::Result<TaskChange> {
    let NewTaskChange {
        task_id,
        kind,
        status,
        revision,
        origin,
    } = change;
    let (box_name, request_id) = match &origin {
        TaskChangeOrigin::Request {
            box_name,
            request_id,
        } => (
            box_name.as_ref().map(AsRef::as_ref),
            request_id.as_ref().map(AsRef::as_ref),
        ),
        TaskChangeOrigin::File => (None, None),
    };
    let task_id_value = task_id.as_ref();
    let kind_value = kind.as_str();
    let status_value = status.map(TaskStatus::as_str);
    let revision_value = revision.as_ref().map(AsRef::as_ref);
    let origin_value = origin.as_str();
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Consume SQLITE_DONE before relying on the returned row.
    let row = sqlx::query!(
        r#"INSERT INTO tasks_task_changes
            (task_id, kind, status, revision, origin, box_name, request_id)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        RETURNING seq AS "seq!", recorded_at AS "recorded_at!""#,
        task_id_value,
        kind_value,
        status_value,
        revision_value,
        origin_value,
        box_name,
        request_id,
    )
    .fetch_all(&mut *transaction)
    .await?
    .pop()
    .context("inserting a task change returned no row")?;
    sqlx::query!(
        "DELETE FROM tasks_task_requests
        WHERE recorded_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?)",
        RETENTION_MODIFIER,
    )
    .execute(&mut *transaction)
    .await?;
    if let Some(NewTaskRequest { request, task }) = &request {
        let id = request.id.as_ref();
        let fingerprint = request.fingerprint.as_ref();
        let task_id = task.id.as_ref();
        let task_status = task.status.as_str();
        // A concurrent duplicate keeps the first result, which retries must return.
        sqlx::query!(
            "INSERT INTO tasks_task_requests (request_id, fingerprint, task_id, task_title, task_status)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (request_id) DO NOTHING",
            id,
            fingerprint,
            task_id,
            task.title,
            task_status,
        )
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query!(
        "DELETE FROM tasks_task_changes
        WHERE recorded_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?) OR seq <= ? - ?",
        RETENTION_MODIFIER,
        row.seq,
        RETAINED_CHANGES_MAX,
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(TaskChange {
        seq: change_seq(row.seq)?,
        recorded_at: ChangeRecordedAt::try_new(row.recorded_at)?,
        task_id,
        kind,
        status,
        revision,
        origin,
    })
}

#[cfg(test)]
mod tests;
