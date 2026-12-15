//! Capability tokens and approvals (REQ-IAM-003, REQ-IAM-004).
//!
//! * A capability only NARROWS what RBAC already allows: the effective decision is
//!   `rule allow (and no deny)` AND `token valid` AND `token scope covers` AND `origin matches`.
//! * Delegation yields the intersection of the parent scope and the request; the chain is
//!   re-validated on every use, so revoking or expiring any ancestor kills every descendant.
//! * An approval binds action, target, parameter digest, principal, policy revision, expiry and a
//!   secret nonce. It is consumed once, in the transaction that re-evaluates policy.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::{Decision, DomainError, Scope};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{Store, StoreError};

/// Where the caller is connecting from (ABAC context).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Local owner socket.
    Local,
    /// Paired remote device.
    Remote,
}

/// Which origins a capability accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginRule {
    /// Any origin.
    Any,
    /// Local only.
    Local,
    /// Remote only.
    Remote,
}

impl OriginRule {
    fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }

    fn allows(s: &str, o: Origin) -> bool {
        matches!(
            (s, o),
            ("any", _) | ("local", Origin::Local) | ("remote", Origin::Remote)
        )
    }
}

/// Outcome of a capability check; every non-`Allow` is a denial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapDecision {
    /// Allowed.
    Allow,
    /// Token unknown.
    DenyUnknown,
    /// Token (or an ancestor) expired.
    DenyExpired,
    /// Token (or an ancestor) revoked.
    DenyRevoked,
    /// Token belongs to another principal.
    DenyHolder,
    /// Action or resource outside the effective scope.
    DenyScope,
    /// Caller origin not accepted.
    DenyOrigin,
    /// RBAC refused (default deny, explicit deny or revoked principal).
    DenyPolicy(Decision),
}

/// A secret approval handle: both parts are required to consume it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalToken {
    /// Approval id.
    pub approval_id: Uuid,
    /// Secret nonce (only its hash is stored).
    pub nonce: String,
}

