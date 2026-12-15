//! Run / task / attempt / effect kernel (REQ-CORE-004, REQ-RUN-004, REQ-IAM-002).
//!
//! Guarantees implemented here:
//! * claims need an ACTIVE run whose principal is not revoked, an expiring lease and a fencing token;
//! * every mutation by a worker re-checks token, lease expiry and run state (stale workers are refused);
//! * an external effect is journaled as INTENT before it is attempted; an effect whose outcome is not
//!   known (crash, lease expiry, cancellation) becomes UNKNOWN and is never re-dispatched until it is
//!   resolved by observation;
//! * cancelling a run stops all new dispatch and records uncertain effects.
//!
//! A local transaction cannot make a remote effect exactly-once; this only prevents blind repeats.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::{Duration, OffsetDateTime};
use tokio_postgres::Transaction;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// A claimed unit of work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// Task id.
    pub task_id: Uuid,
    /// Attempt id (use with the token for every later call).
    pub attempt_id: Uuid,
    /// Fencing token; strictly increases across all claims.
    pub fencing_token: i64,
    /// Task kind.
    pub kind: String,
    /// Opaque parameters supplied when the task was added.
    pub params: String,
    /// Trace id of the run (propagate it in every worker log line and span).
    pub trace_id: String,
    /// Lease expiry.
    pub lease_until: OffsetDateTime,
}

/// Whether the worker may perform an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectGate {
    /// Intent recorded; perform the effect, then confirm it.
    Proceed,
    /// The effect was already confirmed earlier (idempotent resume): skip it.
    AlreadyConfirmed,
}

/// How an attempt ended, as reported by the worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptOutcome {
    /// Work done, all effects confirmed.
    Succeeded,
    /// Failed for a reason that retrying cannot fix.
    PermanentFailure,
    /// Failed in a way that may succeed later.
    TransientFailure,
}

/// Result of resolving an UNKNOWN effect by observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    /// The remote system shows the effect happened.
    Confirmed,
    /// The remote system shows the effect did not happen.
    Absent,
}

/// What a cancellation did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelReport {
    /// Tasks moved to CANCELLED.
    pub cancelled: u64,
    /// Tasks moved to UNKNOWN_EFFECT because an effect was in flight.
    pub unknown_effect_tasks: u64,
}

/// What a reconciliation pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Attempts whose lease had expired (or were force-revoked).
    pub expired_attempts: u64,
    /// Effects moved from INTENT to UNKNOWN.
    pub unknown_effects: u64,
    /// Tasks returned to RETRY_WAIT.
    pub requeued: u64,
    /// Tasks marked FAILED (attempts exhausted).
    pub failed: u64,
    /// Tasks marked UNKNOWN_EFFECT.
    pub unknown_effect_tasks: u64,
}

/// Snapshot of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskInfo {
    /// Task state.
    pub state: String,
    /// Attempts used.
    pub attempts: i32,
    /// Revision (increments on every transition).
    pub revision: i64,
}

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

fn stale() -> StoreError {
    reject(
        ErrorClass::Conflict,
        "lease.stale",
        "the lease is expired, revoked or superseded",
    )
}

