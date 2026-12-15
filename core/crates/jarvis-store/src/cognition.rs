//! Reflection, reviewed improvements and owner control of adaptation (REQ-COG-004, REQ-IDN-004).

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

impl Store {
    async fn require_owner(
        tx: &tokio_postgres::Transaction<'_>,
        who: &str,
    ) -> Result<(), StoreError> {
        let ok = tx
            .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&who])
            .await?
            .is_some();
        if ok {
            Ok(())
        } else {
            Err(reject(
                ErrorClass::PermissionDenied,
                "owner.required",
                "only the owner may do this",
            ))
        }
    }

    /// Stores a redacted outcome evaluation. Secret-looking text is replaced; if any remains the
    /// note is refused. Returns the reflection id.
    pub async fn record_reflection(
        &self,
        run_id: Option<Uuid>,
        outcome: &str,
        note: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let (clean, _) = jarvis_domain::redact(note);
        if !jarvis_domain::scan_secrets(&clean).is_empty() {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "reflection.secret",
                "note still contains secret material",
            ));
        }
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        c.execute(
            "insert into cognition.reflection (reflection_id, run_id, outcome, note, created_at) values ($1, $2, $3, $4, $5)",
            &[&id, &run_id, &outcome, &clean, &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "reflection.invalid", "invalid reflection"))?;
        Ok(id)
    }

    /// Records a candidate improvement. It stays `proposed` until an owner reviews it.
    pub async fn propose_improvement(
        &self,
        reflection: Uuid,
        proposal: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let (clean, _) = jarvis_domain::redact(proposal);
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        c.execute(
            "insert into cognition.improvement (improvement_id, reflection_id, proposal, created_at) values ($1, $2, $3, $4)",
            &[&id, &reflection, &clean, &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "improvement.invalid", "invalid improvement"))?;
        Ok(id)
    }

    /// Owner review. Approval needs the id of the regression test that will cover the change; the
    /// approval only unlocks a human-made, versioned change, it does not apply anything.
    pub async fn review_improvement(
        &self,
        owner: &str,
        improvement: Uuid,
        approve: bool,
        regression_test: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        Self::require_owner(&tx, owner).await?;
        if approve && regression_test.is_none_or(|t| t.trim().len() < 10) {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "improvement.needs_test",
                "approval requires a regression test reference",
            ));
        }
        let state = if approve { "approved" } else { "rejected" };
        let n = tx
            .execute(
                "update cognition.improvement set state = $2, reviewed_by = $3, regression_test = $4, reviewed_at = $5, revision = revision + 1
                 where improvement_id = $1 and state = 'proposed'",
                &[&improvement, &state, &owner, &regression_test.map(str::trim), &now],
            )
            .await?;
        if n != 1 {
            return Err(reject(
                ErrorClass::Conflict,
                "improvement.not_open",
                "improvement is not awaiting review",
            ));
        }
        append(
            &tx,
            &AuditEvent {
                actor: owner,
                action: "improvement.reviewed",
                subject: &improvement.to_string(),
                outcome: state,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// State of an improvement.
    pub async fn improvement_state(&self, id: Uuid) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state from cognition.improvement where improvement_id = $1",
            &[&id],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// Owner turns style adaptation on or off. Off means the stored identity is used verbatim.
    pub async fn set_adaptation(
        &self,
        owner: &str,
        enabled: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        Self::require_owner(&tx, owner).await?;
        tx.execute("update core.identity set adaptation = $1", &[&enabled])
            .await?;
        append(
            &tx,
            &AuditEvent {
                actor: owner,
                action: "identity.adaptation",
                subject: "identity",
                outcome: if enabled { "on" } else { "off" },
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether adaptation is on (default on; true when no identity exists yet).
    pub async fn adaptation_enabled(&self) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(
            c.query_opt("select adaptation from core.identity where singleton", &[])
                .await?
                .is_none_or(|r| r.get(0)),
        )
    }

    /// Owner resets the personality: the stored identity is removed and audited.
    pub async fn reset_identity(&self, owner: &str, now: OffsetDateTime) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        Self::require_owner(&tx, owner).await?;
        tx.execute("delete from core.identity where singleton", &[])
            .await?;
        append(
            &tx,
            &AuditEvent {
                actor: owner,
                action: "identity.reset",
                subject: "identity",
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
