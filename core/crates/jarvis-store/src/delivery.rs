//! At-least-once outbox delivery, consumer inbox deduplication, the exclusive Core lease and
//! startup recovery (REQ-COM-003, REQ-RUN-003).
//!
//! Delivery is at-least-once by design: an item whose claim lease expires before it is acknowledged
//! is delivered again. Consumers must deduplicate with [`Store::consume_once`]; there is no
//! exactly-once claim for remote effects.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{Store, StoreError};

/// An event claimed for delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItem {
    /// Unique event id (the deduplication key for consumers).
    pub event_id: Uuid,
    /// Aggregate the event belongs to.
    pub aggregate_id: Uuid,
    /// Per-aggregate sequence.
    pub sequence: i64,
    /// Event type.
    pub event_type: String,
    /// Opaque payload.
    pub payload: Vec<u8>,
    /// Delivery attempts including this one.
    pub attempts: i32,
}

/// What startup recovery found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Outbox items still undelivered (will be delivered, never lost).
    pub undelivered: i64,
    /// Of those, items whose previous claim had expired (crashed or stalled consumer).
    pub expired_claims: i64,
}

const fn lease_held() -> DomainError {
    DomainError {
        class: ErrorClass::Conflict,
        code: "runtime.lease_held",
        message: "another Core instance holds the exclusive lease",
        retryable: true,
    }
}

impl Store {
    /// Acquires (or re-acquires, if `holder` already owns it or it expired) the exclusive Core
    /// lease. Returns the fencing epoch, which increases whenever the holder changes.
    pub async fn acquire_core_lease(
        &self,
        holder: Uuid,
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<i64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = tx
            .query_one(
                "select holder, expires_at, epoch, sealed from core.core_lease where singleton for update",
                &[],
            )
            .await?;
        let (cur, exp, epoch): (Option<Uuid>, Option<OffsetDateTime>, i64) =
            (r.get(0), r.get(1), r.get(2));
        if r.get::<_, bool>(3) {
            return Err(StoreError::Rejected(DomainError {
                class: ErrorClass::PermissionDenied,
                code: "core.sealed",
                message: "this installation was migrated away and is sealed",
                retryable: false,
            }));
        }
        let free = cur.is_none() || exp.is_none_or(|e| e <= now);
        if cur != Some(holder) && !free {
            return Err(StoreError::Rejected(lease_held()));
        }
        let new_epoch = if cur == Some(holder) {
            epoch
        } else {
            epoch + 1
        };
        tx.execute(
            "update core.core_lease set holder = $1, expires_at = $2, epoch = $3 where singleton",
            &[&holder, &(now + ttl), &new_epoch],
        )
        .await?;
        tx.commit().await?;
        Ok(new_epoch)
    }

