//! Connector registry and identity storage (REQ-CTX-003, REQ-PRV-005, REQ-VIS-001).

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::identity::IdentityDoc;
use jarvis_domain::{ConnectorPolicy, DataClass, DomainError};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// A registered external destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    /// Id.
    pub connector_id: Uuid,
    /// Exact lowercase host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// What the policy engine needs.
    pub policy: ConnectorPolicy,
}

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// Digest of the exact notice text the owner must have seen.
#[must_use]
pub fn notice_digest(notice: &str) -> [u8; 32] {
    Sha256::digest(notice.as_bytes()).into()
}

impl Store {
    /// Registers a destination (disabled). `max_class` may not be `secret`.
    pub async fn register_connector(
        &self,
        host: &str,
        port: u16,
        purposes: &[&str],
        max_class: DataClass,
        retention_notice: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        if max_class == DataClass::Secret
            || purposes.is_empty()
            || host != host.to_ascii_lowercase()
        {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "connector.invalid",
                "invalid connector",
            ));
        }
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "insert into integration.connector
                (connector_id, host, port, purposes, max_class, retention_notice, notice_digest, created_at)
             values ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[&id, &host, &i32::from(port), &purposes, &max_class.as_str(), &retention_notice,
              &notice_digest(retention_notice).as_slice(), &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "connector.invalid", "invalid or duplicate connector"))?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "connector.registered",
                subject: host,
                outcome: "disabled",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// The retention limitations the owner must be shown before enabling, with their digest.
    pub async fn connector_notice(
        &self,
        id: Uuid,
    ) -> Result<Option<(String, [u8; 32])>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt("select retention_notice, notice_digest from integration.connector where connector_id = $1", &[&id])
            .await?
            .map(|r| {
                let d: Vec<u8> = r.get(1);
                (r.get(0), d.try_into().unwrap_or([0u8; 32]))
            }))
    }

    /// Enables a connector. The owner must present the digest of the notice they were shown; any
    /// other value (a notice never displayed, or one that changed) is refused.
    pub async fn enable_connector(
        &self,
        id: Uuid,
        seen_digest: [u8; 32],
        owner: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let is_owner = tx
            .query_opt(
                "select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null",
                &[&owner],
            )
            .await?
            .is_some();
        if !is_owner {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "connector.not_owner",
                "only the owner enables connectors",
            ));
        }
        let n = tx
            .execute(
                "update integration.connector set enabled_at = $3, enabled_by = $4
                 where connector_id = $1 and notice_digest = $2",
                &[&id, &seen_digest.as_slice(), &now, &owner],
            )
            .await?;
        if n != 1 {
            return Err(reject(
                ErrorClass::Conflict,
                "connector.notice_not_acknowledged",
                "the retention notice was not acknowledged",
            ));
        }
        append(
            &tx,
            &AuditEvent {
                actor: owner,
                action: "connector.enabled",
                subject: &id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Disables a connector immediately.
    pub async fn disable_connector(&self, id: Uuid, now: OffsetDateTime) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute("update integration.connector set enabled_at = null, enabled_by = null where connector_id = $1", &[&id]).await?;
        append(
            &tx,
            &AuditEvent {
                actor: "owner",
                action: "connector.disabled",
                subject: &id.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Looks a destination up by exact host and port; `None` means unknown (callers fail closed).
    pub async fn find_connector(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Option<Connector>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select connector_id, host, port, purposes, max_class, enabled_at is not null
             from integration.connector where host = $1 and port = $2",
            &[&host, &i32::from(port)],
        )
        .await?
        .map(|r| Connector {
            connector_id: r.get(0),
            host: r.get(1),
            port: u16::try_from(r.get::<_, i32>(2)).unwrap_or(0),
            policy: ConnectorPolicy {
                enabled: r.get(5),
                max_class: DataClass::parse(&r.get::<_, String>(4)).unwrap_or(DataClass::Public),
                purposes: r.get(3),
            },
        }))
    }

    /// Replaces the identity. Only an active owner device may approve; the revision increases.
    pub async fn set_identity(
        &self,
        doc: &IdentityDoc,
        approver: &str,
        now: OffsetDateTime,
    ) -> Result<i64, StoreError> {
        let bad = |s: &str| s.chars().any(char::is_control);
        if doc.display_name.trim().is_empty()
            || bad(&doc.display_name)
            || bad(&doc.tone)
            || doc.preferences.iter().any(|(k, v)| {
                k.is_empty() || bad(k) || bad(v) || k.contains('\t') || v.contains('\t')
            })
        {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "identity.invalid",
                "invalid identity",
            ));
        }
        let mut prefs = doc.preferences.clone();
        prefs.sort();
        let encoded: String = prefs.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let ok = tx
            .query_opt(
                "select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null",
                &[&approver],
            )
            .await?
            .is_some();
        if !ok {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "identity.not_owner",
                "only the owner approves identity changes",
            ));
        }
        let rev: i64 = tx
            .query_one(
                "insert into core.identity (singleton, revision, display_name, tone, preferences, approved_by, updated_at)
                 values (true, 1, $1, $2, $3, $4, $5)
                 on conflict (singleton) do update set revision = core.identity.revision + 1, display_name = $1,
                    tone = $2, preferences = $3, approved_by = $4, updated_at = $5
                 returning revision",
                &[&doc.display_name, &doc.tone, &encoded, &approver, &now],
            )
            .await?
            .get(0);
        append(
            &tx,
            &AuditEvent {
                actor: approver,
                action: "identity.changed",
                subject: "identity",
                outcome: &format!("revision={rev}"),
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(rev)
    }

    /// The approved identity and its revision.
    pub async fn identity(&self) -> Result<Option<(IdentityDoc, i64)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select display_name, tone, preferences, revision from core.identity where singleton",
            &[],
        )
        .await?
        .map(|r| {
            let prefs: String = r.get(2);
            let preferences = prefs
                .lines()
                .filter_map(|l| {
                    l.split_once('\t')
                        .map(|(k, v)| (k.to_owned(), v.to_owned()))
                })
                .collect();
            (
                IdentityDoc {
                    display_name: r.get(0),
                    tone: r.get(1),
                    preferences,
                },
                r.get(3),
            )
        }))
    }
}

impl jarvis_domain::Authorizer for Store {
    fn authorize<'a>(
        &'a self,
        principal: &'a str,
        action: &'a str,
    ) -> jarvis_domain::BoxFut<'a, Result<jarvis_domain::Decision, jarvis_domain::PortError>> {
        Box::pin(async move {
            Store::authorize(self, principal, action)
                .await
                .map_err(|_| jarvis_domain::PortError {
                    code: "policy.unavailable",
                    retryable: true,
                })
        })
    }
}
