use jarvis_domain::{Decision, Effect, evaluate};
use time::OffsetDateTime;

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

impl Store {
    /// Registers a principal. Idempotent; never un-revokes an existing principal.
    pub async fn register_principal(
        &self,
        principal_id: &str,
        kind: PrincipalKind,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "insert into security.principal (principal_id, kind, created_at) values ($1, $2, $3)
             on conflict do nothing",
            &[&principal_id, &kind.as_str(), &now],
        )
        .await?;
        Ok(())
    }

    /// Revokes a principal immediately; every later decision is `DenyPrincipal` (REQ-IAM-002).
    pub async fn revoke_principal(
        &self,
        principal_id: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "update security.principal set revoked_at = coalesce(revoked_at, $2) where principal_id = $1",
            &[&principal_id, &now],
        )
        .await?;
        Ok(())
    }

    /// Adds an exact-match rule and bumps the policy revision atomically.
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
}