/// Short stable digest used instead of caller-chosen identifiers in telemetry (never raw keys).
fn short(s: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(s.as_bytes())
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Appends a trace event for the run that owns `task_id`.
async fn emit_task(
    tx: &Transaction<'_>,
    task_id: Uuid,
    component: &str,
    name: &str,
    subject: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute(
        "insert into execution.trace_event (trace_id, at, component, name, subject)
         select r.trace_id, $2, $3, $4, $5 from execution.task t join execution.run r using (run_id)
         where t.task_id = $1",
        &[&task_id, &now, &component, &name, &subject],
    )
    .await?;
    Ok(())
}

/// Appends a trace event attributed to the worker that holds `attempt_id`.
async fn emit_attempt(
    tx: &Transaction<'_>,
    attempt_id: Uuid,
    name: &str,
    subject: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute(
        "insert into execution.trace_event (trace_id, at, component, name, subject)
         select r.trace_id, $2, 'worker:' || a.worker_id, $3, $4
         from execution.attempt a join execution.task t using (task_id) join execution.run r using (run_id)
         where a.attempt_id = $1",
        &[&attempt_id, &now, &name, &subject],
    )
    .await?;
    Ok(())
}

struct Held {
    task_id: Uuid,
}

/// Locks an attempt and verifies fencing token, lease and run state.
async fn hold(
    tx: &Transaction<'_>,
    attempt_id: Uuid,
    token: i64,
    now: OffsetDateTime,
) -> Result<Held, StoreError> {
    let r = tx
        .query_opt(
            "select a.state, a.fencing_token, a.lease_until, a.task_id, r.state
             from execution.attempt a
             join execution.task t on t.task_id = a.task_id
             join execution.run r on r.run_id = t.run_id
             where a.attempt_id = $1 for update of a, t",
            &[&attempt_id],
        )
        .await?;
    let Some(r) = r else { return Err(stale()) };
    let (astate, tok, until, task_id, rstate): (String, i64, OffsetDateTime, Uuid, String) =
        (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
    if astate != "ACTIVE" || tok != token || until <= now {
        return Err(stale());
    }
    if rstate != "ACTIVE" {
        return Err(reject(
            ErrorClass::Conflict,
            "run.cancelled",
            "the run is no longer active",
        ));
    }
    Ok(Held { task_id })
}

async fn set_task(
    tx: &Transaction<'_>,
    task_id: Uuid,
    state: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute(
        "update execution.task set state = $2, revision = revision + 1, updated_at = $3 where task_id = $1",
        &[&task_id, &state, &now],
    )
    .await?;
    Ok(())
}

impl Store {
    /// Creates an ACTIVE run owned by `principal_id` (which must be registered).
    pub async fn create_run(
        &self,
        principal_id: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let trace: String = tx
            .query_one(
                "insert into execution.run (run_id, principal_id, state, created_at, updated_at)
                 values ($1, $2, 'ACTIVE', $3, $3) returning trace_id",
                &[&id, &principal_id, &now],
            )
            .await?
            .get(0);
        tx.execute(
            "insert into execution.trace_event (trace_id, at, component, name, subject)
             values ($1, $2, 'core', 'run.created', $3)",
            &[&trace, &now, &id.to_string()],
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Adds a READY task to an ACTIVE run.
    pub async fn add_task(
        &self,
        run_id: Uuid,
        kind: &str,
        max_attempts: i32,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        self.add_task_with_params(run_id, kind, "", max_attempts, now)
            .await
    }

    /// Adds a READY task carrying opaque parameters (at most 4096 bytes).
    pub async fn add_task_with_params(
        &self,
        run_id: Uuid,
        kind: &str,
        params: &str,
        max_attempts: i32,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        self.add_task_with_deadline(run_id, kind, params, max_attempts, None, now)
            .await
    }

    /// Adds a READY task that must not start, and is not retried, after `deadline`.
    pub async fn add_task_with_deadline(
        &self,
        run_id: Uuid,
        kind: &str,
        params: &str,
        max_attempts: i32,
        deadline: Option<OffsetDateTime>,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "insert into execution.task (task_id, run_id, kind, params, state, max_attempts, created_at, updated_at, deadline_at)
                 select $1, run_id, $3, $6, 'READY', $4, $5, $5, $7 from execution.run
                 where run_id = $2 and state = 'ACTIVE'",
                &[&id, &run_id, &kind, &max_attempts, &now, &params, &deadline],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "run.not_active",
                "the run is not active",
            ));
        }
        Ok(id)
    }

    /// Claims the oldest dispatchable task. A revoked principal's runs and non-ACTIVE runs are never
    /// dispatched (REQ-IAM-002, REQ-CORE-004).
    pub async fn claim_task(
        &self,
        worker_id: &str,
        lease_ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<Option<Claim>, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        // A task whose deadline passed before it could start is failed, never dispatched late.
        tx.execute(
            "update execution.task set state = 'FAILED', revision = revision + 1, updated_at = $1
             where state in ('READY', 'RETRY_WAIT') and deadline_at is not null and deadline_at <= $1",
            &[&now],
        )
        .await?;
        let row = tx
            .query_opt(
                "select t.task_id, t.kind, t.attempts, t.params, r.trace_id from execution.task t
                 join execution.run r on r.run_id = t.run_id
                 join security.principal p on p.principal_id = r.principal_id
                 where t.state in ('READY', 'RETRY_WAIT') and r.state = 'ACTIVE' and p.revoked_at is null
                   and (t.retry_at is null or t.retry_at <= $1)
                 order by t.created_at, t.task_id
                 limit 1 for update of t skip locked",
                &[&now],
            )
            .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let (task_id, kind, attempts, params, trace_id): (Uuid, String, i32, String, String) =
            (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4));
        let attempt_id = Uuid::new_v4();
        let token: i64 = tx
            .query_one("select nextval('execution.fence_seq')", &[])
            .await?
            .get(0);
        let until = now + lease_ttl;
        tx.execute(
            "insert into execution.attempt (attempt_id, task_id, number, worker_id, fencing_token, lease_until, state, created_at)
             values ($1, $2, $3, $4, $5, $6, 'ACTIVE', $7)",
            &[&attempt_id, &task_id, &(attempts + 1), &worker_id, &token, &until, &now],
        )
        .await?;
        tx.execute(
            "update execution.task set state = 'LEASED', attempts = attempts + 1, revision = revision + 1,
                    updated_at = $2 where task_id = $1",
            &[&task_id, &now],
        )
        .await?;
        emit_task(
            &tx,
            task_id,
            &format!("worker:{worker_id}"),
            "task.claimed",
            &attempt_id.to_string(),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(Some(Claim {
            task_id,
            attempt_id,
            fencing_token: token,
            kind,
            params,
            trace_id,
            lease_until: until,
        }))
    }

    /// Extends a lease. Fails once the lease expired, was superseded, or the run was cancelled, which
    /// is how a worker learns it must stop.
    pub async fn heartbeat(
        &self,
        attempt_id: Uuid,
        token: i64,
        lease_ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<OffsetDateTime, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        hold(&tx, attempt_id, token, now).await?;
        let until = now + lease_ttl;
        tx.execute(
            "update execution.attempt set lease_until = $2 where attempt_id = $1",
            &[&attempt_id, &until],
        )
        .await?;
        tx.commit().await?;
        Ok(until)
    }

    /// Journals the intent to perform an external effect. Must be called BEFORE the effect. A key
    /// whose earlier outcome is unknown or still in flight is refused until resolved by observation.
    pub async fn begin_effect(
        &self,
        attempt_id: Uuid,
        token: i64,
        idempotency_key: &str,
        now: OffsetDateTime,
    ) -> Result<EffectGate, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let held = hold(&tx, attempt_id, token, now).await?;
        let prior = tx
            .query_opt(
                "select state from execution.effect where task_id = $1 and idempotency_key = $2 for update",
                &[&held.task_id, &idempotency_key],
            )
            .await?;
        let gate = match prior.map(|r| r.get::<_, String>(0)).as_deref() {
            None => {
                tx.execute(
                    "insert into execution.effect (effect_id, attempt_id, task_id, idempotency_key, state, recorded_at)
                     values ($1, $2, $3, $4, 'INTENT', $5)",
                    &[&Uuid::new_v4(), &attempt_id, &held.task_id, &idempotency_key, &now],
                )
                .await?;
                EffectGate::Proceed
            }
            Some("CONFIRMED") => EffectGate::AlreadyConfirmed,
            Some("ABSENT") => {
                tx.execute(
                    "update execution.effect set state = 'INTENT', attempt_id = $3, recorded_at = $4, resolved_at = null
                     where task_id = $1 and idempotency_key = $2",
                    &[&held.task_id, &idempotency_key, &attempt_id, &now],
                )
                .await?;
                EffectGate::Proceed
            }
            Some(_) => {
                return Err(reject(
                    ErrorClass::Conflict,
                    "effect.unreconciled",
                    "an earlier attempt of this effect has an unknown outcome; reconcile it first",
                ));
            }
        };
        if gate == EffectGate::Proceed {
            set_task(&tx, held.task_id, "RUNNING", now).await?;
            emit_attempt(
                &tx,
                attempt_id,
                "effect.intent",
                &short(idempotency_key),
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(gate)
    }

    /// Marks an in-flight effect as having happened.
    pub async fn confirm_effect(
        &self,
        attempt_id: Uuid,
        token: i64,
        idempotency_key: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let held = hold(&tx, attempt_id, token, now).await?;
        let n = tx
            .execute(
                "update execution.effect set state = 'CONFIRMED', resolved_at = $4
                 where task_id = $1 and idempotency_key = $2 and attempt_id = $3 and state = 'INTENT'",
                &[&held.task_id, &idempotency_key, &attempt_id, &now],
            )
            .await?;
        if n != 1 {
            return Err(reject(
                ErrorClass::Conflict,
                "effect.not_in_flight",
                "no such in-flight effect",
            ));
        }
        emit_attempt(
            &tx,
            attempt_id,
            "effect.confirmed",
            &short(idempotency_key),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Finishes an attempt. A stale worker (expired, superseded or cancelled) is refused and cannot
    /// commit a result. Success requires every journaled effect to be confirmed.
    pub async fn complete_attempt(
        &self,
        attempt_id: Uuid,
        token: i64,
        outcome: AttemptOutcome,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let held = hold(&tx, attempt_id, token, now).await?;
        // Success needs the output the task was expected to produce (REQ-EXE-006).
        let mut outcome = outcome;
        if outcome == AttemptOutcome::Succeeded {
            let r = tx
                .query_one(
                    "select expected_output_hash, output_hash from execution.task where task_id = $1",
                    &[&held.task_id],
                )
                .await?;
            let (want, got): (Option<String>, Option<String>) = (r.get(0), r.get(1));
            if want.is_some() && want != got {
                emit_attempt(&tx, attempt_id, "attempt.output_hash_mismatch", "", now).await?;
                outcome = AttemptOutcome::PermanentFailure;
            }
        }
        let in_flight: i64 = tx
            .query_one(
                "select count(*) from execution.effect where attempt_id = $1 and state = 'INTENT'",
                &[&attempt_id],
            )
            .await?
            .get(0);
        let (att, task) = match outcome {
            AttemptOutcome::Succeeded => {
                if in_flight > 0 {
                    return Err(reject(
                        ErrorClass::Conflict,
                        "attempt.unconfirmed_effects",
                        "an effect is still in flight; confirm it before reporting success",
                    ));
                }
                ("SUCCEEDED", "SUCCEEDED".to_owned())
            }
            AttemptOutcome::PermanentFailure | AttemptOutcome::TransientFailure => {
                if in_flight > 0 {
                    tx.execute(
                        "update execution.effect set state = 'UNKNOWN' where attempt_id = $1 and state = 'INTENT'",
                        &[&attempt_id],
                    )
                    .await?;
                    ("FAILED", "UNKNOWN_EFFECT".to_owned())
                } else if outcome == AttemptOutcome::PermanentFailure {
                    ("FAILED", "FAILED".to_owned())
                } else {
                    let r = tx
                        .query_one(
                            "select attempts, max_attempts, deadline_at from execution.task where task_id = $1",
                            &[&held.task_id],
                        )
                        .await?;
                    let (a, m, deadline): (i32, i32, Option<OffsetDateTime>) =
                        (r.get(0), r.get(1), r.get(2));
                    let left = deadline.map(|d| {
                        std::time::Duration::try_from(d - now).unwrap_or(std::time::Duration::ZERO)
                    });
                    let salt = u64::from_le_bytes(
                        held.task_id.as_bytes()[..8].try_into().unwrap_or([0; 8]),
                    );
                    match jarvis_domain::retry::decide(
                        u32::try_from(a).unwrap_or(u32::MAX),
                        u32::try_from(m).unwrap_or(0),
                        left,
                        salt,
                    ) {
                        jarvis_domain::retry::Next::RetryAfter(delay) => {
                            let at = now + delay;
                            tx.execute(
                                "update execution.task set retry_at = $2 where task_id = $1",
                                &[&held.task_id, &at],
                            )
                            .await?;
                            ("FAILED", "RETRY_WAIT".to_owned())
                        }
                        _ => ("FAILED", "FAILED".to_owned()),
                    }
                }
            }
        };
        tx.execute(
            "update execution.attempt set state = $2 where attempt_id = $1",
            &[&attempt_id, &att],
        )
        .await?;
        set_task(&tx, held.task_id, &task, now).await?;
        emit_attempt(
            &tx,
            attempt_id,
            &format!("attempt.{}", task.to_lowercase()),
            "",
            now,
        )
        .await?;
        if task == "SUCCEEDED" {
            tx.execute(
                "update execution.run r set state = 'SUCCEEDED', revision = revision + 1, updated_at = $2
                 where r.run_id = (select run_id from execution.task where task_id = $1)
                   and not exists (select 1 from execution.task t where t.run_id = r.run_id and t.state <> 'SUCCEEDED')",
                &[&held.task_id, &now],
            )
            .await?;
        }
        if task == "UNKNOWN_EFFECT" {
            append(
                &tx,
                &AuditEvent {
                    actor: "core",
                    action: "task.unknown_effect",
                    subject: &held.task_id.to_string(),
                    outcome: "attempt_failed",
                },
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(task)
    }

    /// Cancels a run: no further dispatch, leases revoked (workers see `run.cancelled`), and any
    /// effect in flight becomes UNKNOWN pending reconciliation.
    pub async fn cancel_run(
        &self,
        run_id: Uuid,
        now: OffsetDateTime,
    ) -> Result<CancelReport, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let n = tx
            .execute(
                "update execution.run set state = 'CANCELLED', revision = revision + 1, updated_at = $2
                 where run_id = $1 and state = 'ACTIVE'",
                &[&run_id, &now],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "run.not_active",
                "the run is not active",
            ));
        }
        tx.execute(
            "update execution.attempt set state = 'CANCELLED'
             where state = 'ACTIVE' and task_id in (select task_id from execution.task where run_id = $1)",
            &[&run_id],
        )
        .await?;
        tx.execute(
            "update execution.effect set state = 'UNKNOWN'
             where state = 'INTENT' and task_id in (select task_id from execution.task where run_id = $1)",
            &[&run_id],
        )
        .await?;
        let unknown = tx
            .execute(
                "update execution.task t set state = 'UNKNOWN_EFFECT', revision = revision + 1, updated_at = $2
                 where t.run_id = $1 and t.state not in ('SUCCEEDED', 'FAILED', 'CANCELLED', 'UNKNOWN_EFFECT')
                   and exists (select 1 from execution.effect e where e.task_id = t.task_id and e.state = 'UNKNOWN')",
                &[&run_id, &now],
            )
            .await?;
        let cancelled = tx
            .execute(
                "update execution.task set state = 'CANCELLED', revision = revision + 1, updated_at = $2
                 where run_id = $1 and state not in ('SUCCEEDED', 'FAILED', 'CANCELLED', 'UNKNOWN_EFFECT')",
                &[&run_id, &now],
            )
            .await?;
        tx.execute(
            "insert into execution.trace_event (trace_id, at, component, name, subject)
             select trace_id, $2, 'core', 'run.cancelled', run_id::text from execution.run where run_id = $1",
            &[&run_id, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "run.cancelled",
                subject: &run_id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(CancelReport {
            cancelled,
            unknown_effect_tasks: unknown,
        })
    }

    /// Reconciles attempts whose lease expired (or all active ones with `revoke_all`, used at
    /// graceful shutdown and by recovery): in-flight effects become UNKNOWN, tasks go to
    /// UNKNOWN_EFFECT, RETRY_WAIT or FAILED. Nothing is ever re-dispatched with an unknown effect.
    pub async fn reconcile_leases(
        &self,
        now: OffsetDateTime,
        revoke_all: bool,
    ) -> Result<ReconcileReport, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let rows = tx
            .query(
                "select a.attempt_id, a.task_id from execution.attempt a
                 where a.state = 'ACTIVE' and (a.lease_until <= $1 or $2) order by a.attempt_id for update",
                &[&now, &revoke_all],
            )
            .await?;
        let mut rep = ReconcileReport::default();
        for r in &rows {
            let (attempt_id, task_id): (Uuid, Uuid) = (r.get(0), r.get(1));
            tx.execute(
                "update execution.attempt set state = 'EXPIRED' where attempt_id = $1",
                &[&attempt_id],
            )
            .await?;
            rep.expired_attempts += 1;
            emit_task(
                &tx,
                task_id,
                "core",
                "lease.expired",
                &attempt_id.to_string(),
                now,
            )
            .await?;
            rep.unknown_effects += tx
                .execute(
                    "update execution.effect set state = 'UNKNOWN' where attempt_id = $1 and state = 'INTENT'",
                    &[&attempt_id],
                )
                .await?;
            let t = tx
                .query_one(
                    "select state, attempts, max_attempts,
                            exists (select 1 from execution.effect e where e.task_id = $1 and e.state = 'UNKNOWN')
                     from execution.task where task_id = $1 for update",
                    &[&task_id],
                )
                .await?;
            let (state, attempts, max, has_unknown): (String, i32, i32, bool) =
                (t.get(0), t.get(1), t.get(2), t.get(3));
            if state != "LEASED" && state != "RUNNING" {
                continue;
            }
            let next = if has_unknown {
                rep.unknown_effect_tasks += 1;
                "UNKNOWN_EFFECT"
            } else if attempts < max {
                rep.requeued += 1;
                "RETRY_WAIT"
            } else {
                rep.failed += 1;
                "FAILED"
            };
            set_task(&tx, task_id, next, now).await?;
        }
        if rep.expired_attempts > 0 {
            let summary = format!(
                "expired={} unknown_effects={} requeued={}",
                rep.expired_attempts, rep.unknown_effects, rep.requeued
            );
            append(
                &tx,
                &AuditEvent {
                    actor: "core",
                    action: "leases.reconciled",
                    subject: "-",
                    outcome: &summary,
                },
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(rep)
    }

    /// Resolves an UNKNOWN effect by observation. When a task has no unknown effects left it
    /// returns to dispatch (READY) unless its run was cancelled or attempts are exhausted. A later
    /// `begin_effect` for a CONFIRMED key reports `AlreadyConfirmed`, for an ABSENT one `Proceed`.
    pub async fn resolve_effect(
        &self,
        task_id: Uuid,
        idempotency_key: &str,
        observed: Observation,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let new = if observed == Observation::Confirmed {
            "CONFIRMED"
        } else {
            "ABSENT"
        };
        let n = tx
            .execute(
                "update execution.effect set state = $3, resolved_at = $4
                 where task_id = $1 and idempotency_key = $2 and state = 'UNKNOWN'",
                &[&task_id, &idempotency_key, &new, &now],
            )
            .await?;
        if n != 1 {
            return Err(reject(
                ErrorClass::Conflict,
                "effect.not_unknown",
                "no unknown effect with that key",
            ));
        }
        let t = tx
            .query_one(
                "select t.state, t.attempts, t.max_attempts, r.state,
                        exists (select 1 from execution.effect e where e.task_id = t.task_id and e.state = 'UNKNOWN')
                 from execution.task t join execution.run r using (run_id) where t.task_id = $1 for update of t",
                &[&task_id],
            )
            .await?;
        let (state, attempts, max, rstate, more): (String, i32, i32, String, bool) =
            (t.get(0), t.get(1), t.get(2), t.get(3), t.get(4));
        if state == "UNKNOWN_EFFECT" && !more {
            let next = if rstate != "ACTIVE" {
                "CANCELLED"
            } else if attempts < max {
                "READY"
            } else {
                "FAILED"
            };
            set_task(&tx, task_id, next, now).await?;
        }
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "effect.resolved",
                subject: &task_id.to_string(),
                outcome: new,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Task snapshot.
    pub async fn task_info(&self, task_id: Uuid) -> Result<Option<TaskInfo>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state, attempts, revision from execution.task where task_id = $1",
            &[&task_id],
        )
        .await?
        .map(|r| TaskInfo {
            state: r.get(0),
            attempts: r.get(1),
            revision: r.get(2),
        }))
    }

    /// Declares the hash the task's output must have for success to be accepted.
    pub async fn expect_output_hash(&self, task_id: Uuid, hash: &str) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "update execution.task set expected_output_hash = $2 where task_id = $1 and state in ('READY','RETRY_WAIT')",
                &[&task_id, &hash],
            )
            .await
            .map_err(|_| reject(ErrorClass::InvalidArgument, "task.bad_hash", "the expected output hash must be a sha-256"))?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "task.not_ready",
                "the expectation can only be set before the task runs",
            ));
        }
        Ok(())
    }

    /// Records a checkpoint reference and the hash of the output produced so far, under the attempt's lease.
    /// A retry or a restart resumes from the last committed checkpoint.
    pub async fn record_checkpoint(
        &self,
        attempt_id: Uuid,
        token: i64,
        reference: &str,
        output_hash: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let held = hold(&tx, attempt_id, token, now).await?;
        tx.execute(
            "update execution.task set checkpoint_ref = $2, output_hash = $3, revision = revision + 1, updated_at = $4 where task_id = $1",
            &[&held.task_id, &reference, &output_hash, &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "task.bad_checkpoint", "a checkpoint needs a reference and a sha-256 output hash"))?;
        emit_attempt(&tx, attempt_id, "attempt.checkpoint", reference, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The last committed checkpoint of a task, `(reference, output hash)`.
    pub async fn task_checkpoint(
        &self,
        task_id: Uuid,
    ) -> Result<Option<(String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select checkpoint_ref, output_hash from execution.task where task_id = $1 and checkpoint_ref is not null",
            &[&task_id],
        )
        .await?
        .map(|r| (r.get(0), r.get(1))))
    }

    /// Run state.
    pub async fn run_state(&self, run_id: Uuid) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state from execution.run where run_id = $1",
            &[&run_id],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// Effects whose outcome is unknown and awaiting reconciliation: `(task_id, idempotency_key)`.
    pub async fn unknown_effects(&self) -> Result<Vec<(Uuid, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select task_id, idempotency_key from execution.effect where state = 'UNKNOWN' order by recorded_at, effect_id",
            &[],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
    }
}
