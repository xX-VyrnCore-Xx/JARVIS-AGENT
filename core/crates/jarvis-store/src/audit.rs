//! Tamper-evident audit chain (REQ-SEC-003).
//!
//! Each record's hash covers its sequence, timestamp, fields and the previous hash. Records never
//! contain payloads or secrets: only identifiers, an action name and an outcome, each truncated.
//! The database trigger forbids UPDATE/DELETE/TRUNCATE; because a superuser can bypass that,
//! [`Store::verify_audit`] additionally checks an HMAC [`Anchor`] whose key lives outside the database.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio_postgres::Transaction;

use crate::{Store, StoreError};

const GENESIS: [u8; 32] = [0; 32];
const MAX_FIELD: usize = 128;

/// One audit event to append.
pub struct AuditEvent<'a> {
    /// Who acted (principal id or `core`).
    pub actor: &'a str,
    /// Stable action name, e.g. `authz.decision`, `policy.rule_added`.
    pub action: &'a str,
    /// What was acted upon (principal id, command type, ...); never a payload.
    pub subject: &'a str,
    /// Result, e.g. `allow`, `deny_default`, `ok`.
    pub outcome: &'a str,
}

/// A signed pointer to the chain head, stored outside the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    /// Sequence of the anchored record.
    pub seq: i64,
    /// Hash of the anchored record.
    pub hash: [u8; 32],
    /// HMAC-SHA256 over `seq || hash` under the anchor key.
    pub mac: [u8; 32],
}

/// Result of a successful verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    /// Number of verified records.
    pub records: i64,
    /// Hash of the last record (genesis zeros when empty).
    pub head: [u8; 32],
}

fn clip(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_FIELD)
        .collect()
}

fn micros(t: OffsetDateTime) -> Result<i64, StoreError> {
    i64::try_from(t.unix_timestamp_nanos() / 1000).map_err(|_| StoreError::Corrupt("timestamp"))
}

fn chain_hash(seq: i64, ts: i64, fields: [&str; 4], prev: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"jarvis.audit.v1");
    h.update(seq.to_be_bytes());
    h.update(ts.to_be_bytes());
    for f in fields {
        h.update((u32::try_from(f.len()).unwrap_or(u32::MAX)).to_be_bytes());
        h.update(f.as_bytes());
    }
    h.update(prev);
    h.finalize().into()
}

fn mac(key: &[u8], seq: i64, hash: &[u8; 32]) -> Result<[u8; 32], StoreError> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .map_err(|_| StoreError::Corrupt("anchor key"))?;
    m.update(&seq.to_be_bytes());
    m.update(hash);
    Ok(m.finalize().into_bytes().into())
}

fn arr(v: &[u8]) -> Result<[u8; 32], StoreError> {
    v.try_into().map_err(|_| StoreError::Corrupt("hash length"))
}

/// Appends an event inside the caller's transaction, so the audited change and its record commit
/// or roll back together. The head row lock serializes appenders.
pub(crate) async fn append(
    tx: &Transaction<'_>,
    ev: &AuditEvent<'_>,
    now: OffsetDateTime,
) -> Result<i64, StoreError> {
    let head = tx
        .query_one(
            "select seq, hash from security.audit_head where singleton for update",
            &[],
        )
        .await?;
    let (last, prev): (i64, Vec<u8>) = (head.get(0), head.get(1));
    let prev = arr(&prev)?;
    let seq = last + 1;
    let ts = micros(now)?;
    let (a, b, c, d) = (
        clip(ev.actor),
        clip(ev.action),
        clip(ev.subject),
        clip(ev.outcome),
    );
    let hash = chain_hash(seq, ts, [&a, &b, &c, &d], &prev);
    tx.execute(
        "insert into security.audit_log (seq, ts_micros, actor, action, subject, outcome, prev_hash, hash)
         values ($1, $2, $3, $4, $5, $6, $7, $8)",
        &[&seq, &ts, &a, &b, &c, &d, &prev.as_slice(), &hash.as_slice()],
    )
    .await?;
    tx.execute(
        "update security.audit_head set seq = $1, hash = $2 where singleton",
        &[&seq, &hash.as_slice()],
    )
    .await?;
    Ok(seq)
}

