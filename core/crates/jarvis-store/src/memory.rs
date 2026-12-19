//! Durable memory records (REQ-MEM-001..004, REQ-LIFE-001, REQ-LIFE-004, REQ-RET-002).
//!
//! Content is sealed per row and revision. Policy, scope, classification, validity and expiry are
//! applied in the SQL that selects candidates, before any decryption or ranking.

use jarvis_domain::memory::normalize;
use time::OffsetDateTime;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// What is stored for a new memory (already validated by `jarvis_domain::memory::validate`).
#[derive(Debug, Clone)]
pub struct NewMemory<'a> {
    /// Owner principal.
    pub principal: &'a str,
    /// Memory type name.
    pub mtype: &'a str,
    /// Scope.
    pub scope: &'a str,
    /// Classification name.
    pub classification: &'a str,
    /// Text.
    pub content: &'a str,
    /// Source kind.
    pub source_kind: &'a str,
    /// Source reference.
    pub source_ref: &'a str,
    /// Owner confirmed.
    pub confirmed: bool,
    /// Confidence.
    pub confidence: Option<f32>,
    /// Retention in days.
    pub retention_days: Option<u32>,
    /// Validity end.
    pub valid_until: Option<OffsetDateTime>,
}

/// Outcome of storing a memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remembered {
    /// Record id (the existing one for a duplicate).
    pub memory_id: Uuid,
    /// The same content already existed in this scope and type.
    pub duplicate: bool,
}

/// Predicates applied before ranking (REQ-RET-002).
#[derive(Debug, Clone)]
pub struct MemoryFilter<'a> {
    /// Owner principal; records of other principals never match.
    pub principal: &'a str,
    /// Allowed scopes; empty means none.
    pub scopes: &'a [String],
    /// Highest classification rank allowed (0 public, 1 internal, 2 sensitive).
    pub max_class: u8,
    /// Restrict to a type.
    pub mtype: Option<&'a str>,
    /// Query time (validity and expiry are checked against it).
    pub now: OffsetDateTime,
    /// Upper bound on candidates.
    pub limit: i64,
}

/// A stored memory with its content opened.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryRow {
    /// Id.
    pub memory_id: Uuid,
    /// Owner.
    pub principal: String,
    /// Type name.
    pub mtype: String,
    /// Scope.
    pub scope: String,
    /// Classification name.
    pub classification: String,
    /// Text.
    pub content: String,
    /// Source kind.
    pub source_kind: String,
    /// Source reference.
    pub source_ref: String,
    /// Owner confirmed.
    pub confirmed: bool,
    /// Confidence.
    pub confidence: Option<f32>,
    /// Validity end, Unix seconds.
    pub valid_until: Option<i64>,
    /// Retention days.
    pub retention_days: Option<i32>,
    /// Revision number (1 on creation, +1 per correction).
    pub revision: i64,
    /// Creation, Unix seconds.
    pub created_at: i64,
    /// Last change, Unix seconds.
    pub updated_at: i64,
}

const COLS: &str = "memory_id, principal_id, mtype, scope, classification, content, source_kind, source_ref, confirmed, confidence, \
extract(epoch from valid_until)::bigint, retention_days, revision, extract(epoch from created_at)::bigint, extract(epoch from updated_at)::bigint";

fn ctx(id: Uuid, revision: i64) -> Vec<u8> {
    let mut c = id.as_bytes().to_vec();
    c.extend_from_slice(&revision.to_be_bytes());
    c
}

impl Store {
    pub(crate) fn seal_memory(
        &self,
        id: Uuid,
        revision: i64,
        text: &str,
    ) -> Result<Vec<u8>, StoreError> {
        match &self.cipher {
            None => Ok(text.as_bytes().to_vec()),
            Some(c) => c
                .seal("core.memory.content", &ctx(id, revision), text.as_bytes())
                .map_err(|_| StoreError::Corrupt("memory encryption")),
        }
    }

    fn open_memory(&self, id: Uuid, revision: i64, stored: &[u8]) -> Result<String, StoreError> {
        let bytes = match &self.cipher {
            None => stored.to_vec(),
            Some(c) => c
                .open("core.memory.content", &ctx(id, revision), stored)
                .map(|z| z.to_vec())
                .map_err(|_| StoreError::Corrupt("memory failed authentication"))?,
        };
        String::from_utf8(bytes).map_err(|_| StoreError::Corrupt("memory is not UTF-8"))
    }