    /// Frees the lease of a database that was just restored from a backup. The backup may have been taken while a
    /// Core was running, but no process on this machine holds that lease; leaving it would make the first Core
    /// wait for it to expire. The epoch still increases, so any stale holder is fenced.
    pub async fn release_restored_lease(&self) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "update core.core_lease set holder = null, expires_at = null, epoch = epoch + 1 where singleton",
            &[],
        )
        .await?;
        Ok(())
    }

    /// Extends the lease. Fails if it was lost (expired and taken over): the caller must stop work.
    pub async fn renew_core_lease(
        &self,
        holder: Uuid,
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "update core.core_lease set expires_at = $2
                 where singleton and holder = $1 and expires_at > $3",
                &[&holder, &(now + ttl), &now],
            )
            .await?;
        if n == 1 {
            Ok(())
        } else {
            Err(StoreError::Rejected(lease_held()))
        }
    }

    /// Releases the lease if `holder` still owns it (graceful shutdown).
    pub async fn release_core_lease(&self, holder: Uuid) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "update core.core_lease set holder = null, expires_at = null where singleton and holder = $1",
            &[&holder],
        )
        .await?;
        Ok(())
    }

    /// Startup recovery: reports what the outbox still owes. Nothing is dropped; expired claims are
    /// simply claimable again. (Task leases and external-effect reconciliation do not exist yet.)
    pub async fn recover(&self, now: OffsetDateTime) -> Result<RecoveryReport, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select count(*), count(*) filter (where lease_until is not null and lease_until <= $1)
                 from core.outbox where delivered_at is null",
                &[&now],
            )
            .await?;
        Ok(RecoveryReport {
            undelivered: r.get(0),
            expired_claims: r.get(1),
        })
    }

    /// Claims up to `limit` undelivered items for `claim_ttl`, oldest first. Concurrent claimers
    /// never receive the same live claim.
    pub async fn claim_outbox(
        &self,
        limit: u32,
        claim_ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<Vec<OutboxItem>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "with picked as (
                    select o.event_id from core.outbox o
                    where o.delivered_at is null and (o.lease_until is null or o.lease_until <= $2)
                    order by o.created_at, o.event_id
                    limit $1
                    for update skip locked
                 ), claimed as (
                    update core.outbox o set lease_until = $3, attempts = attempts + 1
                    from picked where o.event_id = picked.event_id
                    returning o.event_id, o.attempts
                 )
                 select e.event_id, e.aggregate_id, e.sequence, e.event_type, e.payload, c.attempts
                 from claimed c join core.event e on e.event_id = c.event_id
                 order by e.occurred_at, e.aggregate_id, e.sequence",
                &[&i64::from(limit), &now, &(now + claim_ttl)],
            )
            .await?;
        rows.iter()
            .map(|r| {
                let (event_id, aggregate_id, sequence): (Uuid, Uuid, i64) =
                    (r.get(0), r.get(1), r.get(2));
                Ok(OutboxItem {
                    event_id,
                    aggregate_id,
                    sequence,
                    event_type: r.get(3),
                    payload: self.open_payload(&event_id, &aggregate_id, sequence, r.get(4))?,
                    attempts: r.get(5),
                })
            })
            .collect()
    }

    /// Marks an item delivered. Idempotent.
    pub async fn ack_outbox(&self, event_id: Uuid, now: OffsetDateTime) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "update core.outbox set delivered_at = coalesce(delivered_at, $2), lease_until = null
             where event_id = $1",
            &[&event_id, &now],
        )
        .await?;
        Ok(())
    }

    /// Durable consumer inbox: returns `true` exactly once per `(consumer, event_id)`. A consumer
    /// applies its local mutation only when this returns `true`.
    pub async fn consume_once(
        &self,
        consumer: &str,
        event_id: Uuid,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "insert into core.inbox (consumer, event_id, received_at) values ($1, $2, $3)
                 on conflict do nothing",
                &[&consumer, &event_id, &now],
            )
            .await?;
        Ok(n == 1)
    }
}

impl Store {
    /// Migration step 1 (REQ-DEP-004): the owner seals the source. The lease is released, a running
    /// Core cannot renew it and no Core can acquire it, so there is exactly one writer left to be.
    pub async fn seal_for_migration(
        &self,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let owner = tx
            .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&by])
            .await?
            .is_some();
        if !owner {
            return Err(StoreError::Rejected(DomainError {
                class: ErrorClass::PermissionDenied,
                code: "owner.only",
                message: "only the owner can migrate the installation",
                retryable: false,
            }));
        }
        tx.execute("update core.core_lease set sealed = true, holder = null, expires_at = null where singleton", &[]).await?;
        crate::audit::append(
            &tx,
            &crate::audit::AuditEvent {
                actor: by,
                action: "core.sealed",
                subject: "-",
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Migration step 3: on the restored copy the owner activates the one authoritative Core. The
    /// copy arrives sealed (it was taken from a sealed source), so it cannot run until this call.
    pub async fn activate_migrated(&self, by: &str, now: OffsetDateTime) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let owner = tx
            .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&by])
            .await?
            .is_some();
        if !owner {
            return Err(StoreError::Rejected(DomainError {
                class: ErrorClass::PermissionDenied,
                code: "owner.only",
                message: "only the owner can activate a migrated installation",
                retryable: false,
            }));
        }
        tx.execute("update core.core_lease set sealed = false, holder = null, expires_at = null where singleton", &[]).await?;
        crate::audit::append(
            &tx,
            &crate::audit::AuditEvent {
                actor: by,
                action: "core.migrated_in",
                subject: "-",
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
