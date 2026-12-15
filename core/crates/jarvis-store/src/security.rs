use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::{Decision, DomainError, Effect, evaluate};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// Kind of a registered principal (IDENTITY_ACCESS REQ-IAM-002).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrincipalKind {
    /// A paired owner device.
    OwnerDevice,
    /// A Core-internal service.
    Service,
    /// A supervised agent.
    Agent,
}

impl PrincipalKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::OwnerDevice => "owner_device",
            Self::Service => "service",
            Self::Agent => "agent",
        }
    }
}

fn micros(t: OffsetDateTime) -> Result<i64, StoreError> {
    i64::try_from(t.unix_timestamp_nanos() / 1000).map_err(|_| StoreError::Corrupt("timestamp"))
}

const fn pairing_invalid() -> DomainError {
    DomainError {
        class: ErrorClass::PermissionDenied,
        code: "pairing.invalid",
        message: "the pairing code is invalid, expired or already used",
        retryable: false,
    }
}

fn hash_code(code: &str) -> Vec<u8> {
    Sha256::digest(code.as_bytes()).to_vec()
}

impl Store {
    /// Registers a principal and audits it atomically. Idempotent; never un-revokes.
    pub async fn register_principal(
        &self,
        principal_id: &str,
        kind: PrincipalKind,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        insert_principal(&tx, principal_id, kind, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Revokes a principal immediately; every later decision is `DenyPrincipal` (REQ-IAM-002).
    pub async fn revoke_principal(
        &self,
        principal_id: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "update security.principal set revoked_at = coalesce(revoked_at, $2) where principal_id = $1",
            &[&principal_id, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "core",
                action: "principal.revoked",
                subject: principal_id,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Adds an exact-match rule, bumps the policy revision and audits it atomically.
    pub async fn add_rule(
        &self,
        principal_id: &str,
        action: &str,
        effect: Effect,
        now: OffsetDateTime,
    ) -> Result<i64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let rev: i64 = tx
            .query_one(
                "update security.policy_state set revision = revision + 1 returning revision",
                &[],
            )
            .await?
            .get(0);
        let e = if effect == Effect::Allow {
            "allow"
        } else {
            "deny"
        };
        tx.execute(
            "insert into security.rule (principal_id, action, effect, revision, created_at)
             values ($1, $2, $3, $4, $5) on conflict do nothing",
            &[&principal_id, &action, &e, &rev, &now],
        )
        .await?;
        let subject = format!("{principal_id}:{action}");
        append(
            &tx,
            &AuditEvent {
                actor: "core",
                action: "policy.rule_added",
                subject: &subject,
                outcome: e,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(rev)
    }

    /// Decides whether `principal_id` may perform `action`. Errors are returned to the caller, which
    /// MUST treat them as a denial (fail closed, REQ-SEC-001).
    pub async fn authorize(
        &self,
        principal_id: &str,
        action: &str,
    ) -> Result<Decision, StoreError> {
        let c = self.pool().get().await?;
        let active = c
            .query_opt(
                "select revoked_at is null from security.principal where principal_id = $1",
                &[&principal_id],
            )
            .await?
            .is_some_and(|r| r.get::<_, bool>(0));
        let rows = c
            .query(
                "select effect from security.rule where principal_id = $1 and action = $2",
                &[&principal_id, &action],
            )
            .await?;
        let effects: Vec<Effect> = rows
            .iter()
            .map(|r| {
                if r.get::<_, String>(0) == "allow" {
                    Effect::Allow
                } else {
                    Effect::Deny
                }
            })
            .collect();
        Ok(evaluate(active, &effects))
    }

    /// Audits an authorization decision (allow and deny alike). Callers must fail closed on error.
    pub async fn audit_decision(
        &self,
        principal_id: &str,
        action: &str,
        decision: Decision,
        now: OffsetDateTime,
    ) -> Result<i64, StoreError> {
        let outcome = match decision {
            Decision::Allow => "allow",
            Decision::DenyExplicit => "deny_explicit",
            Decision::DenyDefault => "deny_default",
            Decision::DenyPrincipal => "deny_principal",
        };
        self.audit(
            &AuditEvent {
                actor: principal_id,
                action: "authz.decision",
                subject: action,
                outcome,
            },
            now,
        )
        .await
    }

    /// Issues a one-time pairing code for a new principal. Only its hash is stored; the code is
    /// returned once and never logged or audited. Pairing never grants rules: a freshly paired
    /// principal is still default-deny until the owner adds rules.
    pub async fn create_pairing(
        &self,
        principal_id: &str,
        kind: PrincipalKind,
        ttl_seconds: u32,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        let code = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let expires = micros(now)? + i64::from(ttl_seconds) * 1_000_000;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "insert into security.pairing (code_hash, principal_id, kind, expires_micros)
             values ($1, $2, $3, $4)",
            &[&hash_code(&code), &principal_id, &kind.as_str(), &expires],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "core",
                action: "pairing.created",
                subject: principal_id,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(code)
    }

    /// Redeems a pairing code exactly once. Unknown, used and expired codes are indistinguishable
    /// to the caller (no oracle); replays fail (AT-IAM-001). Returns the registered principal id.
    pub async fn redeem_pairing(
        &self,
        code: &str,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        self.redeem_inner(code, None, now).await
    }

    /// Redeems a pairing code and binds the presenting device's certificate fingerprint to the new
    /// principal in the same transaction. A fingerprint that is already bound is refused like any
    /// other invalid pairing (the code stays unused).
    pub async fn redeem_pairing_for_device(
        &self,
        code: &str,
        fingerprint: &[u8; 32],
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        self.redeem_inner(code, Some(fingerprint), now).await
    }

    async fn redeem_inner(
        &self,
        code: &str,
        fingerprint: Option<&[u8; 32]>,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        let t = micros(now)?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let row = tx
            .query_opt(
                "update security.pairing set used_micros = $2
                 where code_hash = $1 and used_micros is null and expires_micros > $2
                 returning principal_id, kind",
                &[&hash_code(code), &t],
            )
            .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            self.audit(
                &AuditEvent {
                    actor: "unknown",
                    action: "pairing.redeem",
                    subject: "-",
                    outcome: "rejected",
                },
                now,
            )
            .await?;
            return Err(StoreError::Rejected(pairing_invalid()));
        };
        let (pid, kind): (String, String) = (row.get(0), row.get(1));
        let kind = match kind.as_str() {
            "owner_device" => PrincipalKind::OwnerDevice,
            "service" => PrincipalKind::Service,
            "agent" => PrincipalKind::Agent,
            _ => return Err(StoreError::Corrupt("pairing kind")),
        };
        insert_principal(&tx, &pid, kind, now).await?;
        if let Some(fp) = fingerprint {
            let n = tx
                .execute(
                    "insert into security.device (fingerprint, principal_id, paired_at)
                     values ($1, $2, $3) on conflict do nothing",
                    &[&fp.as_slice(), &pid, &now],
                )
                .await?;
            if n != 1 {
                tx.rollback().await?;
                self.audit(
                    &AuditEvent {
                        actor: "unknown",
                        action: "pairing.redeem",
                        subject: "-",
                        outcome: "rejected",
                    },
                    now,
                )
                .await?;
                return Err(StoreError::Rejected(pairing_invalid()));
            }
        }
        append(
            &tx,
            &AuditEvent {
                actor: &pid,
                action: "pairing.redeem",
                subject: &pid,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(pid)
    }
}

async fn insert_principal(
    tx: &tokio_postgres::Transaction<'_>,
    principal_id: &str,
    kind: PrincipalKind,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute(
        "insert into security.principal (principal_id, kind, created_at) values ($1, $2, $3)
         on conflict do nothing",
        &[&principal_id, &kind.as_str(), &now],
    )
    .await?;
    append(
        tx,
        &AuditEvent {
            actor: "core",
            action: "principal.registered",
            subject: principal_id,
            outcome: kind.as_str(),
        },
        now,
    )
    .await?;
    Ok(())
}

impl Store {
    /// The principal bound to a device certificate, only while neither the device nor its principal
    /// is revoked. `None` means: not paired, or no longer trusted.
    pub async fn device_principal(
        &self,
        fingerprint: &[u8; 32],
    ) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_opt(
                "select d.principal_id from security.device d
                 join security.principal p using (principal_id)
                 where d.fingerprint = $1 and d.revoked_at is null and p.revoked_at is null",
                &[&fingerprint.as_slice()],
            )
            .await?;
        Ok(r.map(|r| r.get(0)))
    }

    /// Revokes one device (its principal stays valid). Returns whether a device was revoked.
    pub async fn revoke_device(
        &self,
        fingerprint: &[u8; 32],
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let row = tx
            .query_opt(
                "update security.device set revoked_at = $2
                 where fingerprint = $1 and revoked_at is null returning principal_id",
                &[&fingerprint.as_slice(), &now],
            )
            .await?;
        let revoked = row.is_some();
        if let Some(r) = row {
            let pid: String = r.get(0);
            append(
                &tx,
                &AuditEvent {
                    actor: &pid,
                    action: "device.revoked",
                    subject: &pid,
                    outcome: "ok",
                },
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(revoked)
    }
}
