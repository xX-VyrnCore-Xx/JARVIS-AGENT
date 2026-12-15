//! Read-only facts for the dashboard overview and owner bootstrap (no payloads, no secrets).

use jarvis_domain::Effect;
use time::OffsetDateTime;

use crate::{PrincipalKind, Store, StoreError};

/// A registered destination as the owner sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorRow {
    /// Host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Allowed purposes.
    pub purposes: Vec<String>,
    /// Whether the owner enabled it.
    pub enabled: bool,
}

impl Store {
    /// Registers the local owner principal if absent and makes sure it may perform `actions`.
    /// Idempotent: a restart neither duplicates rules nor widens anything.
    pub async fn ensure_owner(
        &self,
        id: &str,
        actions: &[&str],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let exists = {
            let c = self.pool().get().await?;
            c.query_opt(
                "select 1 from security.principal where principal_id = $1",
                &[&id],
            )
            .await?
            .is_some()
        };
        if !exists {
            self.register_principal(id, PrincipalKind::OwnerDevice, now)
                .await?;
        }
        for a in actions {
            let has = {
                let c = self.pool().get().await?;
                c.query_opt("select 1 from security.rule where principal_id = $1 and action = $2 and effect = 'allow'", &[&id, a]).await?.is_some()
            };
            if !has {
                self.add_rule(id, a, Effect::Allow, now).await?;
            }
        }
        Ok(())
    }

    /// Every registered connector.
    pub async fn list_connectors(&self) -> Result<Vec<ConnectorRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select host, port, purposes, enabled_at is not null from integration.connector order by host, port", &[])
            .await?
            .iter()
            .map(|r| ConnectorRow {
                host: r.get(0),
                port: u16::try_from(r.get::<_, i32>(1)).unwrap_or(0),
                purposes: r.get(2),
                enabled: r.get(3),
            })
            .collect())
    }

    /// One-time approvals that were issued, not yet consumed and not expired.
    pub async fn pending_approvals(&self, now: OffsetDateTime) -> Result<i64, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select count(*) from security.approval where consumed_at is null and expires_at > $1",
            &[&now],
        )
        .await?
        .get(0))
    }

    /// Size of the database on disk.
    pub async fn database_size_bytes(&self) -> Result<i64, StoreError> {
        let c = self.pool().get().await?;
        Ok(
            c.query_one("select pg_database_size(current_database())", &[])
                .await?
                .get(0),
        )
    }
}
