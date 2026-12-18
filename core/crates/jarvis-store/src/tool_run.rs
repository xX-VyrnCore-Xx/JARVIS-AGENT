//! Durable tool-run state machine with revision CAS and one event per transition
//! (REQ-EXE-001, REQ-EXE-003, REQ-EXE-006).

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

fn reject(code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class: ErrorClass::Conflict,
        code,
        message,
        retryable: false,
    })
}

/// What is recorded when a run is proposed.
#[derive(Debug, Clone)]
pub struct NewRun<'a> {
    /// Acting principal.
    pub principal: &'a str,
    /// Tool name.
    pub tool: &'a str,
    /// Target path (relative to the workspace).
    pub target: &'a str,
    /// Digest of action, target and canonical arguments.
    pub params_digest: [u8; 32],
    /// `low`, `medium` or `high`.
    pub risk: &'a str,
    /// sha256 the postcondition must observe, for writing tools.
    pub expect_sha256: Option<&'a str>,
    /// First state: `WAITING_APPROVAL` or `READY`.
    pub state: &'a str,
}

/// A stored run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    /// Id.
    pub run_id: Uuid,
    /// Principal.
    pub principal_id: String,
    /// Tool.
    pub tool: String,
    /// Target path.
    pub target: String,
    /// State.
    pub state: String,
    /// Revision, +1 per transition.
    pub revision: i64,
    /// Expected post-state hash.
    pub expect_sha256: Option<String>,
    /// Observed post-state hash.
    pub result_sha256: Option<String>,
    /// Short reason.
    pub detail: Option<String>,
}

const ALLOWED: &[(&str, &str)] = &[
    ("WAITING_APPROVAL", "READY"),
    ("WAITING_APPROVAL", "CANCELLED"),
    ("READY", "RUNNING"),
    ("READY", "CANCELLED"),
    ("RUNNING", "VERIFYING"),
    ("RUNNING", "FAILED"),
    ("RUNNING", "SUCCEEDED"),
    ("RUNNING", "UNKNOWN_EFFECT"),
    ("VERIFYING", "SUCCEEDED"),
    ("VERIFYING", "FAILED"),
    ("VERIFYING", "UNKNOWN_EFFECT"),
    ("UNKNOWN_EFFECT", "SUCCEEDED"),
    ("UNKNOWN_EFFECT", "FAILED"),
];

fn row(r: &tokio_postgres::Row) -> RunRow {
    RunRow {
        run_id: r.get(0),
        principal_id: r.get(1),
        tool: r.get(2),
        target: r.get(3),
        state: r.get(4),
        revision: r.get(5),
        expect_sha256: r.get(6),
        result_sha256: r.get(7),
        detail: r.get(8),
    }
}

const COLS: &str =
    "run_id, principal_id, tool, target, state, revision, expect_sha256, result_sha256, detail";

impl Store {
    /// Creates a run in `WAITING_APPROVAL` or `READY`.
    pub async fn create_tool_run(
        &self,
        n: &NewRun<'_>,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        if !matches!(n.state, "WAITING_APPROVAL" | "READY") {
            return Err(reject(
                "run.bad_initial_state",
                "a run starts waiting for approval or ready",
            ));
        }
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "insert into core.tool_run (run_id, principal_id, tool, target, params_digest, risk, state, expect_sha256, created_at, updated_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
            &[&id, &n.principal, &n.tool, &n.target, &n.params_digest.as_slice(), &n.risk, &n.state, &n.expect_sha256, &now],
        )
        .await?;
        tx.execute("insert into core.tool_run_event (run_id, seq, from_state, to_state, at) values ($1, 1, null, $2, $3)", &[&id, &n.state, &now]).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Moves a run `from` -> `to` iff it is currently in `from` (compare-and-set) and the edge is legal.
    pub async fn transition_tool_run(
        &self,
        run: Uuid,
        from: &str,
        to: &str,
        result_sha256: Option<&str>,
        detail: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<RunRow, StoreError> {
        if !ALLOWED.contains(&(from, to)) {
            return Err(reject(
                "run.illegal_transition",
                "that state change is not allowed",
            ));
        }
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = tx
            .query_opt(
                &format!(
                    "update core.tool_run set state = $3, revision = revision + 1, updated_at = $4,
                            result_sha256 = coalesce($5, result_sha256), detail = coalesce($6, detail)
                     where run_id = $1 and state = $2 returning {COLS}"
                ),
                &[&run, &from, &to, &now, &result_sha256, &detail],
            )
            .await?;
        let Some(r) = r else {
            return Err(reject(
                "run.state_changed",
                "the run is no longer in the expected state",
            ));
        };
        let out = row(&r);
        tx.execute(
            "insert into core.tool_run_event (run_id, seq, from_state, to_state, at) values ($1, $2, $3, $4, $5)",
            &[&run, &out.revision, &from, &to, &now],
        )
        .await?;
        tx.commit().await?;
        Ok(out)
    }

    /// One run.
    pub async fn get_tool_run(&self, run: Uuid) -> Result<Option<RunRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            &format!("select {COLS} from core.tool_run where run_id = $1"),
            &[&run],
        )
        .await?
        .as_ref()
        .map(row))
    }

    /// Most recent runs of a principal.
    pub async fn list_tool_runs(
        &self,
        principal: &str,
        limit: i64,
    ) -> Result<Vec<RunRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(&format!("select {COLS} from core.tool_run where principal_id = $1 order by created_at desc limit $2"), &[&principal, &limit.clamp(1, 200)])
            .await?
            .iter()
            .map(row)
            .collect())
    }

    /// `(tool, short reason)` of runs that ended FAILED or UNKNOWN_EFFECT since `since`, newest first (at most 200).
    pub async fn failed_tool_runs_since(
        &self,
        since: OffsetDateTime,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select tool, coalesce(detail, '') from core.tool_run
             where state in ('FAILED', 'UNKNOWN_EFFECT') and updated_at >= $1 order by updated_at desc limit 200",
            &[&since],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
    }

    /// Runs that were mid-flight when the previous Core stopped.
    pub async fn interrupted_tool_runs(&self) -> Result<Vec<RunRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            &format!("select {COLS} from core.tool_run where state in ('RUNNING', 'VERIFYING', 'UNKNOWN_EFFECT')"),
            &[],
        )
        .await?
        .iter()
        .map(row)
        .collect())
    }

    /// The digest stored for a run (used to bind approvals).
    pub async fn tool_run_digest(&self, run: Uuid) -> Result<Option<[u8; 32]>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select params_digest from core.tool_run where run_id = $1",
            &[&run],
        )
        .await?
        .and_then(|r| r.get::<_, Vec<u8>>(0).try_into().ok()))
    }
}
