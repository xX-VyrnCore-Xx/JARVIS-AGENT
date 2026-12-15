//! Deletion, export and tombstones (REQ-DAT-005, REQ-PRV-005).

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::OffsetDateTime;
use tokio_postgres::Transaction;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// A record that something was deleted on purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tombstone {
    /// Subject kind (`run`).
    pub kind: String,
    /// Subject identifier.
    pub subject_id: String,
    /// Deletion time as Unix seconds.
    pub deleted_at_unix: i64,
}

async fn purge_run(tx: &Transaction<'_>, run_id: Uuid) -> Result<u64, StoreError> {
    let mut n = 0;
    n += tx
        .execute(
            "delete from execution.trace_event where trace_id in
               (select trace_id from execution.run where run_id = $1)",
            &[&run_id],
        )
        .await?;
    for sql in [
        "delete from execution.effect where task_id in (select task_id from execution.task where run_id = $1)",
        "delete from execution.attempt where task_id in (select task_id from execution.task where run_id = $1)",
        "delete from execution.task where run_id = $1",
        "delete from execution.run where run_id = $1",
    ] {
        n += tx.execute(sql, &[&run_id]).await?;
    }
    Ok(n)
}

impl Store {
    /// Permanently deletes a finished run and everything under it, leaving a tombstone and an audit
    /// record that carries only the id. Active runs must be cancelled first.
    pub async fn delete_run(&self, run_id: Uuid, now: OffsetDateTime) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let st = tx
            .query_opt(
                "select state from execution.run where run_id = $1 for update",
                &[&run_id],
            )
            .await?;
        match st.map(|r| r.get::<_, String>(0)).as_deref() {
            None => {
                return Err(StoreError::Rejected(DomainError {
                    class: ErrorClass::InvalidArgument,
                    code: "run.unknown",
                    message: "unknown run",
                    retryable: false,
                }));
            }
            Some("ACTIVE") => {
                return Err(StoreError::Rejected(DomainError {
                    class: ErrorClass::Conflict,
                    code: "run.active",
                    message: "cancel the run before deleting it",
                    retryable: false,
                }));
            }
            Some(_) => {}
        }
        purge_run(&tx, run_id).await?;
        tx.execute(
            "insert into core.tombstone (kind, subject_id, deleted_at) values ('run', $1, $2)
             on conflict do nothing",
            &[&run_id.to_string(), &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "run.deleted",
                subject: &run_id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// All tombstones (carried with every backup).
    pub async fn tombstones(&self) -> Result<Vec<Tombstone>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select kind, subject_id, extract(epoch from deleted_at)::bigint from core.tombstone order by kind, subject_id",
            &[],
        )
        .await?
        .iter()
        .map(|r| Tombstone { kind: r.get(0), subject_id: r.get(1), deleted_at_unix: r.get(2) })
        .collect())
    }

    /// Merges tombstones from another source (a newer backup) and re-applies every tombstone so
    /// obsolete restored records are removed. Returns how many records were purged.
    pub async fn apply_tombstones(
        &self,
        extra: &[Tombstone],
        now: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        for t in extra {
            let at = OffsetDateTime::from_unix_timestamp(t.deleted_at_unix).unwrap_or(now);
            tx.execute(
                "insert into core.tombstone (kind, subject_id, deleted_at) values ($1, $2, $3) on conflict do nothing",
                &[&t.kind, &t.subject_id, &at],
            )
            .await?;
        }
        let mut purged = 0;
        for r in tx
            .query("select kind, subject_id from core.tombstone", &[])
            .await?
        {
            if let Ok(id) = Uuid::parse_str(&r.get::<_, String>(1)) {
                match r.get::<_, String>(0).as_str() {
                    "run" => purged += purge_run(&tx, id).await?,
                    "memory" => {
                        purged += tx
                            .execute("delete from core.memory where memory_id = $1", &[&id])
                            .await?;
                    }
                    _ => {}
                }
            }
        }
        if purged > 0 {
            append(
                &tx,
                &AuditEvent {
                    actor: "core",
                    action: "tombstones.reapplied",
                    subject: "-",
                    outcome: &format!("purged={purged}"),
                },
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(purged)
    }

    /// Owner export of everything held about a principal's runs, as JSON.
    pub async fn export_principal_data(&self, principal_id: &str) -> Result<String, StoreError> {
        let c = self.pool().get().await?;
        let mut runs = Vec::new();
        for r in c
            .query(
                "select run_id::text, state, revision, trace_id from execution.run where principal_id = $1 order by created_at, run_id",
                &[&principal_id],
            )
            .await?
        {
            let run_id: String = r.get(0);
            let tasks: Vec<serde_json::Value> = c
                .query(
                    "select task_id::text, kind, params, state, attempts from execution.task
                     where run_id = $1::text::uuid order by created_at, task_id",
                    &[&run_id],
                )
                .await?
                .iter()
                .map(|t| serde_json::json!({
                    "task_id": t.get::<_, String>(0), "kind": t.get::<_, String>(1),
                    "params": t.get::<_, String>(2), "state": t.get::<_, String>(3),
                    "attempts": t.get::<_, i32>(4),
                }))
                .collect();
            runs.push(serde_json::json!({
                "run_id": run_id, "state": r.get::<_, String>(1), "revision": r.get::<_, i64>(2),
                "trace_id": r.get::<_, String>(3), "tasks": tasks,
            }));
        }
        let out = serde_json::json!({ "principal_id": principal_id, "runs": runs });
        Ok(out.to_string())
    }
}