fn rejected(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// Canonical digest of what is being approved.
#[must_use]
pub fn action_digest(action: &str, target: &str, params: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    for part in [action.as_bytes(), target.as_bytes(), params] {
        h.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        h.update(part);
    }
    h.finalize().into()
}

fn nonce_hash(n: &str) -> [u8; 32] {
    Sha256::digest(n.as_bytes()).into()
}

struct Link {
    holder: String,
    scope: Scope,
    origin: String,
    expires: OffsetDateTime,
    revoked: bool,
}

impl Store {
    async fn chain(&self, token: Uuid) -> Result<Vec<Link>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "with recursive chain as (
                    select 1 as depth, * from security.capability where token_id = $1
                    union all
                    select ch.depth + 1, p.* from security.capability p
                    join chain ch on p.token_id = ch.parent_id where ch.depth < 8)
                 select holder, actions, resource_prefix, origin, expires_at, revoked_at is not null
                 from chain order by depth",
                &[&token],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Link {
                holder: r.get(0),
                scope: Scope::new(r.get::<_, Vec<String>>(1), r.get::<_, String>(2)),
                origin: r.get(3),
                expires: r.get(4),
                revoked: r.get(5),
            })
            .collect())
    }

    /// Issues a root capability to `holder`.
    pub async fn issue_capability(
        &self,
        issuer: &str,
        holder: &str,
        scope: &Scope,
        origin: OriginRule,
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let id = Uuid::new_v4();
        let actions: Vec<&str> = scope.actions().iter().map(String::as_str).collect();
        let c = self.pool().get().await?;
        c.execute(
            "insert into security.capability
                (token_id, holder, issuer, actions, resource_prefix, origin, issued_at, expires_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &id,
                &holder,
                &issuer,
                &actions,
                &scope.prefix(),
                &origin.as_str(),
                &now,
                &(now + ttl),
            ],
        )
        .await?;
        Ok(id)
    }

    /// Delegates from `parent` (held by `delegator`) to `to`. The child scope is the intersection of
    /// the parent's effective scope and the request, expiry is the earlier of the two, and the
    /// origin restriction is inherited. Nothing left after intersecting is refused.
    pub async fn delegate_capability(
        &self,
        parent: Uuid,
        delegator: &str,
        to: &str,
        request: &Scope,
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let chain = self.chain(parent).await?;
        let Some(leaf) = chain.first() else {
            return Err(rejected(
                ErrorClass::PermissionDenied,
                "capability.unknown",
                "unknown capability",
            ));
        };
        if leaf.holder != delegator {
            return Err(rejected(
                ErrorClass::PermissionDenied,
                "capability.not_holder",
                "not the holder",
            ));
        }
        let (scope, expires, origin) = self.effective(&chain, now)?;
        let Some(child) = scope.intersect(request) else {
            return Err(rejected(
                ErrorClass::PermissionDenied,
                "capability.empty_scope",
                "nothing left after intersection",
            ));
        };
        let exp = expires.min(now + ttl);
        let id = Uuid::new_v4();
        let actions: Vec<&str> = child.actions().iter().map(String::as_str).collect();
        let c = self.pool().get().await?;
        c.execute(
            "insert into security.capability
                (token_id, holder, issuer, parent_id, actions, resource_prefix, origin, issued_at, expires_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[&id, &to, &delegator, &parent, &actions, &child.prefix(), &origin, &now, &exp],
        )
        .await?;
        Ok(id)
    }

    fn effective(
        &self,
        chain: &[Link],
        now: OffsetDateTime,
    ) -> Result<(Scope, OffsetDateTime, String), StoreError> {
        let mut scope: Option<Scope> = None;
        let mut expires = chain[0].expires;
        let mut origin = "any".to_owned();
        for l in chain {
            if l.revoked {
                return Err(rejected(
                    ErrorClass::PermissionDenied,
                    "capability.revoked",
                    "capability revoked",
                ));
            }
            if l.expires <= now {
                return Err(rejected(
                    ErrorClass::PermissionDenied,
                    "capability.expired",
                    "capability expired",
                ));
            }
            expires = expires.min(l.expires);
            if l.origin != "any" {
                origin.clone_from(&l.origin);
            }
            scope = match scope {
                None => Some(l.scope.clone()),
                Some(s) => s.intersect(&l.scope),
            };
            if scope.is_none() {
                return Err(rejected(
                    ErrorClass::PermissionDenied,
                    "capability.empty_scope",
                    "empty effective scope",
                ));
            }
        }
        scope.map(|s| (s, expires, origin)).ok_or_else(|| {
            rejected(
                ErrorClass::PermissionDenied,
                "capability.unknown",
                "unknown capability",
            )
        })
    }

    /// Revokes a capability; every descendant stops working because chains are re-validated.
    pub async fn revoke_capability(
        &self,
        token: Uuid,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.execute(
            "update security.capability set revoked_at = $2 where token_id = $1 and revoked_at is null",
            &[&token, &now],
        )
        .await?
            == 1)
    }

    /// Full check: RBAC (default deny, deny overrides) AND token chain AND scope AND origin.
    pub async fn authorize_capability(
        &self,
        token: Uuid,
        principal: &str,
        action: &str,
        resource: &str,
        origin: Origin,
        now: OffsetDateTime,
    ) -> Result<CapDecision, StoreError> {
        let chain = self.chain(token).await?;
        let Some(leaf) = chain.first() else {
            return Ok(CapDecision::DenyUnknown);
        };
        if leaf.holder != principal {
            return Ok(CapDecision::DenyHolder);
        }
        if chain.iter().any(|l| l.revoked) {
            return Ok(CapDecision::DenyRevoked);
        }
        if chain.iter().any(|l| l.expires <= now) {
            return Ok(CapDecision::DenyExpired);
        }
        if chain.iter().any(|l| !OriginRule::allows(&l.origin, origin)) {
            return Ok(CapDecision::DenyOrigin);
        }
        let mut eff: Option<Scope> = None;
        for l in &chain {
            eff = match eff {
                None => Some(l.scope.clone()),
                Some(s) => s.intersect(&l.scope),
            };
        }
        if !eff.is_some_and(|s| s.covers(action, resource)) {
            return Ok(CapDecision::DenyScope);
        }
        let d = self.authorize(principal, action).await?;
        Ok(if d.is_allowed() {
            CapDecision::Allow
        } else {
            CapDecision::DenyPolicy(d)
        })
    }

    /// Records an owner approval for exactly this action, target and parameters under the current
    /// policy revision. The returned token is the only way to consume it.
    pub async fn grant_approval(
        &self,
        principal: &str,
        action: &str,
        target: &str,
        params: &[u8],
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<ApprovalToken, StoreError> {
        let id = Uuid::new_v4();
        let nonce = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let digest = action_digest(action, target, params);
        let c = self.pool().get().await?;
        c.execute(
            "insert into security.approval
                (approval_id, principal_id, action, target, params_digest, policy_revision, nonce_hash,
                 issued_at, expires_at)
             select $1, $2, $3, $4, $5, revision, $6, $7, $8 from security.policy_state",
            &[&id, &principal, &action, &target, &digest.as_slice(), &nonce_hash(&nonce).as_slice(), &now, &(now + ttl)],
        )
        .await?;
        Ok(ApprovalToken {
            approval_id: id,
            nonce,
        })
    }

    /// Consumes an approval at execution time. Rejected (with one generic code, so a probe learns
    /// nothing) when the nonce is wrong, it was already consumed or expired, the principal, action,
    /// target or parameters differ from what was approved, the policy revision moved, or policy no
    /// longer allows the principal. Consumption is atomic: concurrent attempts yield one winner.
    pub async fn consume_approval(
        &self,
        token: &ApprovalToken,
        principal: &str,
        action: &str,
        target: &str,
        params: &[u8],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let invalid = || {
            rejected(
                ErrorClass::PermissionDenied,
                "approval.invalid",
                "the approval is not valid for this action",
            )
        };
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let row = tx
            .query_opt(
                "select principal_id, action, target, params_digest, policy_revision, nonce_hash,
                        expires_at, consumed_at is not null
                 from security.approval where approval_id = $1 for update",
                &[&token.approval_id],
            )
            .await?;
        let Some(r) = row else { return Err(invalid()) };
        let (p, a, t, d, rev, nh, exp, used): (
            String,
            String,
            String,
            Vec<u8>,
            i64,
            Vec<u8>,
            OffsetDateTime,
            bool,
        ) = (
            r.get(0),
            r.get(1),
            r.get(2),
            r.get(3),
            r.get(4),
            r.get(5),
            r.get(6),
            r.get(7),
        );
        let current: i64 = tx
            .query_one("select revision from security.policy_state", &[])
            .await?
            .get(0);
        let ok = !used
            && exp > now
            && p == principal
            && a == action
            && t == target
            && d == action_digest(action, target, params)
            && nh == nonce_hash(&token.nonce)
            && rev == current;
        if !ok {
            return Err(invalid());
        }
        // Re-evaluate at execution time (no time-of-check/time-of-use gap).
        let active = tx
            .query_opt(
                "select revoked_at is null from security.principal where principal_id = $1",
                &[&principal],
            )
            .await?
            .is_some_and(|r| r.get::<_, bool>(0));
        let effects: Vec<jarvis_domain::Effect> = tx
            .query(
                "select effect from security.rule where principal_id = $1 and action = $2",
                &[&principal, &action],
            )
            .await?
            .iter()
            .map(|r| {
                if r.get::<_, String>(0) == "allow" {
                    jarvis_domain::Effect::Allow
                } else {
                    jarvis_domain::Effect::Deny
                }
            })
            .collect();
        if !jarvis_domain::evaluate(active, &effects).is_allowed() {
            return Err(invalid());
        }
        tx.execute(
            "update security.approval set consumed_at = $2 where approval_id = $1",
            &[&token.approval_id, &now],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
