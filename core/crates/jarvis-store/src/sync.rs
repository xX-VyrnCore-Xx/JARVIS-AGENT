//! State exchanged between two Cores of the same owner (ADR-049): memory records (which carry the profile attributes),
//! the memories each side deleted, and the personalization switch.
//!
//! The merge is idempotent and order-independent, so a full exchange can be repeated at any time:
//! * a memory missing here is imported, unless its id is tombstoned here;
//! * a memory present on both sides keeps the version with the higher `(revision, updated_at)`;
//! * a deletion on either side deletes on both and leaves a tombstone, so the memory cannot come back;
//! * the personalization switch follows the side that changed it last.
//!
//! Secrets, keys, tokens, approvals and audit records are never part of it.

use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::memory::MemoryRow;
use crate::{Store, StoreError};

/// One memory with its history and its profile attribute name, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncMemory {
    /// The record (its `principal` is rewritten to the receiver's owner on apply).
    pub row: MemoryRow,
    /// Earlier revisions `(revision, content, reason)`.
    pub history: Vec<(i64, String, String)>,
    /// Profile attribute key (`language`, `tone`, ...).
    pub attr_key: Option<String>,
}

/// Everything one side offers the other.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncSnapshot {
    /// Memories of the owner.
    pub memories: Vec<SyncMemory>,
    /// Ids of memories the owner deleted.
    pub forgotten: Vec<Uuid>,
    /// Personalization switch `(enabled, changed_at_unix)`, when it was ever set.
    pub personalization: Option<(bool, i64)>,
}

/// What an apply changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncApplied {
    /// Memories that did not exist here.
    pub imported: u64,
    /// Memories replaced by a newer version.
    pub updated: u64,
    /// Memories deleted because the other side deleted them.
    pub forgotten: u64,
    /// The personalization switch changed.
    pub personalization_changed: bool,
}

impl Store {
    /// Builds what this Core offers its peer for `principal` (the local owner).
    ///
    /// # Errors
    /// A database or decryption failure.
    pub async fn sync_snapshot(&self, principal: &str) -> Result<SyncSnapshot, StoreError> {
        let exported = self.export_memories(principal).await?;
        let c = self.pool().get().await?;
        let mut memories = Vec::with_capacity(exported.len());
        for (row, history) in exported {
            let attr_key: Option<String> = c
                .query_opt(
                    "select attr_key from core.memory where memory_id = $1",
                    &[&row.memory_id],
                )
                .await?
                .and_then(|r| r.get(0));
            memories.push(SyncMemory {
                row,
                history,
                attr_key,
            });
        }
        let forgotten = c
            .query(
                "select subject_id from core.tombstone where kind = 'memory' order by deleted_at",
                &[],
            )
            .await?
            .iter()
            .filter_map(|r| Uuid::parse_str(&r.get::<_, String>(0)).ok())
            .collect();
        let personalization = c
            .query_opt(
                "select enabled, extract(epoch from updated_at)::bigint from core.personalization where principal_id = $1",
                &[&principal],
            )
            .await?
            .map(|r| (r.get::<_, bool>(0), r.get::<_, i64>(1)));
        Ok(SyncSnapshot {
            memories,
            forgotten,
            personalization,
        })
    }