    fn memory_row(&self, r: &Row) -> Result<MemoryRow, StoreError> {
        let id: Uuid = r.get(0);
        let revision: i64 = r.get(12);
        Ok(MemoryRow {
            memory_id: id,
            principal: r.get(1),
            mtype: r.get(2),
            scope: r.get(3),
            classification: r.get(4),
            content: self.open_memory(id, revision, r.get::<_, &[u8]>(5))?,
            source_kind: r.get(6),
            source_ref: r.get(7),
            confirmed: r.get(8),
            confidence: r.get(9),
            valid_until: r.get(10),
            retention_days: r.get(11),
            revision,
            created_at: r.get(13),
            updated_at: r.get(14),
        })
    }

    /// Stores a memory. The same normalized content in the same principal, type and scope is a
    /// duplicate and returns the existing record without changing it.
    pub async fn remember(
        &self,
        m: &NewMemory<'_>,
        now: OffsetDateTime,
    ) -> Result<Remembered, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        // Serialize writers of one principal so duplicate detection cannot race.
        tx.execute(
            "select pg_advisory_xact_lock(hashtextextended($1, 19))",
            &[&m.principal],
        )
        .await?;
        let wanted = normalize(m.content);
        for r in tx
            .query(
                &format!("select {COLS} from core.memory where principal_id = $1 and mtype = $2 and scope = $3"),
                &[&m.principal, &m.mtype, &m.scope],
            )
            .await?
        {
            let row = self.memory_row(&r)?;
            if normalize(&row.content) == wanted {
                return Ok(Remembered { memory_id: row.memory_id, duplicate: true });
            }
        }
        let id = Uuid::new_v4();
        let sealed = self.seal_memory(id, 1, m.content)?;
        let retention = m
            .retention_days
            .map(|d| i32::try_from(d).unwrap_or(i32::MAX));
        let expires = retention.map(|d| now + time::Duration::days(i64::from(d)));
        tx.execute(
            "insert into core.memory (memory_id, principal_id, mtype, scope, classification, content, source_kind, source_ref,
               confirmed, confidence, valid_from, valid_until, retention_days, expires_at, revision, created_at, updated_at)
             values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,1,$11,$11)",
            &[&id, &m.principal, &m.mtype, &m.scope, &m.classification, &sealed, &m.source_kind, &m.source_ref,
              &m.confirmed, &m.confidence, &now, &m.valid_until, &retention, &expires],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: m.principal,
                action: "memory.remembered",
                subject: &id.to_string(),
                outcome: m.classification,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(Remembered {
            memory_id: id,
            duplicate: false,
        })
    }

    /// Candidate records for a query, after principal, scope, classification, validity, expiry and
    /// type predicates. Nothing that fails them is ever decrypted.
    pub async fn memory_candidates(
        &self,
        f: &MemoryFilter<'_>,
    ) -> Result<Vec<MemoryRow>, StoreError> {
        if f.scopes.is_empty() {
            return Ok(Vec::new());
        }
        let classes: Vec<&str> = ["public", "internal", "sensitive"]
            .into_iter()
            .take(usize::from(f.max_class) + 1)
            .collect();
        let c = self.pool().get().await?;
        let rows = c
            .query(
                &format!(
                    "select {COLS} from core.memory
                     where principal_id = $1 and scope = any($2) and classification = any($3)
                       and valid_from <= $4 and (valid_until is null or valid_until > $4)
                       and (expires_at is null or expires_at > $4)
                       and ($5::text is null or mtype = $5)
                     order by updated_at desc limit $6"
                ),
                &[
                    &f.principal,
                    &f.scopes,
                    &classes,
                    &f.now,
                    &f.mtype,
                    &f.limit,
                ],
            )
            .await?;
        rows.iter().map(|r| self.memory_row(r)).collect()
    }

    /// One record owned by `principal`.
    pub async fn get_memory(
        &self,
        principal: &str,
        id: Uuid,
    ) -> Result<Option<MemoryRow>, StoreError> {
        let c = self.pool().get().await?;
        c.query_opt(
            &format!("select {COLS} from core.memory where memory_id = $1 and principal_id = $2"),
            &[&id, &principal],
        )
        .await?
        .map(|r| self.memory_row(&r))
        .transpose()
    }

    /// Replaces the content of a memory; the previous content stays in the revision history.
    pub async fn correct_memory(
        &self,
        principal: &str,
        id: Uuid,
        content: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> Result<Option<MemoryRow>, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let Some(cur) = tx
            .query_opt(
                &format!("select {COLS} from core.memory where memory_id = $1 and principal_id = $2 for update"),
                &[&id, &principal],
            )
            .await?
        else {
            return Ok(None);
        };
        let old = self.memory_row(&cur)?;
        let old_sealed: Vec<u8> = cur.get(5);
        tx.execute(
            "insert into core.memory_revision (memory_id, revision, content, reason, at) values ($1,$2,$3,$4,$5)",
            &[&id, &old.revision, &old_sealed, &reason, &now],
        )
        .await?;
        let next = old.revision + 1;
        let sealed = self.seal_memory(id, next, content)?;
        tx.execute(
            "update core.memory set content = $2, revision = $3, updated_at = $4, confirmed = true where memory_id = $1",
            &[&id, &sealed, &next, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "memory.corrected",
                subject: &id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        let row = tx
            .query_one(
                &format!("select {COLS} from core.memory where memory_id = $1"),
                &[&id],
            )
            .await?;
        let out = self.memory_row(&row)?;
        tx.commit().await?;
        Ok(Some(out))
    }

    /// Deletes a memory with its history and leaves a tombstone and an audit record carrying only the id.
    /// Returns false when the principal owns no such memory.
    pub async fn forget_memory(
        &self,
        principal: &str,
        id: Uuid,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let n = tx
            .execute(
                "delete from core.memory where memory_id = $1 and principal_id = $2",
                &[&id, &principal],
            )
            .await?;
        if n == 0 {
            return Ok(false);
        }
        tx.execute(
            "insert into core.tombstone (kind, subject_id, deleted_at) values ('memory', $1, $2) on conflict do nothing",
            &[&id.to_string(), &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "memory.forgotten",
                subject: &id.to_string(),
                outcome: "deleted",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Removes memories whose retention has elapsed (REQ-LIFE-003); returns how many.
    pub async fn purge_expired_memories(&self, now: OffsetDateTime) -> Result<u64, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.execute(
            "delete from core.memory where expires_at is not null and expires_at <= $1",
            &[&now],
        )
        .await?)
    }

    /// Every memory of a principal with its history (owner export, REQ-MEM-004).
    pub async fn export_memories(
        &self,
        principal: &str,
    ) -> Result<Vec<(MemoryRow, Vec<(i64, String, String)>)>, StoreError> {
        let c = self.pool().get().await?;
        let mut out = Vec::new();
        for r in c.query(&format!("select {COLS} from core.memory where principal_id = $1 order by created_at, memory_id"), &[&principal]).await? {
            let row = self.memory_row(&r)?;
            let mut hist = Vec::new();
            for h in c
                .query("select revision, content, reason from core.memory_revision where memory_id = $1 order by revision", &[&row.memory_id])
                .await?
            {
                let rev: i64 = h.get(0);
                hist.push((rev, self.open_memory(row.memory_id, rev, h.get::<_, &[u8]>(1))?, h.get::<_, String>(2)));
            }
            out.push((row, hist));
        }
        Ok(out)
    }

    /// Imports an exported memory with its history, keeping its id, classification, provenance and revisions
    /// (REQ-LIFE-005). An id that already exists is left untouched and reported as `false`, so importing the
    /// same export twice changes nothing. A memory whose id was deleted (tombstoned) is refused.
    pub async fn import_memory(
        &self,
        m: &MemoryRow,
        history: &[(i64, String, String)],
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let dead = tx
            .query_opt(
                "select 1 from core.tombstone where kind = 'memory' and subject_id = $1",
                &[&m.memory_id.to_string()],
            )
            .await?
            .is_some();
        if dead {
            return Ok(false);
        }
        let ts = |u: i64| OffsetDateTime::from_unix_timestamp(u).unwrap_or(now);
        let valid_until = m.valid_until.map(ts);
        let sealed = self.seal_memory(m.memory_id, m.revision, &m.content)?;
        let n = tx
            .execute(
                "insert into core.memory (memory_id, principal_id, mtype, scope, classification, content, source_kind, source_ref,
                   confirmed, confidence, valid_from, valid_until, retention_days, expires_at, revision, created_at, updated_at)
                 values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,null,$14,$11,$15) on conflict do nothing",
                &[&m.memory_id, &m.principal, &m.mtype, &m.scope, &m.classification, &sealed, &m.source_kind, &m.source_ref,
                  &m.confirmed, &m.confidence, &ts(m.created_at), &valid_until, &m.retention_days, &m.revision, &ts(m.updated_at)],
            )
            .await?;
        if n == 0 {
            return Ok(false);
        }
        for (rev, content, reason) in history {
            let sealed = self.seal_memory(m.memory_id, *rev, content)?;
            tx.execute(
                "insert into core.memory_revision (memory_id, revision, content, reason, at) values ($1,$2,$3,$4,$5)",
                &[&m.memory_id, rev, &sealed, reason, &ts(m.updated_at)],
            )
            .await?;
        }
        append(
            &tx,
            &AuditEvent {
                actor: &m.principal,
                action: "memory.imported",
                subject: &m.memory_id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}