impl Store {
    /// Appends a stand-alone audit event (its own transaction).
    pub async fn audit(&self, ev: &AuditEvent<'_>, now: OffsetDateTime) -> Result<i64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let seq = append(&tx, ev, now).await?;
        tx.commit().await?;
        Ok(seq)
    }

    /// `(principal, count)` of authorization decisions that denied since `since`, most denied first. Reads the audit chain;
    /// it shows who asked for what was refused, never what the requests carried.
    pub async fn denied_since(
        &self,
        since: OffsetDateTime,
    ) -> Result<Vec<(String, i64)>, StoreError> {
        let micros = i64::try_from(since.unix_timestamp_nanos() / 1000).unwrap_or(0);
        let c = self.pool().get().await?;
        Ok(c.query(
            "select actor, count(*) from security.audit_log
             where action = 'authz.decision' and outcome like 'deny%' and ts_micros >= $1
             group by actor order by count(*) desc, actor limit 20",
            &[&micros],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
    }

    /// Unix seconds of the newest audit record with this action, if any.
    pub async fn last_audit_at(&self, action: &str) -> Result<Option<i64>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select max(ts_micros) from security.audit_log where action = $1",
            &[&action],
        )
        .await?
        .get::<_, Option<i64>>(0)
        .map(|m| m / 1_000_000))
    }

    /// Creates an anchor for the current head. Store it, with the key, outside the database.
    pub async fn audit_anchor(&self, key: &[u8]) -> Result<Anchor, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select seq, hash from security.audit_head where singleton",
                &[],
            )
            .await?;
        let (seq, hash): (i64, Vec<u8>) = (r.get(0), r.get(1));
        let hash = arr(&hash)?;
        Ok(Anchor {
            seq,
            hash,
            mac: mac(key, seq, &hash)?,
        })
    }

    /// Re-walks the whole chain and checks the head and, when given, an anchor. Any modified,
    /// reordered, inserted or removed record (including a truncated tail) is reported.
    pub async fn verify_audit(
        &self,
        anchor: Option<(&Anchor, &[u8])>,
    ) -> Result<AuditReport, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select seq, ts_micros, actor, action, subject, outcome, prev_hash, hash
                 from security.audit_log order by seq",
                &[],
            )
            .await?;
        let mut prev = GENESIS;
        let mut expect = 1i64;
        let mut anchored_ok = anchor.is_none();
        for r in &rows {
            let seq: i64 = r.get(0);
            if seq != expect {
                return Err(StoreError::AuditViolation("sequence gap or reorder"));
            }
            let stored_prev = arr(r.get::<_, &[u8]>(6))?;
            let stored = arr(r.get::<_, &[u8]>(7))?;
            if stored_prev != prev {
                return Err(StoreError::AuditViolation("broken previous-hash link"));
            }
            let (a, b, cc, d): (String, String, String, String) =
                (r.get(2), r.get(3), r.get(4), r.get(5));
            if chain_hash(seq, r.get(1), [&a, &b, &cc, &d], &prev) != stored {
                return Err(StoreError::AuditViolation("record hash mismatch"));
            }
            if let Some((an, _)) = anchor
                && an.seq == seq
            {
                anchored_ok = an.hash == stored;
            }
            prev = stored;
            expect += 1;
        }
        let records = expect - 1;
        let head = c
            .query_one(
                "select seq, hash from security.audit_head where singleton",
                &[],
            )
            .await?;
        if head.get::<_, i64>(0) != records || arr(head.get::<_, &[u8]>(1))? != prev {
            return Err(StoreError::AuditViolation("head does not match chain"));
        }
        if let Some((an, key)) = anchor {
            if mac(key, an.seq, &an.hash)? != an.mac {
                return Err(StoreError::AuditViolation("anchor signature invalid"));
            }
            if an.seq > records {
                return Err(StoreError::AuditViolation("records removed after anchor"));
            }
            if an.seq == 0 {
                anchored_ok = an.hash == GENESIS;
            }
            if !anchored_ok {
                return Err(StoreError::AuditViolation("anchored record differs"));
            }
        }
        Ok(AuditReport {
            records,
            head: prev,
        })
    }
}
