//! Consistent snapshot for client reconciliation (REQ-CORE-002, REQ-ARC-002).

use crate::{Store, StoreError};

/// One task as of the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapTask {
    /// Task id.
    pub task_id: String,
    /// Task kind.
    pub kind: String,
    /// Task state.
    pub state: String,
    /// Revision.
    pub revision: i64,
    /// Attempts used.
    pub attempts: i32,
}

/// One run with its tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapRun {
    /// Run id.
    pub run_id: String,
    /// Run state.
    pub state: String,
    /// Revision.
    pub revision: i64,
    /// Tasks.
    pub tasks: Vec<SnapTask>,
}

/// State and the cursor it is consistent with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Head cursor at the snapshot instant.
    pub cursor: i64,
    /// Retention floor.
    pub floor: i64,
    /// Policy revision.
    pub policy_revision: i64,
    /// The principal's runs.
    pub runs: Vec<SnapRun>,
    /// Effects awaiting reconciliation in those runs.
    pub unknown_effects: i64,
}

impl Store {
    /// Reads cursor, policy revision and the principal's runs in ONE repeatable-read transaction, so
    /// the state is exactly the state after event `cursor`.
    pub async fn snapshot(&self, principal_id: &str) -> Result<Snapshot, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c
            .build_transaction()
            .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()
            .await?;
        let h = tx
            .query_one(
                "select head, floor from core.stream_head where singleton",
                &[],
            )
            .await?;
        let (cursor, floor): (i64, i64) = (h.get(0), h.get(1));
        let policy_revision: i64 = tx
            .query_one(
                "select revision from security.policy_state where singleton",
                &[],
            )
            .await?
            .get(0);
        let mut runs: Vec<SnapRun> = Vec::new();
        for r in tx
            .query(
                "select run_id::text, state, revision from execution.run
                 where principal_id = $1 order by created_at desc, run_id limit 200",
                &[&principal_id],
            )
            .await?
        {
            runs.push(SnapRun {
                run_id: r.get(0),
                state: r.get(1),
                revision: r.get(2),
                tasks: Vec::new(),
            });
        }
        for r in tx
            .query(
                "select t.run_id::text, t.task_id::text, t.kind, t.state, t.revision, t.attempts
                 from execution.task t join execution.run r using (run_id)
                 where r.principal_id = $1 and r.run_id = any(
                    select run_id from execution.run where principal_id = $1
                    order by created_at desc, run_id limit 200)
                 order by t.created_at, t.task_id",
                &[&principal_id],
            )
            .await?
        {
            let rid: String = r.get(0);
            if let Some(run) = runs.iter_mut().find(|x| x.run_id == rid) {
                run.tasks.push(SnapTask {
                    task_id: r.get(1),
                    kind: r.get(2),
                    state: r.get(3),
                    revision: r.get(4),
                    attempts: r.get(5),
                });
            }
        }
        let unknown_effects: i64 = tx
            .query_one(
                "select count(*) from execution.effect e join execution.task t using (task_id)
                 join execution.run r using (run_id) where r.principal_id = $1 and e.state = 'UNKNOWN'",
                &[&principal_id],
            )
            .await?
            .get(0);
        tx.commit().await?;
        Ok(Snapshot {
            cursor,
            floor,
            policy_revision,
            runs,
            unknown_effects,
        })
    }
}