    /// Merges the peer's `snapshot` into this Core's state for `principal` (the local owner).
    ///
    /// # Errors
    /// A database or encryption failure; nothing is half-applied per record.
    pub async fn sync_apply(
        &self,
        principal: &str,
        snapshot: &SyncSnapshot,
        now: OffsetDateTime,
    ) -> Result<SyncApplied, StoreError> {
        let mut out = SyncApplied::default();
        // Deletions first, so a memory deleted on one side is never re-imported from a stale copy.
        for id in &snapshot.forgotten {
            let deleted = self.forget_memory(principal, *id, now).await?;
            if deleted {
                out.forgotten += 1;
            } else {
                let c = self.pool().get().await?;
                c.execute(
                    "insert into core.tombstone (kind, subject_id, deleted_at) values ('memory', $1, $2) on conflict do nothing",
                    &[&id.to_string(), &now],
                )
                .await?;
            }
        }
        for m in &snapshot.memories {
            let mut row = m.row.clone();
            row.principal = principal.to_owned();
            let local = {
                let c = self.pool().get().await?;
                c.query_opt(
                    "select principal_id, revision, extract(epoch from updated_at)::bigint from core.memory where memory_id = $1",
                    &[&row.memory_id],
                )
                .await?
                .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1), r.get::<_, i64>(2)))
            };
            match local {
                None => {
                    if self.import_memory(&row, &m.history, now).await? {
                        out.imported += 1;
                        self.sync_set_attr(principal, row.memory_id, m.attr_key.as_deref())
                            .await?;
                    }
                }
                Some((owner, rev, updated))
                    if owner == principal && (row.revision, row.updated_at) > (rev, updated) =>
                {
                    self.sync_replace(&row, &m.history, m.attr_key.as_deref(), now)
                        .await?;
                    out.updated += 1;
                }
                Some(_) => {}
            }
        }
        if let Some((enabled, at)) = snapshot.personalization {
            let ts = OffsetDateTime::from_unix_timestamp(at).unwrap_or(now);
            let mut c = self.pool().get().await?;
            let tx = c.transaction().await?;
            let local = tx
                .query_opt(
                    "select enabled, extract(epoch from updated_at)::bigint from core.personalization where principal_id = $1",
                    &[&principal],
                )
                .await?
                .map(|r| (r.get::<_, bool>(0), r.get::<_, i64>(1)));
            if local.is_none_or(|(e, t)| e != enabled && at > t) {
                tx.execute(
                    "insert into core.personalization (principal_id, enabled, updated_at) values ($1,$2,$3)
                     on conflict (principal_id) do update set enabled = excluded.enabled, updated_at = excluded.updated_at",
                    &[&principal, &enabled, &ts],
                )
                .await?;
                append(
                    &tx,
                    &AuditEvent {
                        actor: principal,
                        action: "personalization.synced",
                        subject: principal,
                        outcome: if enabled { "enabled" } else { "disabled" },
                    },
                    now,
                )
                .await?;
                out.personalization_changed = true;
            }
            tx.commit().await?;
        }
        Ok(out)
    }

    async fn sync_set_attr(
        &self,
        principal: &str,
        id: Uuid,
        key: Option<&str>,
    ) -> Result<(), StoreError> {
        if let Some(k) = key {
            // A key the schema refuses is dropped, never fatal: the memory itself is already stored.
            let _ = self.set_memory_attribute(principal, id, k).await;
        }
        Ok(())
    }

    /// Replaces a local memory by a newer version from the peer, keeping the history of both.
    async fn sync_replace(
        &self,
        m: &MemoryRow,
        history: &[(i64, String, String)],
        attr_key: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let ts = |u: i64| OffsetDateTime::from_unix_timestamp(u).unwrap_or(now);
        let sealed = self.seal_memory(m.memory_id, m.revision, &m.content)?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "update core.memory set content = $3, classification = $4, confirmed = $5, confidence = $6, revision = $7, updated_at = $8
             where memory_id = $1 and principal_id = $2",
            &[&m.memory_id, &m.principal, &sealed, &m.classification, &m.confirmed, &m.confidence, &m.revision, &ts(m.updated_at)],
        )
        .await?;
        for (rev, content, reason) in history {
            let sealed = self.seal_memory(m.memory_id, *rev, content)?;
            tx.execute(
                "insert into core.memory_revision (memory_id, revision, content, reason, at) values ($1,$2,$3,$4,$5)
                 on conflict do nothing",
                &[&m.memory_id, rev, &sealed, reason, &ts(m.updated_at)],
            )
            .await?;
        }
        append(
            &tx,
            &AuditEvent {
                actor: &m.principal,
                action: "memory.synced",
                subject: &m.memory_id.to_string(),
                outcome: "updated",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        if let Some(k) = attr_key {
            let _ = self
                .set_memory_attribute(&m.principal, m.memory_id, k)
                .await;
        }
        Ok(())
    }
}
